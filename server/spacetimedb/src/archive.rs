//! Archive of old ledger rows in S3-compatible storage (docs/archive.md). Closed rows older than
//! the archive's age leave the database once a file holding them is stored; a shadow of each
//! keeps the transaction processed, so a replayed receipt grants nothing again.

use crate::ledger_index::{owned_purchase, pending_purchase, running_subscription};
use crate::steam::steam_order;
use crate::telegram::telegram_order;
use crate::yandex_pay::yandex_pay_order;
use crate::{credential, purchase, purchase_log, Purchase};
use spacetimedb::{ReducerContext, Table};

/// What is left of an archived ledger row: enough to answer a replay of its transaction as the
/// ledger answered it (same player: its final status; another player: claimed).
#[spacetimedb::table(accessor = archived_purchase, cache_policy = required_on_disk)]
#[derive(Clone, Debug, PartialEq)]
pub struct ArchivedPurchase {
    /// Ledger id `{store}:{transaction_id}`.
    #[primary_key]
    pub id: String,
    /// `purser_core::support::erased_user_id` of the owner when it was archived.
    pub owner: String,
    /// Its final status (`completed`, `revoked`, `expired`, `rejected`).
    pub status: String,
    pub archived_at_micros: i64,
}

/// The shadow of an archived transaction.
pub fn shadow(tx: &ReducerContext, id: &str) -> Option<ArchivedPurchase> {
    tx.db.archived_purchase().id().find(id.to_string())
}

/// Whether `user_id` owned the archived transaction.
pub fn owned_by(s: &ArchivedPurchase, user_id: &str) -> bool {
    s.owner == purser_core::support::erased_user_id(user_id)
}

pub(crate) fn insert_shadow(tx: &ReducerContext, row: ArchivedPurchase) {
    match tx.db.archived_purchase().id().find(&row.id) {
        Some(_) => {
            tx.db.archived_purchase().id().update(row);
        }
        None => {
            tx.db.archived_purchase().insert(row);
        }
    }
}

// ---------------------------------------------------------------------
// State and settings
// ---------------------------------------------------------------------

const STATE_KEY: &str = "archive";
/// Ledger rows read for one file (at most; rows of one `updated_at_micros` are never split).
pub const BATCH: usize = 250;
/// First window of `updated_at_micros` read for a batch: a day.
const FIRST_WINDOW_MICROS: i64 = 86_400_000_000;
const FIRST_RETRY_MICROS: i64 = 60_000_000;
const MAX_RETRY_MICROS: i64 = 6 * 3_600_000_000;

/// The archive's settings and where it stands (one row).
#[spacetimedb::table(accessor = archive_state, cache_policy = required_in_memory)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchiveState {
    #[primary_key]
    pub key: String,
    /// `purser_core::archive::Settings` as JSON; empty: never set (off).
    pub settings_json: String,
    /// Rows updated before this were looked at already.
    pub cursor_micros: i64,
    /// Days before this may have rows in the archive: the revenue rebuild keeps them as counted.
    pub boundary_day: i32,
    pub archived: u64,
    pub files: u64,
    /// Store events about archived purchases (a late refund): logged, not applied.
    pub late_events: u64,
    pub last_run_micros: i64,
    pub last_ok_micros: i64,
    pub last_error: String,
    /// Failed uploads in a row (the next try waits longer).
    pub failures: u32,
    pub retry_at_micros: i64,
    /// The storage refused the key, the bucket or the request: stopped until the setup changes.
    pub config_error: bool,
}

/// The archive's state (defaults when it was never set).
pub fn state(tx: &ReducerContext) -> ArchiveState {
    tx.db.archive_state().key().find(STATE_KEY.to_string()).unwrap_or(ArchiveState { key: STATE_KEY.into(), ..Default::default() })
}

fn save_state(tx: &ReducerContext, s: ArchiveState) {
    if tx.db.archive_state().key().find(STATE_KEY.to_string()).is_some() {
        tx.db.archive_state().key().update(s);
    } else {
        tx.db.archive_state().insert(s);
    }
}

/// The archive is retried now: its settings or key changed.
pub fn retry_now(tx: &ReducerContext) {
    let mut s = state(tx);
    if (s.retry_at_micros, s.config_error, s.failures) != (0, false, 0) {
        s.retry_at_micros = 0;
        s.config_error = false;
        s.failures = 0;
        save_state(tx, s);
    }
    crate::alerts::resolve(tx, purser_core::alerts::rule::ARCHIVE_FAILING, "");
}

/// Saves the archive's settings (`purser_core::archive::Settings`, docs/archive.md).
#[spacetimedb::reducer]
pub fn admin_set_archive(ctx: &ReducerContext, settings_json: String) -> Result<(), String> {
    let who = crate::access::require(ctx, purser_core::roles::Cap::Configure)?;
    crate::access::audit(ctx, &who, "admin_set_archive", "", &settings_json);
    let settings = purser_core::archive::Settings::parse(&settings_json).map_err(|e| format!("[ERR_BAD_ARCHIVE] {e}"))?;
    let mut s = state(ctx);
    s.settings_json = settings.to_json();
    save_state(ctx, s);
    retry_now(ctx);
    Ok(())
}

/// `archived_before`: the first day whose ledger rows are all still here, in answers read from
/// ledger rows (days before it may have rows in the archive). Nothing when nothing was archived.
pub fn note_boundary(tx: &ReducerContext, out: &mut serde_json::Map<String, serde_json::Value>) {
    let day = state(tx).boundary_day;
    if day > 0 {
        out.insert("archived_before".into(), serde_json::Value::String(purser_core::time::format_day(day)));
    }
}

/// A store event about an archived purchase: counted, nothing applied.
pub fn late_event(tx: &ReducerContext, id: &str) {
    log::info!("{id} is archived: the store's event is not applied");
    let mut s = state(tx);
    s.late_events += 1;
    save_state(tx, s);
}

// ---------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------

/// A file to store and the rows it holds.
pub struct Batch {
    pub key: String,
    pub body: String,
    settings: purser_core::archive::Settings,
    secret: String,
    /// `(ledger id, updated_at_micros, hashed owner)` of every row in the file.
    rows: Vec<(String, i64, String)>,
    /// Orders written with them: `(ledger id, table, key)`; they leave with their purchase.
    orders: Vec<(String, &'static str, String)>,
    /// Where the next batch starts.
    next_cursor: i64,
    /// The first day no archived row has an event on (the boundary once the file is stored).
    cutoff_day: i32,
}

/// One batch per worker run: build a file of closed rows, store it, then take the rows that did
/// not change meanwhile out of the database.
pub fn step(ctx: &mut impl crate::ctx::Ctx, budget: crate::ctx::Budget) {
    let Some(batch) = ctx.tx(|tx| prepare(tx)) else { return };
    if !budget.left() {
        return;
    }
    let result = upload(ctx, &batch);
    ctx.tx(|tx| finish(tx, &batch, result.clone()));
}

fn upload(ctx: &impl crate::ctx::Ctx, b: &Batch) -> Result<u16, String> {
    let now_ms = ctx.now_micros() / 1000;
    let call = purser_core::archive::put(&b.settings, &b.secret, &b.key, &b.body, now_ms)?;
    let headers: Vec<(&str, &str)> = call.headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let res = crate::net::send(ctx.http(), call.method, &call.url, &headers, call.body.clone())?;
    if (200..300).contains(&res.status) {
        Ok(res.status)
    } else {
        let body: String = res.body.chars().take(200).collect();
        Err(format!("HTTP {}: {}", res.status, body.trim()))
    }
}

/// The next file, or None: off, waiting, moving, or nothing old enough (the cursor then moves on).
pub fn prepare(tx: &ReducerContext) -> Option<Batch> {
    let mut s = state(tx);
    let settings = purser_core::archive::Settings::parse(&s.settings_json).ok()?;
    let now = crate::ctx::tx_now_micros(tx);
    if !settings.enabled || s.config_error || s.retry_at_micros > now || crate::moving::holds(tx) {
        return None;
    }
    let secret = archive_secret(tx);
    let cutoff = now - settings.after_days * purser_core::time::MICROS_PER_DAY;
    let read = crate::scan::first_rows(s.cursor_micros, cutoff - 1, BATCH, FIRST_WINDOW_MICROS, |lo, hi| {
        let hi = hi.min(cutoff - 1);
        if lo > hi {
            return Vec::new();
        }
        tx.db.purchase().updated_at_micros().filter(lo..=hi).collect::<Vec<Purchase>>()
    });
    let mut next_cursor = read.next.unwrap_or(cutoff).min(cutoff);
    // A window can hold many more rows than a batch: the oldest `BATCH`, never splitting the rows
    // of one `updated_at_micros` (the next batch starts at the first value left out).
    let mut candidates = read.rows;
    if candidates.len() > BATCH {
        candidates.sort_by(|a, b| (a.updated_at_micros, a.id.as_str()).cmp(&(b.updated_at_micros, b.id.as_str())));
        let cut = candidates[BATCH].updated_at_micros;
        let keep = if candidates[0].updated_at_micros == cut { cut + 1 } else { cut };
        candidates.retain(|p| p.updated_at_micros < keep);
        next_cursor = keep.min(next_cursor);
    }
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut orders = Vec::new();
    for p in candidates {
        if !purser_core::archive::closed(&facts(tx, &p, now), cutoff) {
            continue;
        }
        let row_orders = orders_of(tx, &p);
        lines.push(line(tx, &p, &row_orders, now));
        orders.extend(row_orders.into_iter().map(|(table, key, _)| (p.id.clone(), table, key)));
        rows.push((p.id.clone(), p.updated_at_micros, purser_core::support::erased_user_id(&p.user_id)));
    }
    if rows.is_empty() {
        if next_cursor != s.cursor_micros {
            s.cursor_micros = next_cursor;
            save_state(tx, s);
        }
        return None;
    }
    let day = purser_core::time::day_of_micros(now);
    let key = purser_core::archive::object_key(&settings.prefix, day, now / 1000, (s.files % u32::MAX as u64) as u32);
    let body = lines.join("\n") + "\n";
    Some(Batch { key, body, settings, secret, rows, orders, next_cursor, cutoff_day: purser_core::time::day_of_micros(cutoff - 1) + 1 })
}

/// After the upload: the rows leave (2xx) or the next try waits.
pub fn finish(tx: &ReducerContext, b: &Batch, result: Result<u16, String>) {
    let now = crate::ctx::tx_now_micros(tx);
    let mut s = state(tx);
    s.last_run_micros = now;
    match result {
        Ok(status) if (200..300).contains(&status) => {
            let mut archived = 0;
            for (id, updated, owner) in &b.rows {
                let same = tx.db.purchase().id().find(id.clone()).is_some_and(|p| p.updated_at_micros == *updated);
                if same && crate::ledger::archive_remove(tx, id, owner.clone()) {
                    archived += 1;
                    for (_, table, key) in b.orders.iter().filter(|(of, ..)| of == id) {
                        delete_order(tx, table, key);
                    }
                }
            }
            s = state(tx);
            s.last_run_micros = now;
            s.archived += archived;
            s.files += 1;
            s.last_ok_micros = now;
            s.last_error.clear();
            s.failures = 0;
            s.retry_at_micros = 0;
            s.cursor_micros = s.cursor_micros.max(b.next_cursor);
            s.boundary_day = s.boundary_day.max(b.cutoff_day);
            save_state(tx, s);
            crate::alerts::resolve(tx, purser_core::alerts::rule::ARCHIVE_FAILING, "");
        }
        other => {
            let error = match other {
                Ok(status) => format!("HTTP {status}"),
                Err(e) => e,
            };
            // Refused for good (a key, bucket or endpoint the storage does not accept): stopped
            // until the setup changes; anything else is retried, waiting longer each time.
            let refused = ["HTTP 400", "HTTP 401", "HTTP 403", "HTTP 404"].iter().any(|c| error.starts_with(c))
                || error.contains("access key");
            s.failures = s.failures.saturating_add(1);
            s.retry_at_micros = now + (FIRST_RETRY_MICROS << s.failures.min(10).saturating_sub(1)).min(MAX_RETRY_MICROS);
            s.last_error = error.chars().take(300).collect();
            s.config_error = refused;
            let detail = s.last_error.clone();
            save_state(tx, s);
            log::warn!("Archive upload failed: {detail}");
            if refused {
                crate::alerts::begin(tx, purser_core::alerts::rule::ARCHIVE_FAILING, "", &detail);
            }
        }
    }
}

/// What decides whether `p` may leave the database.
fn facts(tx: &ReducerContext, p: &Purchase, now: i64) -> purser_core::archive::Facts {
    let (mut chain_first, mut chain_last, mut first_paid) = (false, false, false);
    if p.kind == purser_core::model::kind::SUBSCRIPTION {
        let mut chain: Vec<Purchase> = if p.original_transaction_id.is_empty() {
            vec![p.clone()]
        } else {
            tx.db
                .purchase()
                .original_transaction_id()
                .filter(p.original_transaction_id.as_str())
                .filter(|o| o.app_id == p.app_id && o.store == p.store)
                .collect()
        };
        chain.sort_by(|a, b| (a.created_at_micros, a.id.as_str()).cmp(&(b.created_at_micros, b.id.as_str())));
        chain_first = chain.first().is_none_or(|o| o.id == p.id);
        chain_last = chain.last().is_none_or(|o| o.id == p.id);
        first_paid = chain.iter().find(|o| !o.trial).is_none_or(|o| o.id == p.id);
    }
    purser_core::archive::Facts {
        kind: p.kind.clone(),
        status: p.status.clone(),
        updated_at_micros: p.updated_at_micros,
        chain_last,
        chain_first,
        first_paid,
        has_work: p.next_attempt_at_micros > 0 || tx.db.pending_purchase().purchase_id().find(p.id.clone()).is_some(),
        owned: tx.db.owned_purchase().purchase_id().find(p.id.clone()).is_some()
            || tx.db.running_subscription().purchase_id().find(p.id.clone()).is_some(),
        leased: p.lease_until_micros > now,
        blocked: p.blocked,
    }
}

/// One line of the file: the scrubbed row, its log and its finished orders.
fn line(tx: &ReducerContext, p: &Purchase, orders: &[(&'static str, String, serde_json::Value)], now: i64) -> String {
    let mut log: Vec<crate::PurchaseLog> = tx.db.purchase_log().purchase_id().filter(p.id.as_str()).collect();
    log.sort_by_key(|l| (l.at_micros, l.id));
    let log: Vec<serde_json::Value> = log.iter().map(|l| purser_core::archive::scrub_log(&l.event, &l.details, l.at_micros)).collect();
    let orders: Vec<serde_json::Value> = orders.iter().map(|(table, _, row)| purser_core::archive::scrub_order(table, row)).collect();
    serde_json::json!({
        "archived_at_ms": now / 1000,
        "purchase": purser_core::archive::scrub_purchase(&crate::access::json_row(p.clone()), &p.store),
        "log": log,
        "orders": orders,
    })
    .to_string()
}

/// The finished store orders of a purchase: `(table, key, row)`.
fn orders_of(tx: &ReducerContext, p: &Purchase) -> Vec<(&'static str, String, serde_json::Value)> {
    use purser_core::model::store;
    let mut out = Vec::new();
    match p.store.as_str() {
        store::STEAM => {
            if let Some(o) = p.purchase_token.parse::<u64>().ok().and_then(|id| tx.db.steam_order().order_id().find(id)) {
                if o.next_check_at_micros == 0 {
                    out.push(("steam_order", o.order_id.to_string(), crate::access::json_row(o)));
                }
            }
        }
        store::YANDEX_PAY => {
            if let Some(o) = tx.db.yandex_pay_order().order_id().find(p.transaction_id.clone()) {
                if o.next_check_micros == 0 {
                    out.push(("yandex_pay_order", o.order_id.clone(), crate::access::json_row(o)));
                }
            }
        }
        store::TELEGRAM => {
            for o in tx.db.telegram_order().first_charge_id().filter(p.transaction_id.as_str()) {
                out.push(("telegram_order", o.order_id.clone(), crate::access::json_row(o)));
            }
        }
        _ => {}
    }
    out
}

fn delete_order(tx: &ReducerContext, table: &str, key: &str) {
    match table {
        "steam_order" => {
            if let Ok(id) = key.parse::<u64>() {
                tx.db.steam_order().order_id().delete(id);
            }
        }
        "yandex_pay_order" => {
            tx.db.yandex_pay_order().order_id().delete(key.to_string());
        }
        "telegram_order" => {
            tx.db.telegram_order().order_id().delete(key.to_string());
        }
        _ => {}
    }
}

/// The archive's storage takes a file: puts `{prefix}/test/{now_ms}.jsonl` with one line and
/// answers `{"ok": true, "status"}` or `{"error"}` with the storage's answer.
#[spacetimedb::procedure]
pub fn admin_archive_test(ctx: &mut spacetimedb::ProcedureContext) -> String {
    use crate::ctx::Ctx;
    let prepared = ctx.tx(|tx| -> Result<(purser_core::archive::Settings, String), String> {
        crate::access::require(tx, purser_core::roles::Cap::Configure)?;
        let s = state(tx);
        let settings = purser_core::archive::Settings::parse(&s.settings_json)
            .map_err(|_| "[ERR_BAD_ARCHIVE] save the archive's settings first".to_string())?;
        Ok((settings, archive_secret(tx)))
    });
    let (settings, secret) = match prepared {
        Ok(p) => p,
        Err(e) => return serde_json::json!({ "error": e }).to_string(),
    };
    let now_ms = ctx.now_micros() / 1000;
    let prefix = settings.prefix.trim_matches('/');
    let key = if prefix.is_empty() { format!("test/{now_ms}.jsonl") } else { format!("{prefix}/test/{now_ms}.jsonl") };
    let batch = Batch {
        key,
        body: "{\"test\":true}\n".into(),
        settings,
        secret,
        rows: Vec::new(),
        orders: Vec::new(),
        next_cursor: 0,
        cutoff_day: 0,
    };
    match upload(ctx, &batch) {
        Ok(status) => serde_json::json!({ "ok": true, "status": status, "key": batch.key }).to_string(),
        Err(e) => serde_json::json!({ "error": format!("[ERR_ARCHIVE_UPLOAD] {e}") }).to_string(),
    }
}

/// The archive's key (`archive_s3_access_key`, `default` scope); empty when not set.
fn archive_secret(tx: &ReducerContext) -> String {
    tx.db
        .credential()
        .key()
        .find(crate::config::credential_key(crate::config::DEFAULT_SCOPE, crate::config::secret_name::ARCHIVE_S3_ACCESS_KEY))
        .map(|c| c.value)
        .unwrap_or_default()
}
