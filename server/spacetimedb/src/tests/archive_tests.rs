//! Archive of old ledger rows: shadows of archived transactions, the archive job.

use super::*;
use crate::archive::archived_purchase;
use crate::ledger::purchase_count;
use crate::purchase_log;
use crate::archive::archive_state;
use crate::ledger_index::owned_purchase;

/// Archives the ledger row `id` as the job does after a stored file: the row leaves, a shadow stays.
fn archive_row(w: &World, id: &str) -> bool {
    let mut removed = false;
    w.write(|tx| {
        let owner = tx.db.purchase().id().find(id.to_string()).map(|p| purser_core::support::erased_user_id(&p.user_id)).unwrap_or_default();
        removed = crate::ledger::archive_remove(tx, id, owner);
    });
    removed
}

fn shadow(w: &World, id: &str) -> Option<crate::archive::ArchivedPurchase> {
    w.test.with_reducer_tx(TestAuth::internal(), |tx| Ok::<_, ()>(tx.db.archived_purchase().id().find(id.to_string()))).unwrap()
}

fn outbox_len(w: &World) -> usize {
    use crate::integrations::integration_outbox;
    w.test.with_reducer_tx(TestAuth::internal(), |tx| Ok::<_, ()>(tx.db.integration_outbox().iter().count())).unwrap()
}

fn log_len(w: &World, id: &str) -> usize {
    w.test.with_reducer_tx(TestAuth::internal(), |tx| Ok::<_, ()>(tx.db.purchase_log().purchase_id().filter(id).count())).unwrap()
}

#[test]
fn archive_remove_moves_the_row_to_a_shadow() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(log_len(&w, LEDGER_ID) > 0);
    assert!(archive_row(&w, LEDGER_ID));
    assert!(w.find_purchase().is_none());
    assert_eq!(log_len(&w, LEDGER_ID), 0, "its log leaves with it");
    let s = shadow(&w, LEDGER_ID).expect("shadow");
    assert_eq!((s.owner.as_str(), s.status.as_str()), (purser_core::support::erased_user_id("player-1").as_str(), status::COMPLETED));
}

#[test]
fn a_replay_of_an_archived_purchase_by_another_player_is_claimed() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    let grants = w.reducer_calls();
    let o = w.verify("player-2", "gems");
    assert_eq!(o.http, 403, "{:?}", o.body);
    assert!(o.body["message"].as_str().unwrap_or("").contains("ERR_TX_CLAIMED"), "{:?}", o.body);
    assert_eq!(w.reducer_calls(), grants, "nothing granted");
    assert!(w.find_purchase().is_none());
}

#[test]
fn a_replay_by_the_same_player_grants_nothing_new() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    let grants = w.reducer_calls();
    let events = outbox_len(&w);
    let o = w.verify("player-1", "gems");
    assert_eq!((o.http, o.body["status"].as_str()), (200, Some("success")), "{:?}", o.body);
    w.run_worker();
    assert_eq!(w.reducer_calls(), grants, "no new grant");
    assert_eq!(outbox_len(&w), events, "no new integration event");
    assert!(w.find_purchase().is_none(), "the row is not recreated");
}

#[test]
fn a_revoked_archived_purchase_still_answers_revoked() {
    let w = World::new();
    w.verify("player-1", "gems");
    w.write(|tx| {
        let mut p = tx.db.purchase().id().find(LEDGER_ID.to_string()).unwrap();
        p.status = status::REVOKED.into();
        tx.db.purchase().id().update(p);
    });
    assert!(archive_row(&w, LEDGER_ID));
    let o = w.verify("player-1", "gems");
    assert_eq!((o.http, o.body["status"].as_str()), (200, Some(status::REVOKED)), "{:?}", o.body);
}

#[test]
fn the_manual_grant_refuses_an_archived_id() {
    let w = World::new();
    w.as_admin(true);
    let grant = |w: &World| {
        w.test
            .with_reducer_tx(TestAuth::internal(), |ctx| {
                crate::admin_grant_manual(ctx, json!({ "app_id": APP, "user_id": "player-1", "product_id": "gems", "transaction_id": "comp-1" }).to_string())
            })
    };
    grant(&w).unwrap();
    w.run_drainers();
    let id = w.test.with_reducer_tx(TestAuth::internal(), |tx| Ok::<_, ()>(tx.db.purchase().iter().find(|p| p.store == "manual").unwrap().id)).unwrap();
    assert!(archive_row(&w, &id));
    let e = grant(&w).unwrap_err();
    assert!(e.contains("ERR_TX_EXISTS"), "{e}");
}

#[test]
fn archive_remove_refuses_owned_rows() {
    let w = World::new();
    w.verify("player-1", "no_ads");
    assert!(!archive_row(&w, LEDGER_ID));
    assert!(w.find_purchase().is_some());
    assert!(shadow(&w, LEDGER_ID).is_none());
}

#[test]
fn the_counters_do_not_change() {
    let w = World::new();
    w.verify("player-1", "gems");
    let counts = |w: &World| {
        w.test
            .with_reducer_tx(TestAuth::internal(), |tx| Ok::<_, ()>(tx.db.purchase_count().iter().map(|c| (c.key, c.count)).collect::<Vec<_>>()))
            .unwrap()
    };
    let before = counts(&w);
    assert!(archive_row(&w, LEDGER_ID));
    assert_eq!(counts(&w), before);
}

#[test]
fn the_import_skips_an_archived_transaction() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    w.as_admin(true);
    let row = json!([{
        "id": LEDGER_ID, "store": "google", "app_id": APP, "product_id": "gems", "kind": "consumable",
        "transaction_id": ORDER, "original_transaction_id": ORDER, "purchase_token": TOKEN,
        "user_id": "player-1", "status": "completed", "reason": "purchase", "store_action": "consume",
        "expires_at_ms": 0, "environment": "production", "price_micros": 990000, "currency": "USD",
        "app_instance_id": "", "was_granted": true, "attempts": 0, "next_attempt_at_micros": 0,
        "last_error": "", "created_at_micros": NOW_MICROS - 1_000_000, "updated_at_micros": NOW_MICROS - 1_000_000,
    }])
    .to_string();
    w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::admin_import_purchases(ctx, row.clone())).unwrap();
    assert!(w.find_purchase().is_none(), "the archived transaction is not imported back");
}

#[test]
fn an_admin_reads_a_shadow_by_id() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    w.as_admin(true);
    let q: crate::access::SelectQuery =
        serde_json::from_value(json!({ "table": "archived_purchase", "where": { "column": "id", "equals": LEDGER_ID } })).unwrap();
    let rows = w.read(|tx| crate::access::select(tx, &q)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], status::COMPLETED);
    let all: crate::access::SelectQuery = serde_json::from_value(json!({ "table": "archived_purchase" })).unwrap();
    assert!(w.read(|tx| crate::access::select(tx, &all)).is_err(), "read by id only");
}

#[test]
fn the_ledger_never_records_an_archived_transaction_again() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    let body = json!({ "orderId": ORDER, "purchaseState": 0, "consumptionState": 1, "acknowledgementState": 1 }).to_string();
    let st = purser_core::google::parse_product_purchase(PACKAGE, "gems", TOKEN, &body).unwrap();
    let product = Product::new(APP, "gems", kind::CONSUMABLE);
    use crate::ctx::Ctx;
    let answers: Vec<String> = w.ctx().tx(|tx| {
        ["player-1", "player-2"].iter().map(|user| crate::ledger::record_active(tx, &product, &st, user, "").unwrap_err()).collect()
    });
    assert!(answers[0].contains("ERR_TX_ARCHIVED"), "{}", answers[0]);
    assert!(answers[1].contains("ERR_TX_CLAIMED"), "{}", answers[1]);
    assert!(w.find_purchase().is_none());
}

// ---------------------------------------------------------------------
// The archive job
// ---------------------------------------------------------------------

const BUCKET_HOST: &str = "s3.example.com";
const DAY_SECS: i64 = 86_400;

fn enable_archive(w: &World, after_days: i64) {
    w.as_admin(true);
    let settings = json!({
        "enabled": true, "endpoint": format!("https://{BUCKET_HOST}"), "region": "us-east-1",
        "bucket": "purser-archive", "prefix": "ledger", "after_days": after_days,
    });
    w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::archive::admin_set_archive(ctx, settings.to_string())).unwrap();
    w.set_secret(crate::config::secret_name::ARCHIVE_S3_ACCESS_KEY, "AKID:secret-key");
}

/// The bucket answers `status` from now on (the fake takes the first scripted answer that matches).
fn bucket_answers(w: &World, status: u16, body: &str) {
    w.fake.borrow_mut().overrides.retain(|(needle, _, _)| needle != BUCKET_HOST);
    w.script(BUCKET_HOST, status, body);
}

fn archive_step(w: &World) {
    let mut ctx = w.ctx();
    let budget = crate::ctx::Budget::new(&ctx, crate::ctx::WORKER_BUDGET_SECS);
    crate::archive::step(&mut ctx, budget);
}

fn state(w: &World) -> crate::archive::ArchiveState {
    w.read(crate::archive::state)
}

fn uploads(w: &World) -> Vec<String> {
    w.fake.borrow().calls.iter().filter(|c| c.starts_with("PUT ") && c.contains(BUCKET_HOST)).cloned().collect()
}

#[test]
fn nothing_happens_while_the_archive_is_off() {
    let w = World::new();
    w.verify("player-1", "gems");
    w.advance_clock(500 * DAY_SECS);
    archive_step(&w);
    assert!(uploads(&w).is_empty());
    assert!(w.find_purchase().is_some());
}

#[test]
fn an_old_closed_row_goes_to_the_bucket_and_leaves_the_database() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    w.run_worker();

    let put = uploads(&w);
    assert_eq!(put.len(), 1, "{put:?}");
    assert!(put[0].contains("/purser-archive/ledger/dt%3D"), "{}", put[0]);
    assert!(put[0].contains(&format!("\"id\":\"{LEDGER_ID}\"")), "{}", put[0]);
    assert!(put[0].contains(&purser_core::support::erased_user_id("player-1")), "the player id is hashed");
    assert!(!put[0].contains("player-1"), "no player id in the file");
    assert!(w.find_purchase().is_none());
    assert_eq!(log_len(&w, LEDGER_ID), 0);
    assert_eq!(shadow(&w, LEDGER_ID).unwrap().status, status::COMPLETED);
    let s = state(&w);
    assert_eq!((s.archived, s.files), (1, 1));
    assert!(s.boundary_day > 0);
    assert!(s.last_error.is_empty());
}

#[test]
fn young_and_open_rows_stay() {
    let w = World::new();
    w.verify("player-1", "no_ads");
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    w.write(|tx| {
        // A consumable bought 100 days ago.
        let mut p = tx.db.purchase().id().find(LEDGER_ID.to_string()).unwrap();
        p.id = "google:GPA.young".into();
        p.transaction_id = "GPA.young".into();
        p.product_id = "gems".into();
        p.kind = kind::CONSUMABLE.into();
        p.status = status::COMPLETED.into();
        p.updated_at_micros = tx.timestamp.to_micros_since_unix_epoch() - 100 * DAY_SECS * 1_000_000;
        tx.db.purchase().insert(p);
    });
    archive_step(&w);
    assert!(uploads(&w).is_empty());
    assert!(w.find_purchase().is_some(), "a non-consumable stays");
}

#[test]
fn a_failed_upload_deletes_nothing() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    w.advance_clock(500 * DAY_SECS);
    bucket_answers(&w, 500, "slow down");
    archive_step(&w);
    assert!(w.find_purchase().is_some());
    let s = state(&w);
    assert!(!s.last_error.is_empty());
    assert!(s.retry_at_micros > w.now_secs() * 1_000_000);
    assert!(!s.config_error);
    archive_step(&w);
    assert_eq!(uploads(&w).len(), 1, "waits before the next try");

    super::alerts_tests::setup_alerts(&w, false);
    w.advance_clock(DAY_SECS);
    bucket_answers(&w, 403, "AccessDenied");
    archive_step(&w);
    assert!(state(&w).config_error);
    assert!(w.find_purchase().is_some());
    let messages = super::alerts_tests::alert_messages(&w);
    assert!(messages.iter().any(|m| m.rule == purser_core::alerts::rule::ARCHIVE_FAILING), "{messages:?}");
    w.advance_clock(DAY_SECS);
    archive_step(&w);
    assert_eq!(uploads(&w).len(), 2, "stopped until the setup changes");

    enable_archive(&w, 400);
    assert!(!state(&w).config_error && state(&w).retry_at_micros == 0, "saving the settings retries at once");
    bucket_answers(&w, 200, "");
    archive_step(&w);
    assert!(w.find_purchase().is_none());
}

#[test]
fn a_row_that_changed_after_the_file_stays() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    w.advance_clock(500 * DAY_SECS);
    use crate::ctx::Ctx;
    let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch");
    w.write(|tx| {
        let mut p = tx.db.purchase().id().find(LEDGER_ID.to_string()).unwrap();
        p.status = status::REVOKED.into();
        p.updated_at_micros = tx.timestamp.to_micros_since_unix_epoch();
        tx.db.purchase().id().update(p);
    });
    w.ctx().tx(|tx| crate::archive::finish(tx, &batch, Ok(200)));
    assert!(w.find_purchase().is_some(), "changed after the file was built");
    assert!(shadow(&w, LEDGER_ID).is_none());
    assert_eq!(state(&w).archived, 0);
}

#[test]
fn the_job_stops_while_moving() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    w.write(|tx| crate::settings::set(tx, crate::settings::key::MOVE, "{}"));
    archive_step(&w);
    assert!(uploads(&w).is_empty());
}

#[test]
fn a_late_refund_of_an_archived_purchase_is_counted_not_applied() {
    let w = World::new();
    w.verify("player-1", "gems");
    assert!(archive_row(&w, LEDGER_ID));
    let body = json!({ "orderId": ORDER, "purchaseState": 0, "consumptionState": 1 }).to_string();
    let mut st = purser_core::google::parse_product_purchase(PACKAGE, "gems", TOKEN, &body).unwrap();
    st.state = purser_core::model::TxState::Revoked;
    use crate::ctx::Ctx;
    assert!(w.ctx().tx(|tx| crate::ledger::record_inactive(tx, &st, "voided")).is_none());
    assert_eq!(state(&w).late_events, 1);
    assert!(w.find_purchase().is_none());
}

// ---------------------------------------------------------------------
// Subscription chains
// ---------------------------------------------------------------------

const MONTH_MICROS: i64 = 30 * DAY_SECS * 1_000_000;

/// A subscription row of the chain `SUB-0`, created `at` (a trial or a paid period), as the
/// ledger writes it.
fn period(tx: &spacetimedb::ReducerContext, n: u32, at: i64, trial: bool, st: &str) -> Purchase {
    let product = Product::new(APP, "vip", kind::SUBSCRIPTION);
    let mut p = Purchase::new(store::GOOGLE, &format!("SUB-0..{n}"), APP, &product, "player-1", at);
    p.original_transaction_id = "SUB-0".into();
    p.trial = trial;
    p.status = st.into();
    p.was_granted = true;
    p.next_attempt_at_micros = 0;
    p.expires_at_ms = (at + MONTH_MICROS) / 1000;
    p.updated_at_micros = at + MONTH_MICROS;
    crate::ledger::insert_purchase(tx, p)
}

#[test]
fn a_long_subscription_keeps_its_period_facts() {
    let w = World::new();
    let start = NOW_MICROS;
    w.write(|tx| {
        period(tx, 0, start, true, status::EXPIRED);
        for n in 1..26 {
            period(tx, n, start + 7 * DAY_SECS * 1_000_000 + (n as i64 - 1) * MONTH_MICROS, false, status::EXPIRED);
        }
    });
    enable_archive(&w, 180);
    bucket_answers(&w, 200, "");
    w.advance_clock(26 * 30 * DAY_SECS);
    for _ in 0..10 {
        archive_step(&w);
    }
    let left: Vec<String> = w
        .read(|tx| tx.db.purchase().original_transaction_id().filter("SUB-0").map(|p| p.transaction_id).collect());
    let mut left = left;
    left.sort();
    assert!(left.contains(&"SUB-0..0".to_string()), "the trial (chain's first row) stays: {left:?}");
    assert!(left.contains(&"SUB-0..1".to_string()), "the first paid row stays: {left:?}");
    assert!(left.contains(&"SUB-0..25".to_string()), "the newest row stays: {left:?}");
    assert!(!left.contains(&"SUB-0..5".to_string()), "old middle renewals leave: {left:?}");
    assert!(state(&w).archived >= 15, "{}", state(&w).archived);

    // The next renewal is counted as before: after the first paid year, no trial conversion.
    let now = w.now_secs() * 1_000_000;
    let mut p = None;
    w.write(|tx| p = Some(period(tx, 26, now, false, status::COMPLETED)));
    let p = p.unwrap();
    assert!(p.after_first_year);
    assert!(!p.trial_conversion);
}

// ---------------------------------------------------------------------
// Revenue, imports and reports
// ---------------------------------------------------------------------

/// Sold consumables, one every 20 days over 600 days, one of them refunded later.
fn sold_history(w: &World) {
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        for n in 0..30 {
            let at = NOW_MICROS + n * 20 * DAY_SECS * 1_000_000;
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.h{n}"), APP, &product, &format!("player-{n}"), at);
            p.status = status::COMPLETED.into();
            p.was_granted = true;
            p.price_micros = 1_990_000;
            p.currency = "USD".into();
            p.next_attempt_at_micros = 0;
            if n == 3 {
                p.status = status::REVOKED.into();
                p.updated_at_micros = at + 5 * DAY_SECS * 1_000_000;
                crate::ledger::log_event(tx, &p.id, "counted_refund", "1990000 1");
                let mut l = tx.db.purchase_log().purchase_id().filter(p.id.as_str()).next().unwrap();
                l.at_micros = p.updated_at_micros;
                tx.db.purchase_log().id().update(l);
            }
            crate::ledger::insert_purchase(tx, p);
        }
    });
}

#[test]
fn the_rebuild_after_archiving_gives_the_same_numbers() {
    use super::revenue_reports_tests::country_rows;
    use super::revenue_rebuild_tests::rebuild_revenue;
    use super::revenue_tests::revenue_rows;
    let w = World::new();
    sold_history(&w);
    w.advance_clock(620 * DAY_SECS);
    w.as_admin(true);
    rebuild_revenue(&w);
    let (daily, country) = (revenue_rows(&w), country_rows(&w));
    assert!(daily.len() >= 30, "{daily:?}");

    enable_archive(&w, 180);
    bucket_answers(&w, 200, "");
    for _ in 0..5 {
        archive_step(&w);
    }
    assert!(state(&w).archived >= 20, "{}", state(&w).archived);
    assert_eq!(revenue_rows(&w), daily, "archiving changes no aggregate");

    w.as_admin(true);
    rebuild_revenue(&w);
    assert_eq!(revenue_rows(&w), daily, "the rebuild keeps the archived days and recounts the rest the same");
    assert_eq!(country_rows(&w), country);
}

#[test]
fn an_import_before_the_boundary_is_refused() {
    let w = World::new();
    w.write(|tx| {
        let mut s = crate::archive::state(tx);
        s.boundary_day = purser_core::time::day_of_micros(NOW_MICROS);
        tx.db.archive_state().insert(s);
    });
    w.as_admin(true);
    let row = |id: &str, created: i64| {
        json!([{
            "id": format!("google:{id}"), "store": "google", "app_id": APP, "product_id": "gems", "kind": "consumable",
            "transaction_id": id, "original_transaction_id": id, "purchase_token": "t",
            "user_id": "player-1", "status": "completed", "reason": "purchase", "store_action": "consume",
            "expires_at_ms": 0, "environment": "production", "price_micros": 990000, "currency": "USD",
            "app_instance_id": "", "was_granted": true, "attempts": 0, "next_attempt_at_micros": 0,
            "last_error": "", "created_at_micros": created, "updated_at_micros": created,
        }])
        .to_string()
    };
    let import = |json: String| w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::admin_import_purchases(ctx, json.clone()));
    let e = import(row("GPA.old", NOW_MICROS - 2 * DAY_SECS * 1_000_000)).unwrap_err();
    assert!(e.contains("ERR_BEFORE_ARCHIVE"), "{e}");
    assert_eq!(import(row("GPA.new", NOW_MICROS + 1_000_000)), Ok(()));
    assert!(w.read(|tx| tx.db.purchase().id().find("google:GPA.new".to_string())).is_some());
    assert!(w.read(|tx| tx.db.purchase().id().find("google:GPA.old".to_string())).is_none());
}

#[test]
fn reports_read_from_the_ledger_name_the_archive_boundary() {
    let w = World::new();
    w.as_admin(true);
    let list = |w: &World| -> Value {
        serde_json::from_str(&crate::admin_views::admin_list_purchases(&mut w.ctx(), json!({ "app_ids": [APP] }).to_string())).unwrap()
    };
    assert!(list(&w).get("archived_before").is_none(), "no archive, no note");
    w.write(|tx| {
        let mut s = crate::archive::state(tx);
        s.boundary_day = purser_core::time::day_of_micros(NOW_MICROS);
        tx.db.archive_state().insert(s);
    });
    let day = purser_core::time::format_day(purser_core::time::day_of_micros(NOW_MICROS));
    assert_eq!(list(&w)["archived_before"], day);
    assert_eq!(super::revenue_tests::stats(&w, json!({ "summary": true }))["archived_before"], day);
}

// ---------------------------------------------------------------------
// Admin page, metrics
// ---------------------------------------------------------------------

fn archive_test(w: &World) -> Value {
    serde_json::from_str(&crate::archive::admin_archive_test(&mut w.ctx())).unwrap()
}

#[test]
fn archive_test_writes_a_test_object() {
    let w = World::new();
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    let ok = archive_test(&w);
    assert_eq!(ok["ok"], true, "{ok}");
    let put = uploads(&w);
    assert_eq!(put.len(), 1);
    assert!(put[0].contains("/purser-archive/ledger/test/"), "{}", put[0]);

    bucket_answers(&w, 403, "<Error><Code>AccessDenied</Code></Error>");
    let refused = archive_test(&w);
    let e = refused["error"].as_str().unwrap_or("");
    assert!(e.contains("403") && e.contains("AccessDenied"), "{refused}");

    w.as_admin(false);
    w.write(|tx| {
        let mut a = tx.db.admin().identity().find(Identity::ZERO).unwrap();
        a.role = "viewer".into();
        tx.db.admin().identity().update(a);
    });
    assert!(archive_test(&w)["error"].as_str().unwrap_or("").contains("ERR_"), "admins who configure only");
}

#[test]
fn an_archive_test_without_settings_says_so() {
    let w = World::new();
    w.as_admin(true);
    assert!(archive_test(&w)["error"].as_str().unwrap_or("").contains("ERR_BAD_ARCHIVE"));
}

#[test]
fn metrics_report_the_archive() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    archive_step(&w);
    w.set_secret(crate::config::secret_name::METRICS_TOKEN, "scrape-me-0123456789");
    let (_, text) = crate::metrics::render(&mut w.ctx(), "Bearer scrape-me-0123456789");
    assert!(text.contains("purser_archived_purchases_total 1"), "{text}");
    assert!(text.contains("purser_archive_last_ok_timestamp_seconds "), "{text}");
}

#[test]
fn an_admin_reads_the_archive_state() {
    let w = World::new();
    enable_archive(&w, 400);
    let q: crate::access::SelectQuery = serde_json::from_value(json!({ "table": "archive_state" })).unwrap();
    let rows = w.read(|tx| crate::access::select(tx, &q)).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0]["settings_json"].as_str().unwrap().contains("purser-archive"));
}

#[test]
fn the_player_page_shows_the_archive_id() {
    let w = World::new();
    w.as_admin(true);
    let p = super::players_tests::profile(&w, "player-1");
    assert_eq!(p["archive_id"], purser_core::support::erased_user_id("player-1"));
}

/// Two Steam consumables 500 days old with their finished orders.
fn steam_purchases(w: &World) {
    use crate::steam::{steam_order, SteamOrder};
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        for order_id in [7001u64, 7002] {
            let mut p = Purchase::new(store::STEAM, &format!("T{order_id}"), APP, &product, "player-1", NOW_MICROS);
            p.purchase_token = order_id.to_string();
            p.status = status::COMPLETED.into();
            p.next_attempt_at_micros = 0;
            crate::ledger::insert_purchase(tx, p);
            tx.db.steam_order().insert(SteamOrder {
                order_id, app_id: APP.into(), product_id: "gems".into(), user_id: "player-1".into(), steam_id: 7656,
                item_id: 1, status: "finalized".into(), trans_id: format!("T{order_id}"), agreement_id: String::new(),
                amount: 99, currency: "USD".into(), country: "DE".into(), sandbox: false, created_at_micros: NOW_MICROS,
                updated_at_micros: NOW_MICROS, next_check_at_micros: 0, attempts: 0, last_error: String::new(),
            });
        }
    });
}

#[test]
fn finished_orders_leave_with_their_purchase_only() {
    use crate::steam::steam_order;
    let w = World::new();
    steam_purchases(&w);
    enable_archive(&w, 400);
    w.advance_clock(500 * DAY_SECS);
    use crate::ctx::Ctx;
    let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch");
    assert!(batch.body.contains("\"table\":\"steam_order\""), "{}", batch.body);
    assert!(!batch.body.contains("7656"), "the Steam id is hashed");
    // One of them changes after the file was built: it stays, and so does its order.
    w.write(|tx| {
        let mut p = tx.db.purchase().id().find("steam:T7002".to_string()).unwrap();
        p.updated_at_micros += 1;
        tx.db.purchase().id().update(p);
    });
    w.ctx().tx(|tx| crate::archive::finish(tx, &batch, Ok(200)));
    let orders: Vec<u64> = w.read(|tx| tx.db.steam_order().iter().map(|o| o.order_id).collect());
    assert_eq!(orders, [7002], "only the archived purchase's order leaves");
}

#[test]
fn a_batch_holds_at_most_its_size() {
    let w = World::new();
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        let total = 2 * crate::archive::BATCH as i64 + 100;
        for n in 0..total {
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.b{n}"), APP, &product, "player-1", NOW_MICROS + n * 1_000_000);
            p.status = status::COMPLETED.into();
            p.next_attempt_at_micros = 0;
            crate::ledger::insert_purchase(tx, p);
        }
    });
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    use crate::ctx::Ctx;
    let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch");
    assert_eq!(batch.body.lines().count(), crate::archive::BATCH);
    for _ in 0..4 {
        archive_step(&w);
    }
    assert_eq!(state(&w).archived, 2 * crate::archive::BATCH as u64 + 100, "the next batches take the rest");
    assert_eq!(state(&w).files, 3);
}

// ---------------------------------------------------------------------
// Review fixes
// ---------------------------------------------------------------------

/// A Google subscription of three periods sharing one purchase token: the first, an ended middle
/// one (archived) and the current one the player pays for.
fn three_periods(w: &World) {
    w.write(|tx| {
        let product = Product::new(APP, "vip", kind::SUBSCRIPTION);
        for (n, st, at) in [(0, status::EXPIRED, NOW_MICROS), (1, status::EXPIRED, NOW_MICROS + MONTH_MICROS), (2, status::COMPLETED, NOW_MICROS + 2 * MONTH_MICROS)] {
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.c..{n}"), APP, &product, "player-1", at);
            p.original_transaction_id = "GPA.c".into();
            p.purchase_token = "tok-chain".into();
            p.status = st.into();
            p.was_granted = true;
            p.next_attempt_at_micros = 0;
            p.expires_at_ms = (at + MONTH_MICROS) / 1000;
            crate::ledger::insert_purchase(tx, p);
        }
    });
}

#[test]
fn a_late_refund_of_an_archived_period_leaves_the_current_one_alone() {
    let w = World::new();
    three_periods(&w);
    assert!(archive_row(&w, "google:GPA.c..1"));
    let body = json!({ "orderId": "GPA.c..1", "purchaseState": 0, "consumptionState": 1 }).to_string();
    let mut st = purser_core::google::parse_product_purchase(PACKAGE, "vip", "tok-chain", &body).unwrap();
    st.original_transaction_id = "GPA.c".into();
    st.state = purser_core::model::TxState::Revoked;
    use crate::ctx::Ctx;
    assert!(w.ctx().tx(|tx| crate::ledger::record_inactive(tx, &st, "refund")).is_none());
    let current = w.read(|tx| tx.db.purchase().id().find("google:GPA.c..2".to_string())).unwrap();
    assert_eq!(current.status, status::COMPLETED, "the period the player pays for now is not revoked");
    assert_eq!(state(&w).late_events, 1);
}

#[test]
fn the_archive_waits_while_revenue_is_rebuilt() {
    let w = World::new();
    w.verify("player-1", "gems");
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    use crate::ctx::Ctx;
    let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch built before the rebuild");
    w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::revenue::admin_rebuild_revenue(ctx, String::new())).unwrap();
    archive_step(&w);
    assert!(uploads(&w).is_empty(), "no file while the rebuild counts the ledger");
    w.ctx().tx(|tx| crate::archive::finish(tx, &batch, Ok(200)));
    assert!(w.find_purchase().is_some(), "nothing leaves while the rebuild counts the ledger");
    assert_eq!(state(&w).boundary_day, 0, "the boundary does not move under a rebuild");
    while !crate::revenue::run_rebuild(&mut w.ctx(), 1) {}
    archive_step(&w);
    assert!(w.find_purchase().is_none(), "archived once the rebuild is done");
}

#[test]
fn renewals_that_stayed_completed_are_archived_once_their_period_ended() {
    let w = World::new();
    w.write(|tx| {
        let product = Product::new(APP, "vip", kind::SUBSCRIPTION);
        tx.db.product().insert(product.clone());
        for n in 0..14i64 {
            let at = NOW_MICROS + n * MONTH_MICROS;
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.r..{n}"), APP, &product, "player-1", at);
            p.original_transaction_id = "GPA.r".into();
            p.purchase_token = "tok-r".into();
            // As the ledger leaves them: earlier periods stay `completed` when a renewal replaces them.
            p.status = status::COMPLETED.into();
            p.was_granted = true;
            p.next_attempt_at_micros = 0;
            p.expires_at_ms = (at + MONTH_MICROS) / 1000;
            p.updated_at_micros = at;
            crate::ledger::insert_purchase(tx, p);
        }
    });
    enable_archive(&w, 180);
    bucket_answers(&w, 200, "");
    // In the middle of the current (14th) period.
    w.advance_clock(13 * 30 * DAY_SECS + 15 * DAY_SECS);
    for _ in 0..5 {
        archive_step(&w);
    }
    let left: Vec<String> = w.read(|tx| tx.db.purchase().original_transaction_id().filter("GPA.r").map(|p| p.transaction_id).collect());
    assert!(left.len() < 14 && left.len() >= 3, "{left:?}");
    assert!(left.contains(&"GPA.r..13".to_string()), "the current period stays");
    let owned: usize = w.read(|tx| tx.db.owned_purchase().iter().filter(|o| o.purchase_id.starts_with("google:GPA.r")).count());
    assert_eq!(owned, left.len(), "what players own follows the ledger");
    let e = w.entitlements("player-1");
    assert!(e["subscriptions"].as_object().is_some_and(|s| s.contains_key("vip")), "{e}");
}

#[test]
fn rows_written_in_one_transaction_are_archived_a_batch_at_a_time() {
    let w = World::new();
    let total = 2 * crate::archive::BATCH as i64 + 50;
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        let owned = Product::new(APP, "no_ads", kind::NON_CONSUMABLE);
        for n in 0..total {
            // A bulk change stamps every row with one time; some of them are never archived.
            let p = if n % 10 == 0 { &owned } else { &product };
            let mut row = Purchase::new(store::GOOGLE, &format!("GPA.one{n:04}"), APP, p, &format!("player-{n}"), NOW_MICROS);
            row.status = status::COMPLETED.into();
            row.next_attempt_at_micros = 0;
            crate::ledger::insert_purchase(tx, row);
        }
    });
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    use crate::ctx::Ctx;
    let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch");
    assert!(batch.body.lines().count() <= crate::archive::BATCH, "{} lines", batch.body.lines().count());
    for _ in 0..6 {
        archive_step(&w);
    }
    let consumables = total - (total + 9) / 10;
    assert_eq!(state(&w).archived as i64, consumables);
    archive_step(&w);
    assert_eq!(uploads(&w).len() as u64, state(&w).files, "no file of rows already archived");
}

#[test]
fn a_busy_day_is_read_a_batch_at_a_time() {
    let w = World::new();
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        // 6,000 purchases in one day: one every 14 seconds.
        for n in 0..6_000i64 {
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.d{n}"), APP, &product, "player-1", NOW_MICROS + n * 14_000_000);
            p.status = status::COMPLETED.into();
            p.next_attempt_at_micros = 0;
            crate::ledger::insert_purchase(tx, p);
        }
    });
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    w.advance_clock(500 * DAY_SECS);
    // The first step reads the day to find out how busy it is; the next ones read about a batch.
    archive_step(&w);
    use crate::ctx::Ctx;
    for _ in 0..3 {
        let batch = w.ctx().tx(|tx| crate::archive::prepare(tx)).expect("a batch");
        assert!(batch.read <= 4 * crate::archive::BATCH, "a step read {} rows for a file of {}", batch.read, crate::archive::BATCH);
        archive_step(&w);
    }
}

#[test]
fn a_backup_reads_the_log_past_what_the_archive_took() {
    let w = World::new();
    w.write(|tx| {
        let product = Product::new(APP, "gems", kind::CONSUMABLE);
        for n in 0..30i64 {
            let mut p = Purchase::new(store::GOOGLE, &format!("GPA.g{n:02}"), APP, &product, "player-1", NOW_MICROS + n * 1_000_000);
            p.status = status::COMPLETED.into();
            p.next_attempt_at_micros = 0;
            crate::ledger::insert_purchase(tx, p);
        }
        // Old purchases with long logs (the archive takes them), then the one that stays.
        for n in 0..30 {
            for _ in 0..1_000 {
                tx.db.purchase_log().insert(crate::PurchaseLog { id: 0, purchase_id: format!("google:GPA.g{n:02}"), event: "note".into(), details: String::new(), at_micros: NOW_MICROS });
            }
        }
    });
    // Log rows of a purchase the archive keeps, after the old ones.
    w.write(|tx| {
        for _ in 0..10 {
            tx.db.purchase_log().insert(crate::PurchaseLog { id: 0, purchase_id: "google:GPA.kept".into(), event: "note".into(), details: String::new(), at_micros: NOW_MICROS });
        }
    });
    w.advance_clock(500 * DAY_SECS);
    let kept: u64 = w.read(|tx| tx.db.purchase_log().count());
    enable_archive(&w, 400);
    bucket_answers(&w, 200, "");
    archive_step(&w);
    assert_eq!(state(&w).archived, 30);
    let left: u64 = w.read(|tx| tx.db.purchase_log().count());
    assert!(left > 0 && left < kept, "left {left} of {kept}");

    w.as_admin(true);
    let (mut rows, mut from) = (0u64, i64::MIN);
    for _ in 0..1_000 {
        let p: Value = serde_json::from_str(&crate::backup::admin_backup_page(&mut w.ctx(), "purchase_log".into(), from, 1_000)).unwrap();
        rows += p["rows"].as_array().unwrap().len() as u64;
        match p["next"].as_i64() {
            Some(n) => from = n,
            None => break,
        }
    }
    assert_eq!(rows, left, "every log row the archive left, through the index");
    assert_eq!(w.read(|tx| tx.db.purchase_log().count()), left, "the probe row was rolled back");
}

#[test]
fn a_backup_reads_the_shadows_in_pages() {
    let w = World::new();
    w.write(|tx| {
        for n in 0..25i64 {
            crate::archive::insert_shadow(
                tx,
                crate::archive::ArchivedPurchase { id: format!("google:s{n:02}"), owner: "o".into(), status: status::COMPLETED.into(), archived_at_micros: NOW_MICROS + n },
            );
        }
    });
    w.as_admin(true);
    let (mut seen, mut from) = (Vec::<String>::new(), i64::MIN);
    loop {
        let p: Value = serde_json::from_str(&crate::backup::admin_backup_page(&mut w.ctx(), "archived_purchase".into(), from, 10)).unwrap();
        assert!(p["error"].is_null(), "{p}");
        seen.extend(p["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()));
        match p["next"].as_i64() {
            Some(n) => from = n,
            None => break,
        }
    }
    assert_eq!(seen.len(), 25);
}
