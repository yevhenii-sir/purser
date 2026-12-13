//! Yandex Pay (Merchant API): one-time purchases in roubles paid on Yandex Pay's payment page.
//!
//! - `POST /checkout/yandex_pay` creates an order (`POST /api/merchant/v1/orders`, a cart of one
//!   item at the catalog price, which must be in `RUB`) and answers its `paymentUrl`. The order id is
//!   ours ([`order_id`]): the server remembers which player and product it is for.
//! - Yandex Pay calls the Callback URL of the merchant with `/v1/webhook` appended (so the route is
//!   `/notify/yandex_pay/v1/webhook`). The body is a JWT signed with ES256 by a key of
//!   [`JWKS_URL`] / [`SANDBOX_JWKS_URL`]; it names the merchant and the order. A checked webhook only
//!   says which order to look up again (`GET /api/merchant/v1/orders/{id}`): the order's
//!   `paymentStatus` and its refund operations are what the ledger follows.
//! - Sandbox: the API of [`SANDBOX_API`], with the merchant id as the API key.
//!
//! Subscriptions (Yandex Pay's recurring payments, charged by the merchant) are not supported.

use crate::model::{environment, store, StoreTx, TxState};
use crate::registry::{platform, Binding, Finish, Need, SecretSpec, StoreInfo, Verification};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};

/// Yandex Pay console → Settings → Merchant ID (a UUID, not secret).
pub const MERCHANT_ID: &str = "yandex_pay_merchant_id";
/// Yandex Pay console → Settings → API keys (production).
pub const API_KEY: &str = "yandex_pay_api_key";
/// VAT rate of the cart item for receipts (54-FZ) Yandex Pay makes: 1-6 as in the Merchant API
/// (`receipt.tax`); not secret, stored with the keys. Unset: no receipt data.
pub const TAX: &str = "yandex_pay_tax";
pub const CURRENCY: &str = "RUB";
pub const API: &str = "https://pay.yandex.ru";
pub const SANDBOX_API: &str = "https://sandbox.pay.yandex.ru";
pub const JWKS_URL: &str = "https://pay.yandex.ru/api/jwks";
pub const SANDBOX_JWKS_URL: &str = "https://sandbox.pay.yandex.ru/api/jwks";
/// What Yandex Pay appends to the Callback URL.
pub const WEBHOOK_SUFFIX: &str = "/v1/webhook";
/// Clock skew allowed for a webhook token's `exp` and `iat`.
pub const CLOCK_SKEW_SECS: i64 = 60;

pub const STORE: StoreInfo = StoreInfo {
    id: store::YANDEX_PAY,
    name: "Yandex Pay",
    // Web shops, and mobile games that sell through the payment page next to the app store (a
    // build of its own on Android / iOS, as with Xsolla).
    platforms: &[platform::WEB, platform::ANDROID, platform::IOS],
    implemented: true,
    verification: Verification::Webhook,
    notifications: true,
    // The webhook names the order (ours), and the order its build.
    notify_query: "",
    notify_secret: None,
    notify_label: "Callback URL (Yandex Pay console → Settings; Yandex Pay calls it with /v1/webhook appended)",
    secrets: &[
        SecretSpec {
            name: MERCHANT_ID,
            label: "Merchant ID (Yandex Pay console → Settings; not secret, also the sandbox API key)",
            need: Need::Required,
            account_wide: true,
            file: false,
        },
        SecretSpec { name: API_KEY, label: "API key (Yandex Pay console → Settings → API keys)", need: Need::Required, account_wide: true, file: false },
        SecretSpec {
            name: TAX,
            label: "VAT rate for receipts, 1-6 as in the Merchant API (optional, not secret; unset: no receipt data)",
            need: Need::Optional,
            account_wide: false,
            file: false,
        },
    ],
    finish: Finish::None,
    refunds: "Webhooks (REFUNDED, PARTIALLY_REFUNDED) and refunds from the admin page",
    reports_price: true,
    binding: Binding::None,
    store_app_id_label: "App id (any unique id of the Yandex Pay build)",
    store_app_id_placeholder: "com.example.mygame",
    product_import: false,
    product_create: &[],
    polls_subscriptions: false,
    docs: "yandex-pay",
};

/// API base of production or the sandbox.
pub fn api_base(sandbox: bool) -> &'static str {
    if sandbox {
        SANDBOX_API
    } else {
        API
    }
}

/// JWKS of production or the sandbox.
pub fn jwks_url(sandbox: bool) -> &'static str {
    if sandbox {
        SANDBOX_JWKS_URL
    } else {
        JWKS_URL
    }
}

/// `Authorization` header: the API key, or in the sandbox the merchant id.
pub fn authorization(key: &str) -> String {
    format!("Api-Key {key}")
}

/// A merchant id: a UUID (letters, digits and `-`).
pub fn valid_merchant_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// A VAT rate of [`TAX`]: 1-6.
pub fn parse_tax(value: &str) -> Result<u8, String> {
    match value.trim().parse::<u8>() {
        Ok(t @ 1..=6) => Ok(t),
        _ => Err(format!("{TAX} must be a number 1-6 (the Merchant API's receipt.tax)")),
    }
}

/// Roubles of a catalog price (`"299.00"`): currency `RUB`, whole kopecks, more than zero.
pub fn rubles_of(price_micros: i64, currency: &str) -> Result<String, String> {
    if !currency.eq_ignore_ascii_case(CURRENCY) {
        return Err(format!("the product's price must be in {CURRENCY} for Yandex Pay, not '{currency}'"));
    }
    if price_micros <= 0 || price_micros % 10_000 != 0 {
        return Err("the product's price must be a positive amount of whole kopecks".into());
    }
    Ok(format!("{}.{:02}", price_micros / 1_000_000, price_micros % 1_000_000 / 10_000))
}

/// The order id of a checkout (32 characters).
pub fn order_id(app_id: &str, user_id: &str, product_id: &str, now_micros: i64, seq: u64) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("yandex_pay\n{app_id}\n{user_id}\n{product_id}\n{now_micros}\n{seq}").as_bytes());
    format!("ya{}", &hex::encode(digest)[..30])
}

/// An order id of [`order_id`]'s form (what clients and webhooks may name).
pub fn valid_order_id(s: &str) -> bool {
    s.len() == 32 && s.starts_with("ya") && s[2..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Where the payment page sends the player back: an https URL, http only for localhost on builds
/// with sandbox purchases, or a link of the game's own scheme (`mygame://...`).
pub fn check_return_url(url: &str, allow_local: bool) -> Result<(), String> {
    if url.is_empty() {
        return Err("return_url is required: the payment page sends the player back there".into());
    }
    if url.len() > 2048 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("return_url is not a valid URL".into());
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("return_url is not a valid URL".into());
    };
    let scheme = scheme.to_ascii_lowercase();
    let custom = scheme.len() >= 2
        && scheme.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && scheme.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'));
    match scheme.as_str() {
        "https" | "http" => {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host = authority.split(':').next().unwrap_or("");
            if host.is_empty() || authority.contains('@') {
                return Err("return_url has no valid host".into());
            }
            if scheme == "http" && !(allow_local && matches!(host, "localhost" | "127.0.0.1")) {
                return Err("return_url must be https (http only for localhost on builds with sandbox purchases)".into());
            }
            Ok(())
        }
        "javascript" | "data" | "file" | "blob" | "about" | "ftp" => Err("return_url must be https or a link of the game's own scheme".into()),
        _ if custom => Ok(()),
        _ => Err("return_url is not a valid URL".into()),
    }
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// What a checkout sells.
pub struct OrderRequest<'a> {
    pub order_id: &'a str,
    pub product_id: &'a str,
    pub title: &'a str,
    /// [`rubles_of`] the catalog price.
    pub amount: &'a str,
    pub tax: Option<u8>,
    pub return_url: &'a str,
}

/// Body of `POST /api/merchant/v1/orders`: one digital item, card payments only.
pub fn order_body(r: &OrderRequest) -> String {
    let title = clip(if r.title.trim().is_empty() { r.product_id } else { r.title.trim() }, 128);
    let mut item = json!({
        "productId": r.product_id, "title": title, "quantity": { "count": "1" },
        "unitPrice": r.amount, "subtotal": r.amount, "total": r.amount, "type": "DIGITAL",
    });
    if let Some(tax) = r.tax {
        item["receipt"] = json!({ "tax": tax });
    }
    json!({
        "orderId": r.order_id,
        "currencyCode": CURRENCY,
        "cart": { "items": [item], "total": { "amount": r.amount } },
        "availablePaymentMethods": ["CARD"],
        "redirectUrls": { "onSuccess": r.return_url, "onError": r.return_url, "onAbort": r.return_url },
        "orderSource": "APP",
    })
    .to_string()
}

/// `https://.../api/merchant/v1/orders/{order_id}` (the id is one of ours: [`valid_order_id`]).
pub fn order_url(sandbox: bool, order_id: &str) -> Result<String, String> {
    if !valid_order_id(order_id) {
        return Err(format!("'{order_id}' is not an order id of this server"));
    }
    Ok(format!("{}/api/merchant/v1/orders/{order_id}", api_base(sandbox)))
}

pub fn create_url(sandbox: bool) -> String {
    format!("{}/api/merchant/v1/orders", api_base(sandbox))
}

/// `POST /api/merchant/v2/orders/{order_id}/refund`.
pub fn refund_url(sandbox: bool, order_id: &str) -> Result<String, String> {
    Ok(format!("{}/refund", order_url(sandbox, order_id)?.replace("/v1/orders/", "/v2/orders/")))
}

/// Body of a refund of `micros` (the whole order or what is left of it). `external_id`: ours, so a
/// repeated call is the same refund.
pub fn refund_body(micros: i64, external_id: &str) -> String {
    json!({ "refundAmount": format!("{}.{:02}", micros / 1_000_000, micros % 1_000_000 / 10_000), "externalOperationId": external_id }).to_string()
}

/// What an answer's HTTP status means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiStatus {
    Ok,
    /// 401 / 403: the API key (or, in the sandbox, the merchant id) is refused.
    BadCredentials,
    /// 400 / 404 / 409 / 422: the request is wrong.
    Invalid,
    /// 429, 5xx, anything else: retry later.
    Retry,
}

pub fn classify_status(status: u16) -> ApiStatus {
    match status {
        200..=299 => ApiStatus::Ok,
        401 | 403 => ApiStatus::BadCredentials,
        400 | 404 | 409 | 422 => ApiStatus::Invalid,
        _ => ApiStatus::Retry,
    }
}

/// Short text of an error answer (`reasonCode`, `reason`); never contains credentials.
pub fn error_message(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["reasonCode"].as_str().unwrap_or("");
    let reason = clip(v["reason"].as_str().unwrap_or(""), 200);
    match (code.is_empty(), reason.is_empty()) {
        (true, true) => String::new(),
        (false, true) => code.to_string(),
        (true, false) => reason,
        (false, false) => format!("{code}: {reason}"),
    }
}

/// The `paymentUrl` of a created order.
pub fn parse_created(body: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("bad Yandex Pay answer: {e}"))?;
    match v["data"]["paymentUrl"].as_str() {
        Some(url) if url.starts_with("https://") => Ok(url.to_string()),
        _ => Err("Yandex Pay answered without an https paymentUrl".into()),
    }
}

/// An order as `GET /api/merchant/v1/orders/{id}` reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub order_id: String,
    /// `PENDING`, `AUTHORIZED`, `CAPTURED`, `CONFIRMED`, `PARTIALLY_REFUNDED`, `REFUNDED`, `VOIDED`,
    /// `FAILED`.
    pub payment_status: String,
    /// What the player paid (the cart total).
    pub amount_micros: i64,
    /// Refunds that succeeded, in total.
    pub refunded_micros: i64,
}

impl Order {
    /// The money is taken (refunded or not).
    pub fn paid(&self) -> bool {
        matches!(self.payment_status.as_str(), "CAPTURED" | "CONFIRMED" | "PARTIALLY_REFUNDED" | "REFUNDED")
    }

    /// All of it was returned.
    pub fn refunded(&self) -> bool {
        self.payment_status == "REFUNDED" || (self.paid() && self.amount_micros > 0 && self.refunded_micros >= self.amount_micros)
    }

    /// Paid only in part (`AUTHORIZED`: a two-stage payment the merchant has not captured).
    pub fn waiting(&self) -> bool {
        matches!(self.payment_status.as_str(), "PENDING" | "AUTHORIZED" | "")
    }
}

fn money(v: &Value) -> i64 {
    match v {
        Value::String(s) => crate::money::parse_decimal(s).unwrap_or(0),
        Value::Number(n) => n.as_f64().map(|f| (f * 1_000_000.0).round() as i64).unwrap_or(0),
        _ => 0,
    }
}

/// Reads an order answer.
pub fn parse_order(body: &str) -> Result<Order, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("bad Yandex Pay answer: {e}"))?;
    let data = &v["data"];
    let order = &data["order"];
    let order_id = order["orderId"].as_str().ok_or("Yandex Pay answered without an order")?.to_string();
    let mut amount = money(&order["cart"]["total"]["amount"]);
    if amount <= 0 {
        amount = money(&order["orderAmount"]);
    }
    let refunded = data["operations"]
        .as_array()
        .map(|ops| ops.iter().filter(|o| o["operationType"] == "REFUND" && o["status"] == "SUCCESS").map(|o| money(&o["amount"])).sum())
        .unwrap_or(0);
    Ok(Order { order_id, payment_status: order["paymentStatus"].as_str().unwrap_or("").to_string(), amount_micros: amount, refunded_micros: refunded })
}

/// A paid order as the ledger keeps it: `transaction_id` = `original_transaction_id` =
/// `purchase_token` = the order id.
pub fn order_tx(app_id: &str, product_id: &str, order: &Order, sandbox: bool) -> StoreTx {
    StoreTx {
        store: store::YANDEX_PAY,
        app_id: app_id.to_string(),
        product_id: product_id.to_string(),
        transaction_id: order.order_id.clone(),
        original_transaction_id: order.order_id.clone(),
        purchase_token: order.order_id.clone(),
        state: if order.refunded() { TxState::Revoked } else { TxState::Active },
        expires_at_ms: 0,
        environment: if sandbox { environment::SANDBOX } else { environment::PRODUCTION },
        price_micros: order.amount_micros,
        currency: CURRENCY.to_string(),
        account_id: String::new(),
        consumed: false,
        acknowledged: true,
        linked_purchase_token: String::new(),
        country: String::new(),
        trial: false,
        grace_until_ms: 0,
        billing_issue: false,
        auto_renew_off: false,
        renew_product_id: String::new(),
        paused_until_ms: 0,
        family_shared: false,
        offer_id: String::new(),
        offer_type: String::new(),
        promotional: false,
        quantity: 1,
        tax_micros: 0,
        refunded_quantity: 0,
        refund_share_milli: 0,
        price_change: crate::model::price_change::NONE,
        price_change_micros: 0,
        add_ons: Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Webhooks
// ---------------------------------------------------------------------------------------------

/// One P-256 key of a Yandex Pay JWKS (`x`, `y`: base64url coordinates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jwk {
    pub kid: String,
    pub x: String,
    pub y: String,
}

/// The P-256 signing keys of a JWKS answer (`{"keys": [{"kid", "kty": "EC", "crv": "P-256", "x", "y"}]}`).
pub fn parse_jwks(body: &str) -> Result<Vec<Jwk>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("bad Yandex Pay JWKS: {e}"))?;
    let keys = v["keys"].as_array().ok_or("Yandex Pay JWKS without keys")?;
    let s = |k: &Value, f: &str| k[f].as_str().unwrap_or("").to_string();
    let out: Vec<Jwk> = keys
        .iter()
        .filter(|k| k["kty"] == "EC" && k["crv"] == "P-256" && (k["use"].is_null() || k["use"] == "sig"))
        .map(|k| Jwk { kid: s(k, "kid"), x: s(k, "x"), y: s(k, "y") })
        .filter(|k| !k.kid.is_empty() && verifying_key(k).is_ok())
        .collect();
    if out.is_empty() {
        return Err("Yandex Pay JWKS without P-256 keys".into());
    }
    Ok(out)
}

fn verifying_key(k: &Jwk) -> Result<p256::ecdsa::VerifyingKey, String> {
    let coord = |c: &str| -> Result<[u8; 32], String> {
        let bytes = URL_SAFE_NO_PAD.decode(c.trim_end_matches('=')).map_err(|_| "bad key coordinate")?;
        bytes.try_into().map_err(|_| "bad key coordinate length".to_string())
    };
    let point = p256::EncodedPoint::from_affine_coordinates(&coord(&k.x)?.into(), &coord(&k.y)?.into(), false);
    p256::ecdsa::VerifyingKey::from_encoded_point(&point).map_err(|_| "bad P-256 key".to_string())
}

fn decode_part(part: &str, what: &str) -> Result<Value, String> {
    let bytes = URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).map_err(|_| format!("the token's {what} is not base64url"))?;
    serde_json::from_slice(&bytes).map_err(|_| format!("the token's {what} is not JSON"))
}

/// The `kid` of a webhook token's header; the header must say ES256.
pub fn token_kid(token: &str) -> Result<String, String> {
    let h = decode_part(token.split('.').next().unwrap_or(""), "header")?;
    if h["alg"] != "ES256" {
        return Err("the token is not signed with ES256".into());
    }
    match h["kid"].as_str() {
        Some(kid) if !kid.is_empty() => Ok(kid.to_string()),
        _ => Err("the token names no signing key".into()),
    }
}

/// A webhook token's claim that may be a number or a string of digits (`iat`, `exp`).
fn time_claim(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Checks a webhook token: signature with the key its `kid` names among `keys`, lifetime (`exp`,
/// `iat` of the header or the payload). Returns the payload. The error says why it was refused,
/// as a Merchant API `reasonCode` and a text (never the token).
pub fn verify(token: &str, keys: &[Jwk], now_secs: i64) -> Result<Value, (&'static str, String)> {
    use p256::ecdsa::signature::Verifier;
    let other = |e: String| ("OTHER", e);
    let kid = token_kid(token).map_err(other)?;
    let parts: Vec<&str> = token.trim().split('.').collect();
    let [header, payload, signature] = parts[..] else {
        return Err(other("the body is not a JWT".into()));
    };
    let key = keys.iter().find(|k| k.kid == kid).ok_or(("UNAUTHORIZED", "the token is signed with a key Yandex Pay does not list".to_string()))?;
    let sig = URL_SAFE_NO_PAD.decode(signature.trim_end_matches('=')).map_err(|_| other("the token's signature is not base64url".into()))?;
    let sig = p256::ecdsa::Signature::from_slice(&sig).map_err(|_| ("UNAUTHORIZED", "malformed token signature".to_string()))?;
    verifying_key(key)
        .map_err(other)?
        .verify(format!("{header}.{payload}").as_bytes(), &sig)
        .map_err(|_| ("UNAUTHORIZED", "the token's signature does not match".to_string()))?;
    let h = decode_part(header, "header").map_err(other)?;
    let c = decode_part(payload, "payload").map_err(other)?;
    let exp = time_claim(&h["exp"]).or_else(|| time_claim(&c["exp"]));
    let iat = time_claim(&h["iat"]).or_else(|| time_claim(&c["iat"]));
    match exp {
        Some(exp) if exp + CLOCK_SKEW_SECS <= now_secs => return Err(("TOKEN_EXPIRED", "the token has expired".into())),
        None => return Err(other("the token has no exp".into())),
        _ => {}
    }
    if iat.is_some_and(|iat| iat > now_secs + CLOCK_SKEW_SECS) {
        return Err(other("the token is issued in the future".into()));
    }
    Ok(c)
}

/// What a checked webhook names.
#[derive(Debug, Clone, PartialEq)]
pub struct Webhook {
    pub merchant_id: String,
    pub event: String,
    /// The order it is about (`order.orderId`, or `operation.orderId` of an operation event).
    pub order_id: String,
}

pub fn parse_webhook(payload: &Value) -> Webhook {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let order = s(&payload["order"]["orderId"]);
    Webhook {
        merchant_id: s(&payload["merchantId"]),
        event: s(&payload["event"]),
        order_id: if order.is_empty() { s(&payload["operation"]["orderId"]) } else { order },
    }
}

/// A webhook's answer: `{"status": "success"}`, or `{"status": "fail", "reasonCode", "reason"}`.
pub fn webhook_answer(failure: Option<(&str, &str)>) -> Value {
    match failure {
        None => json!({ "status": "success" }),
        Some((code, reason)) => json!({ "status": "fail", "reasonCode": code, "reason": reason }),
    }
}

/// Webhook tokens signed like Yandex Pay's, for tests (the module's too, through the `testing`
/// feature): a P-256 key made from a fixed seed under [`testing::KID`].
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use crate::jwt::b64url;
    use p256::ecdsa::{signature::Signer, Signature, SigningKey};
    use serde_json::{json, Value};

    pub const KID: &str = "1-merchant-api";
    pub const MERCHANT: &str = "0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";

    fn key() -> SigningKey {
        SigningKey::from_slice(&[7u8; 32]).expect("valid scalar")
    }

    /// The JWKS answer with the test key under `kid`.
    pub fn jwks(kid: &str) -> String {
        let point = key().verifying_key().to_encoded_point(false);
        json!({ "keys": [{ "kid": kid, "kty": "EC", "crv": "P-256", "alg": "ES256",
            "x": b64url(point.x().expect("x")), "y": b64url(point.y().expect("y")) }] })
        .to_string()
    }

    /// A webhook body: `payload` signed with the test key under `kid`, valid for 5 minutes from `now_secs`.
    pub fn token(kid: &str, payload: &Value, now_secs: i64) -> String {
        let header = json!({ "alg": "ES256", "kid": kid, "typ": "JWT", "iat": now_secs, "exp": now_secs + 300 });
        let input = format!("{}.{}", b64url(header.to_string().as_bytes()), b64url(payload.to_string().as_bytes()));
        let sig: Signature = key().sign(input.as_bytes());
        format!("{input}.{}", b64url(&sig.to_bytes()))
    }

    /// The payload of an `ORDER_STATUS_UPDATED` webhook.
    pub fn order_event(merchant: &str, order_id: &str, payment_status: &str) -> Value {
        json!({ "merchantId": merchant, "event": "ORDER_STATUS_UPDATED", "eventTime": "2026-12-01T08:11:09+00:00",
            "order": { "orderId": order_id, "paymentStatus": payment_status } })
    }

    /// A `GET /v1/orders/{id}` answer: `amount` roubles, `refunds` successful refund amounts.
    pub fn order_answer(order_id: &str, payment_status: &str, amount: &str, refunds: &[&str]) -> String {
        let ops: Vec<Value> = refunds
            .iter()
            .enumerate()
            .map(|(i, a)| json!({ "operationId": format!("op-{i}"), "orderId": order_id, "operationType": "REFUND", "status": "SUCCESS", "amount": a }))
            .collect();
        json!({ "status": "success", "code": 200, "data": {
            "order": { "orderId": order_id, "paymentStatus": payment_status, "currencyCode": "RUB",
                "cart": { "items": [], "total": { "amount": amount } }, "orderAmount": amount },
            "operations": ops } })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_ids_and_urls() {
        assert_eq!(rubles_of(299_000_000, "RUB"), Ok("299.00".into()));
        assert_eq!(rubles_of(99_990_000, "rub"), Ok("99.99".into()));
        assert!(rubles_of(1_000_000, "USD").is_err() && rubles_of(1_005_000, "RUB").is_err() && rubles_of(0, "RUB").is_err());
        let id = order_id("yandex_pay:game", "player-1", "gems", 1, 0);
        assert!(valid_order_id(&id) && id != order_id("yandex_pay:game", "player-1", "gems", 1, 1));
        assert!(!valid_order_id("ya123") && !valid_order_id(&id.to_uppercase()) && !valid_order_id(&format!("tg{}", &id[2..])));
        assert_eq!(order_url(true, &id).unwrap(), format!("https://sandbox.pay.yandex.ru/api/merchant/v1/orders/{id}"));
        assert_eq!(refund_url(false, &id).unwrap(), format!("https://pay.yandex.ru/api/merchant/v2/orders/{id}/refund"));
        assert!(order_url(false, "../x").is_err());
        assert_eq!(authorization("k"), "Api-Key k");
        assert!(valid_merchant_id(testing::MERCHANT) && !valid_merchant_id("not a merchant"));
        assert_eq!(parse_tax("6"), Ok(6));
        assert!(parse_tax("7").is_err() && parse_tax("").is_err());
        assert_eq!(refund_body(149_500_000, "r1"), json!({ "refundAmount": "149.50", "externalOperationId": "r1" }).to_string());
    }

    #[test]
    fn return_urls() {
        assert!(check_return_url("https://game.example.com/shop?x=1", false).is_ok());
        assert!(check_return_url("mygame://shop", false).is_ok());
        assert!(check_return_url("http://localhost:8080/", true).is_ok());
        for bad in ["", "http://game.example.com/", "javascript://x", "https://", "https://u@evil.example.com/", "no-scheme", "https://a b"] {
            assert!(check_return_url(bad, false).is_err(), "{bad}");
        }
        assert!(check_return_url("http://localhost/", false).is_err());
    }

    #[test]
    fn an_order_has_one_digital_item() {
        let body: Value = serde_json::from_str(&order_body(&OrderRequest {
            order_id: "ya1",
            product_id: "gems",
            title: "Pile of gems",
            amount: "299.00",
            tax: Some(6),
            return_url: "mygame://shop",
        }))
        .unwrap();
        assert_eq!((body["orderId"].as_str(), body["currencyCode"].as_str()), (Some("ya1"), Some("RUB")));
        assert_eq!(body["cart"]["total"]["amount"], "299.00");
        let item = &body["cart"]["items"][0];
        assert_eq!((item["productId"].as_str(), item["total"].as_str(), item["quantity"]["count"].as_str()), (Some("gems"), Some("299.00"), Some("1")));
        assert_eq!(item["receipt"], json!({ "tax": 6 }));
        assert_eq!(body["availablePaymentMethods"], json!(["CARD"]));
        assert_eq!(body["redirectUrls"]["onError"], "mygame://shop");
        let untaxed: Value = serde_json::from_str(&order_body(&OrderRequest { order_id: "ya1", product_id: "gems", title: "", amount: "1.00", tax: None, return_url: "https://x.example" })).unwrap();
        assert_eq!((untaxed["cart"]["items"][0].get("receipt"), untaxed["cart"]["items"][0]["title"].as_str()), (None, Some("gems")));
    }

    #[test]
    fn answers_are_read() {
        assert_eq!(parse_created(r#"{"status":"success","data":{"paymentUrl":"https://pay.ya.ru/l/abc"}}"#).unwrap(), "https://pay.ya.ru/l/abc");
        assert!(parse_created(r#"{"status":"success","data":{}}"#).is_err());
        assert_eq!(error_message(r#"{"status":"fail","reasonCode":"ORDER_ALREADY_EXISTS","reason":"dup"}"#), "ORDER_ALREADY_EXISTS: dup");
        assert_eq!(error_message("<html>"), "");
        let order = parse_order(&testing::order_answer("ya1", "PARTIALLY_REFUNDED", "299.00", &["100.00", "50.50"])).unwrap();
        assert_eq!(order, Order { order_id: "ya1".into(), payment_status: "PARTIALLY_REFUNDED".into(), amount_micros: 299_000_000, refunded_micros: 150_500_000 });
        assert!(order.paid() && !order.refunded() && !order.waiting());
        let tx = order_tx("yandex_pay:game", "gems", &order, true);
        assert_eq!((tx.transaction_id.as_str(), tx.purchase_token.as_str(), tx.state, tx.environment), ("ya1", "ya1", TxState::Active, environment::SANDBOX));
        assert_eq!((tx.price_micros, tx.currency.as_str()), (299_000_000, "RUB"));
        let refunded = parse_order(&testing::order_answer("ya1", "REFUNDED", "299.00", &["299.00"])).unwrap();
        assert!(refunded.refunded() && order_tx("a", "gems", &refunded, false).state == TxState::Revoked);
        let pending = parse_order(&testing::order_answer("ya1", "PENDING", "299.00", &[])).unwrap();
        assert!(!pending.paid() && pending.waiting());
        assert!(!parse_order(&testing::order_answer("ya1", "FAILED", "1.00", &[])).unwrap().paid());
        assert_eq!(classify_status(401), ApiStatus::BadCredentials);
        assert_eq!(classify_status(503), ApiStatus::Retry);
    }

    #[test]
    fn webhooks_are_checked() {
        let keys = parse_jwks(&testing::jwks(testing::KID)).unwrap();
        let payload = testing::order_event(testing::MERCHANT, "ya1", "CAPTURED");
        let token = testing::token(testing::KID, &payload, 1_000);
        let claims = verify(&token, &keys, 1_010).unwrap();
        assert_eq!(parse_webhook(&claims), Webhook { merchant_id: testing::MERCHANT.into(), event: "ORDER_STATUS_UPDATED".into(), order_id: "ya1".into() });
        assert_eq!(verify(&token, &keys, 1_000 + 300 + CLOCK_SKEW_SECS).unwrap_err().0, "TOKEN_EXPIRED");
        assert_eq!(verify(&testing::token("other", &payload, 1_000), &keys, 1_010).unwrap_err().0, "UNAUTHORIZED");
        let parts: Vec<&str> = token.split('.').collect();
        let forged = format!("{}.{}.{}", parts[0], crate::jwt::b64url(json!({ "merchantId": "x" }).to_string().as_bytes()), parts[2]);
        assert_eq!(verify(&forged, &keys, 1_010).unwrap_err().0, "UNAUTHORIZED");
        assert_eq!(verify("garbage", &keys, 1_010).unwrap_err().0, "OTHER");
        let op = json!({ "merchantId": "m", "event": "OPERATION_STATUS_UPDATED", "operation": { "orderId": "ya2", "operationType": "REFUND", "status": "SUCCESS" } });
        assert_eq!(parse_webhook(&op).order_id, "ya2");
        assert!(parse_jwks(r#"{"keys":[{"kid":"r","kty":"RSA","n":"x","e":"AQAB"}]}"#).is_err());
        assert_eq!(webhook_answer(Some(("UNAUTHORIZED", "no")))["reasonCode"], "UNAUTHORIZED");
    }
}
