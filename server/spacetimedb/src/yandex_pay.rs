//! Yandex Pay (`purser_core::yandex_pay`): one-time purchases paid on Yandex Pay's payment page.
//!
//! | Method | Path | Caller |
//! |--------|------|--------|
//! | POST   | `/checkout/yandex_pay`        | game client / website: an order and its payment page |
//! | POST   | `/checkout/yandex_pay/status` | game client / website: has the order been paid and granted? |
//! | POST   | `/notify/yandex_pay/v1/webhook` | Yandex Pay webhooks (a JWT signed with ES256) |
//!
//! Every change of an order is read from Yandex Pay itself (`GET /api/merchant/v1/orders/{id}`):
//! after a checked webhook, when a client asks about an order that is still open, and by the worker
//! a few times after the checkout (a webhook that never arrived). Yandex Pay's keys are cached in
//! `yandex_pay_key` and fetched again like Google's (`google_oidc.rs`): when a token names a key the
//! cache does not have or the cache is a day old, at most once a minute per environment.

use crate::config;
use crate::ctx::{tx_now_micros, Budget, Ctx};
use crate::handlers::valid_user_id;
use crate::net;
use crate::web::{answer, Answer};
use crate::{ledger, purchase, settings, store_health, GameApp, Purchase};
use purser_core::event::delivery;
use purser_core::google_oidc::{keys_fresh, should_fetch};
use purser_core::model::{kind, ledger_id, status, store};
use purser_core::yandex_pay::{self as ya, ApiStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use spacetimedb::http::{handler, HandlerContext, Request, Response};
use spacetimedb::{ReducerContext, Table, TxContext};

/// Orders started by this module instance (part of the order id, with the time).
static ORDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// When the worker looks an unpaid order up again, after its checkout.
const CHECKS_AFTER_MICROS: [i64; 5] = [120_000_000, 600_000_000, 3_600_000_000, 6 * 3_600_000_000, 24 * 3_600_000_000];
/// A client's status request looks an open order up at most this often.
const CLIENT_LOOKUP_EVERY_MICROS: i64 = 15_000_000;
/// Orders the worker looks up per run.
const CHECK_BATCH: usize = 10;
/// How long an order that was never paid is kept.
pub const UNPAID_KEEP_MICROS: i64 = 7 * 86_400_000_000;

/// `yandex_pay_order.state`.
pub mod order_state {
    /// Not paid yet (or not known to be).
    pub const OPEN: &str = "open";
    /// Paid: the ledger has it (refunds included).
    pub const PAID: &str = "paid";
    /// Failed or voided: never paid.
    pub const CLOSED: &str = "closed";
}

/// An order: the player and product it is for.
#[derive(Clone)]
#[spacetimedb::table(accessor = yandex_pay_order, cache_policy = required_on_disk)]
pub struct YandexPayOrder {
    /// `purser_core::yandex_pay::order_id`, also the ledger's transaction id.
    #[primary_key]
    pub order_id: String,
    pub app_id: String,
    #[index(btree)]
    pub user_id: String,
    pub product_id: String,
    pub amount_micros: i64,
    pub sandbox: bool,
    /// [`order_state`].
    #[index(btree)]
    pub state: String,
    pub created_at_micros: i64,
    /// When the worker looks the order up again; 0 = never.
    #[index(btree)]
    pub next_check_micros: i64,
    pub checks: u32,
    /// Last look-up (any caller).
    pub looked_up_at_micros: i64,
}

/// Yandex Pay's public keys of its webhook tokens, per environment.
#[derive(Clone)]
#[spacetimedb::table(accessor = yandex_pay_key, cache_policy = required_in_memory)]
pub struct YandexPayKey {
    /// `{production|sandbox}/{kid}`.
    #[primary_key]
    pub id: String,
    pub sandbox: bool,
    pub kid: String,
    pub x: String,
    pub y: String,
    pub fetched_at_micros: i64,
}

fn attempt_key(sandbox: bool) -> &'static str {
    if sandbox {
        settings::key::YANDEX_PAY_SANDBOX_KEYS_ATTEMPT
    } else {
        settings::key::YANDEX_PAY_KEYS_ATTEMPT
    }
}

/// The build's credentials.
#[derive(Clone)]
struct Creds {
    merchant_id: String,
    api_key: String,
    tax: Option<u8>,
}

impl Creds {
    /// The key of the `Authorization` header: in the sandbox the merchant id.
    fn key(&self, sandbox: bool) -> &str {
        if sandbox {
            &self.merchant_id
        } else {
            &self.api_key
        }
    }
}

fn creds(tx: &TxContext, app: &GameApp) -> Result<Creds, String> {
    let merchant_id = config::require_secret(tx, app, ya::MERCHANT_ID)?.value.trim().to_string();
    let api_key = config::require_secret(tx, app, ya::API_KEY)?.value.trim().to_string();
    let tax = match config::secret(tx, app, ya::TAX) {
        Some(t) if !t.value.trim().is_empty() => Some(ya::parse_tax(&t.value)?),
        _ => None,
    };
    if !ya::valid_merchant_id(&merchant_id) {
        return Err(format!("{} is not a Yandex Pay merchant id (a UUID)", ya::MERCHANT_ID));
    }
    Ok(Creds { merchant_id, api_key, tax })
}

/// The enabled Yandex Pay build `app_id` (a key), inside a transaction.
fn yandex_pay_app(tx: &TxContext, app_id: &str) -> Result<GameApp, Answer> {
    match config::find_app(tx, app_id).filter(|a| a.enabled) {
        None => Err(answer(400, "error", format!("unknown app {app_id}"))),
        Some(a) if config::app_store(&a).id != store::YANDEX_PAY => Err(answer(400, "error", format!("{} is not a Yandex Pay build", a.app_id))),
        Some(a) => Ok(a),
    }
}

// ---------------------------------------------------------------------------------------------
// POST /checkout/yandex_pay
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CheckoutRequest {
    pub app_id: String,
    pub product_id: String,
    pub user_id: String,
    /// Where the payment page sends the player back (https, or a link of the game's own scheme).
    pub return_url: String,
    /// A test payment in Yandex Pay's sandbox; the build must allow sandbox purchases.
    #[serde(default)]
    pub sandbox: bool,
    /// Device ids for attribution integrations, remembered for the purchase event.
    #[serde(default)]
    pub attribution: serde_json::Map<String, Value>,
}

impl crate::client_guard::ClientRequest for CheckoutRequest {
    fn app_id(&self) -> &str {
        &self.app_id
    }
    fn set_app_id(&mut self, key: String) {
        self.app_id = key;
    }
    fn user_id(&self) -> &str {
        &self.user_id
    }
}

/// Creates an order of one product for the player: `{status: "ok", url, order_id, sandbox,
/// product_id}`; the client opens `url`.
pub fn checkout(ctx: &mut impl Ctx, r: &CheckoutRequest) -> Answer {
    if !valid_user_id(&r.user_id) {
        return answer(400, "error", "invalid user_id");
    }
    let loaded = ctx.tx(|tx| -> Result<_, Answer> {
        let app = yandex_pay_app(tx, &r.app_id)?;
        let product = config::find_product(tx, &app.app_id, &r.product_id);
        let creds = creds(tx, &app).map_err(|e| {
            log::error!("Yandex Pay build {}: {e}", app.app_id);
            answer(500, "error", "store credentials are not configured correctly")
        })?;
        Ok((app, product, creds))
    });
    let (app, product, creds) = match loaded {
        Ok(v) => v,
        Err(a) => return a,
    };
    let Some(product) = product else {
        return answer(400, "error", format!("unknown product {}", r.product_id));
    };
    if product.kind == kind::SUBSCRIPTION {
        return answer(400, "error", "Yandex Pay subscriptions are not supported: sell one-time products");
    }
    if r.sandbox && !app.allow_sandbox {
        return answer(403, "forbidden", "sandbox purchases are disabled for this app");
    }
    if let Err(e) = ya::check_return_url(&r.return_url, app.allow_sandbox) {
        return answer(400, "error", e);
    }
    let amount = match ya::rubles_of(product.price_micros, &product.currency) {
        Ok(a) => a,
        Err(e) => return answer(400, "error", format!("{}: {e}", product.product_id)),
    };
    let now = ctx.now_micros();
    let order_id = ya::order_id(&app.app_id, &r.user_id, &product.product_id, now, ORDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let body = ya::order_body(&ya::OrderRequest {
        order_id: &order_id,
        product_id: &product.product_id,
        title: &product.title,
        amount: &amount,
        tax: creds.tax,
        return_url: &r.return_url,
    });
    let attribution = purser_core::integrations::sanitize_attribution(&r.attribution);
    if !attribution.is_empty() {
        let (app_id, user) = (app.app_id.clone(), r.user_id.clone());
        ctx.tx(|tx| crate::integrations::save_attribution(tx, &app_id, &user, &attribution));
    }
    let auth = ya::authorization(creds.key(r.sandbox));
    let headers = [("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json")];
    let res = match net::send(ctx.http(), "POST", &ya::create_url(r.sandbox), &headers, body) {
        Ok(res) => res,
        Err(e) => {
            log::warn!("Yandex Pay order for {}: {e}", app.app_id);
            return answer(502, "error", "store is temporarily unavailable, retry later");
        }
    };
    match ya::classify_status(res.status) {
        ApiStatus::Ok => match ya::parse_created(&res.body) {
            Ok(url) => {
                let row = YandexPayOrder {
                    order_id: order_id.clone(),
                    app_id: app.app_id.clone(),
                    user_id: r.user_id.clone(),
                    product_id: product.product_id.clone(),
                    amount_micros: product.price_micros,
                    sandbox: r.sandbox,
                    state: order_state::OPEN.into(),
                    created_at_micros: now,
                    next_check_micros: now + CHECKS_AFTER_MICROS[0],
                    checks: 0,
                    looked_up_at_micros: 0,
                };
                ctx.tx(|tx| {
                    tx.db.yandex_pay_order().insert(row.clone());
                });
                (200, json!({ "status": "ok", "url": url, "order_id": order_id, "sandbox": r.sandbox, "product_id": product.product_id }))
            }
            Err(e) => {
                log::warn!("Yandex Pay order for {}: {e}", app.app_id);
                answer(502, "error", "store is temporarily unavailable, retry later")
            }
        },
        ApiStatus::BadCredentials => {
            let msg = format!("Yandex Pay refused the {}: HTTP {}", if r.sandbox { "merchant id (sandbox API key)" } else { "API key" }, res.status);
            log::error!("{}: {msg}", app.app_id);
            let app_id = app.app_id.clone();
            ctx.tx(|tx| crate::alerts::store_credentials_rejected(tx, &app_id, &msg));
            answer(500, "error", "store credentials are not configured correctly")
        }
        ApiStatus::Invalid => answer(400, "invalid", format!("Yandex Pay refused the order (HTTP {}) {}", res.status, ya::error_message(&res.body)).trim().to_string()),
        ApiStatus::Retry => {
            log::warn!("Yandex Pay order for {}: {}", app.app_id, res.describe());
            answer(502, "error", "store is temporarily unavailable, retry later")
        }
    }
}

#[handler]
pub fn yandex_pay_checkout(ctx: &mut HandlerContext, req: Request) -> Response {
    crate::client_guard::run(ctx, req, "checkout", crate::client_guard::StoreOf::Route(store::YANDEX_PAY), false, |ctx, r: &CheckoutRequest| checkout(ctx, r))
}

// ---------------------------------------------------------------------------------------------
// POST /checkout/yandex_pay/status
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct StatusRequest {
    pub app_id: String,
    pub user_id: String,
    /// `order_id` of the `/checkout/yandex_pay` answer.
    pub order_id: String,
}

impl crate::client_guard::ClientRequest for StatusRequest {
    fn app_id(&self) -> &str {
        &self.app_id
    }
    fn set_app_id(&mut self, key: String) {
        self.app_id = key;
    }
    fn user_id(&self) -> &str {
        &self.user_id
    }
}

/// Has the order been paid? Answers in the shape of `/verify/<store>` (`success`, `pending`,
/// `pending_or_canceled`, `revoked`). An order still open is looked up in Yandex Pay first (at most
/// every [`CLIENT_LOOKUP_EVERY_MICROS`]), in case its webhook is late or lost.
pub fn checkout_status(ctx: &mut impl Ctx, r: &StatusRequest) -> Answer {
    if !valid_user_id(&r.user_id) || !ya::valid_order_id(&r.order_id) {
        return answer(400, "error", "invalid user_id or order_id");
    }
    let now = ctx.now_micros();
    let loaded = ctx.tx(|tx| -> Result<_, Answer> {
        let app = config::find_app(tx, &r.app_id).ok_or_else(|| answer(400, "error", format!("unknown app {}", r.app_id)))?;
        let order = tx.db.yandex_pay_order().order_id().find(&r.order_id).filter(|o| o.app_id == app.app_id).ok_or_else(|| answer(400, "error", "unknown order"))?;
        if order.user_id != r.user_id {
            return Err(answer(403, "forbidden", "the order belongs to another user"));
        }
        let look = order.state == order_state::OPEN && now - order.looked_up_at_micros >= CLIENT_LOOKUP_EVERY_MICROS;
        if look {
            // Claimed here: polls running side by side look it up once.
            tx.db.yandex_pay_order().order_id().update(YandexPayOrder { looked_up_at_micros: now, ..order.clone() });
        }
        Ok((app, look))
    });
    let (app, look) = match loaded {
        Ok(v) => v,
        Err(a) => return a,
    };
    if look {
        if let Err(e) = refresh(ctx, &r.order_id) {
            log::info!("Yandex Pay order {}: {e}", r.order_id);
        }
    }
    let row = ctx.tx(|tx| tx.db.purchase().id().find(ledger_id(store::YANDEX_PAY, &r.order_id)));
    let Some(p) = row else {
        return (200, json!({ "status": "pending_or_canceled", "message": "payment not received yet", "order_id": r.order_id }));
    };
    let (http, label) = match p.status.as_str() {
        status::GRANTED | status::COMPLETED => (200, "success"),
        status::VERIFIED | status::TRANSFER_PENDING => (202, "pending"),
        status::REVOKE_PENDING | status::REVOKED => (200, "revoked"),
        status::EXPIRE_PENDING | status::EXPIRED => (200, "expired"),
        _ => (400, "invalid"),
    };
    (
        http,
        json!({
            "status": label,
            "message": if label == "pending" { "purchase verified, reward will be delivered shortly" } else { "" },
            "order_id": r.order_id,
            "transaction_id": p.transaction_id,
            "token": p.transaction_id,
            "product_id": p.product_id,
            "is_sub": false,
            "expires_date_ms": 0,
            "environment": p.environment,
            "delivery": if delivery::grants_on_client(&app.delivery) { "client" } else { "server" },
        }),
    )
}

#[handler]
pub fn yandex_pay_checkout_status(ctx: &mut HandlerContext, req: Request) -> Response {
    crate::client_guard::run(ctx, req, "entitlements", crate::client_guard::StoreOf::Route(store::YANDEX_PAY), false, |ctx, r: &StatusRequest| checkout_status(ctx, r))
}

// ---------------------------------------------------------------------------------------------
// Looking an order up
// ---------------------------------------------------------------------------------------------

/// Reads the order from Yandex Pay and applies it: a payment is recorded for the order's player, a
/// refund revokes the purchase (part of it: revenue loses that part), a failed order is closed.
pub fn refresh(ctx: &mut impl Ctx, order_id: &str) -> Result<(), String> {
    let id = order_id.to_string();
    let loaded = ctx.tx(|tx| -> Result<_, String> {
        let order = tx.db.yandex_pay_order().order_id().find(&id).ok_or("unknown order")?;
        let app = config::find_app(tx, &order.app_id).ok_or("the order's build is deleted")?;
        let creds = creds(tx, &app)?;
        Ok((order, app, creds))
    });
    let (order, app, creds) = loaded?;
    let url = ya::order_url(order.sandbox, &order.order_id)?;
    let auth = ya::authorization(creds.key(order.sandbox));
    let res = net::send(ctx.http(), "GET", &url, &[("Authorization", auth.as_str()), ("Accept", "application/json")], ())?;
    let found = match ya::classify_status(res.status) {
        ApiStatus::Ok => ya::parse_order(&res.body)?,
        ApiStatus::BadCredentials => {
            let msg = format!("Yandex Pay refused the API key: HTTP {}", res.status);
            let app_id = app.app_id.clone();
            ctx.tx(|tx| crate::alerts::store_credentials_rejected(tx, &app_id, &msg));
            return Err(msg);
        }
        // Never created (the checkout's call failed after Yandex Pay got it, or another merchant).
        ApiStatus::Invalid if res.status == 404 => return Err("Yandex Pay does not know the order".into()),
        _ => return Err(format!("Yandex Pay: {}", res.describe())),
    };
    if found.order_id != order.order_id {
        return Err("Yandex Pay answered about another order".into());
    }
    let lease = ctx.tx(|tx| apply(tx, &app, &order.order_id, &found));
    match lease {
        Ok(Some(lease)) => {
            ledger::run(ctx, lease);
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(e) => Err(e),
    }
}

/// What an order's state means for the ledger, in one transaction. Returns a lease to run when
/// the row has work.
fn apply(tx: &TxContext, app: &GameApp, order_id: &str, found: &ya::Order) -> Result<Option<ledger::Lease>, String> {
    let Some(mut order) = tx.db.yandex_pay_order().order_id().find(order_id.to_string()) else { return Ok(None) };
    let now = tx_now_micros(tx);
    order.looked_up_at_micros = now;
    if found.waiting() {
        tx.db.yandex_pay_order().order_id().update(order);
        return Ok(None);
    }
    order.next_check_micros = 0;
    if !found.paid() {
        order.state = order_state::CLOSED.into();
        tx.db.yandex_pay_order().order_id().update(order);
        return Ok(None);
    }
    order.state = order_state::PAID.into();
    tx.db.yandex_pay_order().order_id().update(order.clone());
    let existing = tx.db.purchase().id().find(ledger_id(store::YANDEX_PAY, order_id));
    if found.refunded() {
        // Refunded before the ledger had it: never granted, nothing to take back.
        let Some(p) = existing else { return Ok(None) };
        let changed = ledger::mark_inactive(tx, p, status::REVOKE_PENDING, now / 1000, "Yandex Pay refund");
        return Ok(changed.map(|id| ledger::lease(tx, &id, Some(app))));
    }
    let lease = match existing {
        // Already recorded: only a refund of part of it may be new.
        Some(_) => None,
        None => {
            let product = config::find_product(tx, &app.app_id, &order.product_id).ok_or("the order's product is not in the catalog")?;
            let st = ya::order_tx(&app.app_id, &product.product_id, found, order.sandbox);
            Some(ledger::record_and_lease(tx, app, &product, &st, &ledger::Claim::user(&order.user_id, ""))?)
        }
    };
    if found.refunded_micros > 0 {
        if let Some(p) = tx.db.purchase().id().find(ledger_id(store::YANDEX_PAY, order_id)) {
            ledger::partial_refund(tx, p, found.refunded_micros, "Yandex Pay partial refund");
        }
    }
    Ok(lease)
}

// ---------------------------------------------------------------------------------------------
// POST /notify/yandex_pay/v1/webhook
// ---------------------------------------------------------------------------------------------

/// A webhook (dispatched from `handlers::dispatch_notification`): `{"status": "success"}`, or 4xx /
/// 5xx with `{"status": "fail", "reasonCode", "reason"}` (Yandex Pay retries until it gets 200).
pub fn notification(ctx: &mut impl Ctx, req: Request) -> Answer {
    let body = match crate::web::text(req) {
        Ok(b) => b,
        Err(a) => return a,
    };
    handle_webhook(ctx, body.trim())
}

fn fail(http: u16, code: &str, reason: impl Into<String>) -> Answer {
    (http, ya::webhook_answer(Some((code, &reason.into()))))
}

pub fn handle_webhook(ctx: &mut impl Ctx, token: &str) -> Answer {
    let kid = match ya::token_kid(token) {
        Ok(k) => k,
        Err(e) => return fail(400, "OTHER", e),
    };
    // The order the token names, read before its signature is checked: it says which build and
    // environment the token must come from. Nothing is done before the check.
    let claimed = token.split('.').nth(1).and_then(|p| purser_core::jwt::b64_decode_any(p)).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let claimed_order = ya::parse_webhook(&claimed).order_id;
    if !ya::valid_order_id(&claimed_order) {
        // Not one of ours (the merchant may sell elsewhere too): acknowledged so it is not retried.
        return (200, ya::webhook_answer(None));
    }
    let now = ctx.now_micros();
    let prepared = ctx.tx(|tx| {
        let order = tx.db.yandex_pay_order().order_id().find(&claimed_order)?;
        let app = config::find_app(tx, &order.app_id)?;
        let merchant = config::secret(tx, &app, ya::MERCHANT_ID).map(|s| s.value.trim().to_string()).unwrap_or_default();
        Some((order.sandbox, app, merchant, prepare_keys(tx, order.sandbox, &kid, now)))
    });
    let Some((sandbox, app, merchant, keys)) = prepared else {
        return (200, ya::webhook_answer(None));
    };
    let keys = match keys_for(ctx, sandbox, keys) {
        Ok(k) => k,
        Err(e) => {
            log::warn!("Yandex Pay webhook for {}: {e}", app.app_id);
            return fail(503, "OTHER", "the public keys could not be fetched, retry later");
        }
    };
    let claims = match ya::verify(token, &keys, now / 1_000_000) {
        Ok(c) => c,
        Err((code, why)) => {
            let app_id = app.app_id.clone();
            ctx.tx(|tx| store_health::rejected(tx, &app_id, &why));
            return fail(if code == "OTHER" { 400 } else { 401 }, code, why);
        }
    };
    let hook = ya::parse_webhook(&claims);
    if hook.merchant_id.is_empty() || hook.merchant_id != merchant || hook.order_id != claimed_order {
        let app_id = app.app_id.clone();
        ctx.tx(|tx| store_health::rejected(tx, &app_id, "merchantId is not the build's yandex_pay_merchant_id"));
        return fail(403, "UNAUTHORIZED", "the merchant is not this build's");
    }
    let app_id = app.app_id.clone();
    ctx.tx(|tx| store_health::touch(tx, &app_id, |h, now| h.last_at_micros = now));
    match refresh(ctx, &hook.order_id) {
        Ok(()) => (200, ya::webhook_answer(None)),
        Err(e) => {
            log::warn!("Yandex Pay {} of order {} ({}): {e}", hook.event, hook.order_id, app.app_id);
            fail(503, "OTHER", "the order could not be read, retry later")
        }
    }
}

/// The cached keys of an environment and whether they are fetched now (claimed in the same
/// transaction, so requests running side by side fetch once).
pub struct PreparedKeys {
    keys: Vec<ya::Jwk>,
    fresh: bool,
    fetch: bool,
}

fn prepare_keys(tx: &TxContext, sandbox: bool, kid: &str, now_micros: i64) -> PreparedKeys {
    let rows: Vec<YandexPayKey> = tx.db.yandex_pay_key().iter().filter(|k| k.sandbox == sandbox).collect();
    let fetched_at = rows.iter().map(|r| r.fetched_at_micros).min().unwrap_or(0) / 1_000_000;
    let now = now_micros / 1_000_000;
    let last_attempt = settings::get_i64(tx, attempt_key(sandbox)) / 1_000_000;
    let fetch = should_fetch(rows.iter().any(|r| r.kid == kid), fetched_at, last_attempt, now);
    if fetch {
        settings::set(tx, attempt_key(sandbox), &now_micros.to_string());
    }
    PreparedKeys { keys: rows.into_iter().map(|r| ya::Jwk { kid: r.kid, x: r.x, y: r.y }).collect(), fresh: keys_fresh(fetched_at, now), fetch }
}

fn keys_for(ctx: &mut impl Ctx, sandbox: bool, prepared: PreparedKeys) -> Result<Vec<ya::Jwk>, String> {
    if prepared.fetch {
        return fetch_keys(ctx, sandbox);
    }
    if prepared.fresh {
        return Ok(prepared.keys);
    }
    Err("Yandex Pay's keys are not cached and were fetched less than a minute ago".into())
}

/// Fetches an environment's keys and replaces its cache with them.
fn fetch_keys(ctx: &mut impl Ctx, sandbox: bool) -> Result<Vec<ya::Jwk>, String> {
    let res = net::send(ctx.http(), "GET", ya::jwks_url(sandbox), &[], ())?;
    if !res.ok() {
        return Err(format!("Yandex Pay JWKS: {}", res.describe()));
    }
    let keys = ya::parse_jwks(&res.body)?;
    let now = ctx.now_micros();
    let env = if sandbox { "sandbox" } else { "production" };
    ctx.tx(|tx| {
        let old: Vec<String> = tx.db.yandex_pay_key().iter().filter(|r| r.sandbox == sandbox && !keys.iter().any(|k| k.kid == r.kid)).map(|r| r.id).collect();
        for id in old {
            tx.db.yandex_pay_key().id().delete(&id);
        }
        for k in &keys {
            let row = YandexPayKey { id: format!("{env}/{}", k.kid), sandbox, kid: k.kid.clone(), x: k.x.clone(), y: k.y.clone(), fetched_at_micros: now };
            if tx.db.yandex_pay_key().id().find(&row.id).is_some() {
                tx.db.yandex_pay_key().id().update(row);
            } else {
                tx.db.yandex_pay_key().insert(row);
            }
        }
    });
    Ok(keys)
}

// ---------------------------------------------------------------------------------------------
// Worker, refunds, retention
// ---------------------------------------------------------------------------------------------

/// Open orders whose next look-up is due.
pub fn due(tx: &TxContext) -> Vec<String> {
    let now = tx_now_micros(tx);
    tx.db.yandex_pay_order().next_check_micros().filter(1i64..=now).take(CHECK_BATCH).map(|o| o.order_id).collect()
}

/// Worker step: looks the due orders up (a webhook that never arrived), then schedules the next
/// look-up of the ones still open.
pub fn run_due(ctx: &mut impl Ctx, orders: Vec<String>, budget: Budget) {
    for id in orders {
        if !budget.left() {
            return;
        }
        if let Err(e) = refresh(ctx, &id) {
            log::info!("Yandex Pay order {id}: {e}");
        }
        ctx.tx(|tx| {
            let Some(mut o) = tx.db.yandex_pay_order().order_id().find(&id) else { return };
            if o.state != order_state::OPEN || o.next_check_micros == 0 {
                return;
            }
            o.checks += 1;
            o.next_check_micros = CHECKS_AFTER_MICROS.get(o.checks as usize).map_or(0, |after| (o.created_at_micros + after).max(tx_now_micros(tx) + 1));
            tx.db.yandex_pay_order().order_id().update(o);
        });
    }
}

/// Refunds what is left of a purchase in Yandex Pay (the admin page). The ledger follows the
/// order's refund when it is read back (now, or with the webhook when Yandex Pay finishes it).
pub fn refund(ctx: &mut impl Ctx, app: &GameApp, p: &Purchase) -> Result<(), String> {
    let order_id = p.transaction_id.clone();
    let app_c = app.clone();
    let (order, creds) = ctx.tx(|tx| -> Result<_, String> {
        let order = tx.db.yandex_pay_order().order_id().find(&order_id).ok_or("[ERR_STORE] the Yandex Pay order is not on this server")?;
        Ok((order, creds(tx, &app_c).map_err(|e| format!("[ERR_STORE] {e}"))?))
    })?;
    let left = (p.price_micros - p.refunded_micros).max(0);
    if left <= 0 {
        return Err("[ERR_NOT_REVOCABLE] nothing is left to refund".into());
    }
    let url = ya::refund_url(order.sandbox, &order.order_id)?;
    let auth = ya::authorization(creds.key(order.sandbox));
    let body = ya::refund_body(left, &format!("purser-refund-{}", order.order_id));
    let res = net::send(ctx.http(), "POST", &url, &[("Authorization", auth.as_str()), ("Content-Type", "application/json")], body)
        .map_err(|e| format!("[ERR_STORE] Yandex Pay did not answer: {e}"))?;
    if !res.ok() {
        return Err(format!("[ERR_STORE] Yandex Pay refused the refund: {} {}", res.describe(), ya::error_message(&res.body)).trim().to_string());
    }
    if let Err(e) = refresh(ctx, &order.order_id) {
        log::info!("Yandex Pay order {} after its refund: {e}", order.order_id);
    }
    Ok(())
}

/// Deletes up to `limit` orders nobody paid within [`UNPAID_KEEP_MICROS`] (daily retention).
pub fn prune_unpaid(tx: &ReducerContext, now: i64, limit: usize) -> usize {
    let cutoff = now - UNPAID_KEEP_MICROS;
    let mut old: Vec<String> = Vec::new();
    for state in [order_state::OPEN, order_state::CLOSED] {
        let left = limit - old.len();
        old.extend(tx.db.yandex_pay_order().state().filter(state).filter(|o| o.created_at_micros < cutoff).take(left).map(|o| o.order_id));
    }
    for id in &old {
        tx.db.yandex_pay_order().order_id().delete(id);
    }
    old.len()
}

/// The player's orders of the app's builds (export).
pub fn orders_of(tx: &ReducerContext, app_ids: &std::collections::BTreeSet<String>, user_id: &str) -> Vec<Value> {
    tx.db
        .yandex_pay_order()
        .user_id()
        .filter(user_id)
        .filter(|o| app_ids.contains(&o.app_id))
        .map(|o| json!({ "order_id": o.order_id, "app_id": o.app_id, "product_id": o.product_id, "amount_micros": o.amount_micros, "state": o.state }))
        .collect()
}

/// Replaces the player's id in their orders of the app's builds (as in the ledger).
pub fn erase_player(tx: &ReducerContext, app_ids: &std::collections::BTreeSet<String>, user_id: &str, erased: &str) {
    let rows: Vec<YandexPayOrder> = tx.db.yandex_pay_order().user_id().filter(user_id).filter(|o| app_ids.contains(&o.app_id)).collect();
    for o in rows {
        tx.db.yandex_pay_order().order_id().update(YandexPayOrder { user_id: erased.to_string(), ..o });
    }
}

/// Setup check: the credentials and one call that needs them (an order that does not exist).
pub fn check_credentials(ctx: &mut impl Ctx, app: &GameApp, sandbox: bool) -> Result<(), String> {
    let app_c = app.clone();
    let creds = ctx.tx(|tx| creds(tx, &app_c))?;
    let probe = format!("ya{}", "0".repeat(30));
    let url = ya::order_url(sandbox, &probe)?;
    let auth = ya::authorization(creds.key(sandbox));
    let res = net::send(ctx.http(), "GET", &url, &[("Authorization", auth.as_str()), ("Accept", "application/json")], ())?;
    match ya::classify_status(res.status) {
        ApiStatus::Ok | ApiStatus::Invalid => Ok(()),
        ApiStatus::BadCredentials => Err(format!("Yandex Pay refused the {} (HTTP {})", if sandbox { "merchant id" } else { "API key" }, res.status)),
        ApiStatus::Retry => Err(format!("Yandex Pay: {}", res.describe())),
    }
}
