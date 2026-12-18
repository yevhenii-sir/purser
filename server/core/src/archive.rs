//! Archive of old ledger rows in S3-compatible storage: which rows are closed, what a line of an
//! archive file holds (no player, store account or device ids) and the signed upload.

use crate::integrations::{s3, HttpCall};
use crate::model::{kind, status, store};
use crate::sigv4;
use crate::support::erased_user_id;
use serde::Deserialize;
use serde_json::{Map, Value};

pub const DEFAULT_AFTER_DAYS: i64 = 400;
pub const MIN_AFTER_DAYS: i64 = 180;
pub const MAX_AFTER_DAYS: i64 = 3650;

/// Where the archive goes and after how long. Server-wide; the key is the credential
/// `archive_s3_access_key` (`ACCESS_KEY_ID:SECRET_ACCESS_KEY`, allowed to put objects).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    /// Rows unchanged for this many days are archived.
    pub after_days: i64,
}

impl Settings {
    /// The destination fields are checked as the S3 export's are.
    pub fn parse(json: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Own {
            #[serde(default)]
            enabled: bool,
            #[serde(default)]
            after_days: Option<i64>,
        }
        let own: Own = serde_json::from_str(json).map_err(|e| format!("invalid archive settings: {e}"))?;
        let dest = s3::Settings::parse(json).map_err(|e| e.replacen("S3 settings", "archive settings", 1))?;
        let after_days = own.after_days.unwrap_or(DEFAULT_AFTER_DAYS);
        if !(MIN_AFTER_DAYS..=MAX_AFTER_DAYS).contains(&after_days) {
            return Err(format!("archive settings: after_days must be {MIN_AFTER_DAYS}-{MAX_AFTER_DAYS}"));
        }
        Ok(Settings { enabled: own.enabled, endpoint: dest.endpoint, region: dest.region, bucket: dest.bucket, prefix: dest.prefix, after_days })
    }

    fn dest(&self) -> s3::Settings {
        s3::Settings {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            prefix: self.prefix.clone(),
            send_sandbox: true,
        }
    }

    /// The settings as stored (`Settings::parse` reads them back).
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "enabled": self.enabled, "endpoint": self.endpoint, "region": self.region,
            "bucket": self.bucket, "prefix": self.prefix, "after_days": self.after_days,
        })
        .to_string()
    }
}

/// What decides whether a ledger row may leave the database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub kind: String,
    pub status: String,
    pub updated_at_micros: i64,
    /// The newest row of its subscription chain.
    pub chain_last: bool,
    /// The oldest row of its subscription chain.
    pub chain_first: bool,
    /// The first paid (not trial) row of its chain: period facts are counted from it.
    pub first_paid: bool,
    /// The worker has work for it (`pending_purchase`).
    pub has_work: bool,
    /// A player owns it now (`owned_purchase`, `running_subscription`).
    pub owned: bool,
    pub leased: bool,
    pub blocked: bool,
    /// When the row's access ends (subscriptions; `access_until_ms` in micros, grace included).
    pub access_until_micros: i64,
}

/// Nothing can happen to the row any more but a late refund, and it is older than the cutoff.
/// Non-consumables are never archived (a restore must find them), nor the rows a subscription's
/// period facts and renewals are read from.
pub fn closed(f: &Facts, cutoff_micros: i64) -> bool {
    if f.updated_at_micros >= cutoff_micros || f.has_work || f.leased || f.blocked {
        return false;
    }
    match f.kind.as_str() {
        kind::CONSUMABLE => !f.owned && matches!(f.status.as_str(), status::COMPLETED | status::REVOKED | status::REJECTED),
        // An earlier period stays `completed` (owned) after a renewal replaced it: it is closed
        // once its access ended before the cutoff.
        kind::SUBSCRIPTION => {
            let ended = matches!(f.status.as_str(), status::EXPIRED | status::REVOKED | status::REJECTED)
                || (status::is_owned(&f.status) && f.access_until_micros < cutoff_micros);
            !f.chain_last && !f.chain_first && !f.first_paid && ended
        }
        _ => false,
    }
}

/// Columns of `purchase` an archive line keeps. Worker bookkeeping and the device id are left out.
const PURCHASE_COLUMNS: &[&str] = &[
    "id", "store", "app_id", "product_id", "kind", "transaction_id", "original_transaction_id", "purchase_token",
    "user_id", "status", "reason", "store_action", "expires_at_ms", "environment", "price_micros", "currency",
    "was_granted", "step_seq", "step_at_micros", "quantity", "created_at_micros", "updated_at_micros",
    "previous_user_id", "country", "trial", "trial_conversion", "after_first_year", "grace_until_ms",
    "billing_issue", "auto_renew_off", "renew_product_id", "price_change", "price_change_micros", "replaced_by",
    "refunded_micros", "tax_micros", "refund_share_milli", "reinstated", "access_was_until_ms", "offer_id",
    "offer_type", "paused_until_ms", "family_shared", "paywall_placement", "paywall_variant_id",
    "paywall_test_id", "paywall_id",
];

/// Stores whose `purchase_token` is the player's account in the store, not the purchase.
const ACCOUNT_TOKEN_STORES: &[&str] = &[store::AMAZON, store::META, store::TELEGRAM];

/// Log events whose details are counted money or store facts, never player ids.
pub const LOG_DETAILS_KEPT: &[&str] = &[
    "counted_refund", "counted_expiration", "counted_reinstate", "partial_refund", "price_change",
    "refund_requested", "renewal_info",
];

/// Order columns that name a player or a store account.
const ORDER_ACCOUNT_COLUMNS: &[&str] = &["user_id", "steam_id", "previous_user_id"];

fn hashed(v: &Value) -> Value {
    match v {
        Value::String(id) if id.is_empty() => Value::String(String::new()),
        Value::String(id) => Value::String(erased_user_id(id)),
        // A numeric account id (a Steam id): hashed as its decimal text.
        Value::Number(n) => Value::String(erased_user_id(&n.to_string())),
        _ => v.clone(),
    }
}

/// A `purchase` row (as JSON) for an archive file: known columns only, player ids and store
/// account ids replaced by [`erased_user_id`], the device id left out.
pub fn scrub_purchase(row: &Value, store_id: &str) -> Value {
    let mut out = Map::new();
    for col in PURCHASE_COLUMNS {
        let Some(v) = row.get(*col) else { continue };
        let account_token = *col == "purchase_token" && ACCOUNT_TOKEN_STORES.contains(&store_id);
        let v = if matches!(*col, "user_id" | "previous_user_id") || account_token { hashed(v) } else { v.clone() };
        out.insert(col.to_string(), v);
    }
    Value::Object(out)
}

/// A `purchase_log` entry for an archive file: details only of [`LOG_DETAILS_KEPT`] events.
pub fn scrub_log(event: &str, details: &str, at_micros: i64) -> Value {
    let mut out = Map::new();
    out.insert("event".into(), Value::String(event.into()));
    out.insert("at_micros".into(), Value::from(at_micros));
    if LOG_DETAILS_KEPT.contains(&event) {
        out.insert("details".into(), Value::String(details.into()));
    }
    Value::Object(out)
}

/// A store order row (as JSON) for an archive file, with its table's name and account ids hashed.
pub fn scrub_order(table: &str, row: &Value) -> Value {
    let mut out = match row {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    for col in ORDER_ACCOUNT_COLUMNS {
        if let Some(v) = out.get(*col).map(hashed) {
            out.insert(col.to_string(), v);
        }
    }
    out.insert("table".into(), Value::String(table.into()));
    Value::Object(out)
}

/// `{prefix}/dt=YYYY-MM-DD/{now_ms}-{seq}.jsonl`: the day the batch was archived.
pub fn object_key(prefix: &str, day: i32, now_ms: i64, seq: u32) -> String {
    let prefix = prefix.trim_matches('/');
    let name = format!("dt={}/{now_ms}-{seq}.jsonl", crate::time::format_day(day));
    if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
}

/// The signed path-style `PUT {endpoint}/{bucket}/{key}` of an archive file.
pub fn put(settings: &Settings, secret: &str, key: &str, body: &str, now_ms: i64) -> Result<HttpCall, String> {
    if secret.trim().is_empty() {
        return Err("archive access key is not configured".into());
    }
    let (access_key_id, secret_access_key) = s3::credentials(secret)?;
    let dest = settings.dest();
    let path = format!("/{}/{}", dest.bucket, key);
    let hash = sigv4::payload_hash(body.as_bytes());
    let date = sigv4::amz_date(now_ms);
    let host = dest.host();
    let content_type = "application/x-ndjson";
    let signed_headers = [("content-type", content_type), ("x-amz-content-sha256", hash.as_str())];
    let signer = sigv4::Signer { access_key_id, secret_access_key, region: &dest.region, service: "s3" };
    let req = sigv4::Request { method: "PUT", host: &host, path: &path, query: &[], headers: &signed_headers, payload_hash: &hash };
    let signed = sigv4::sign(&signer, &req, &date);
    Ok(HttpCall {
        sign_with: String::new(),
        method: "PUT",
        url: format!("{}{}", dest.endpoint, sigv4::canonical_uri(&path)),
        headers: vec![
            ("Content-Type", content_type.into()),
            ("x-amz-content-sha256", hash),
            ("x-amz-date", date),
            ("Authorization", signed.authorization),
        ],
        body: body.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::erased_user_id;
    use serde_json::json;

    const DEST: &str = r#"{"enabled":true,"endpoint":"https://s3.us-east-1.amazonaws.com","region":"us-east-1","bucket":"bkt","prefix":"purser"}"#;

    #[test]
    fn settings_default_and_range() {
        let s = Settings::parse(DEST).unwrap();
        assert!(s.enabled);
        assert_eq!(s.after_days, DEFAULT_AFTER_DAYS);
        assert_eq!(s.after_days, 400);
        assert_eq!(s.bucket, "bkt");
        let short = DEST.replace("\"prefix\"", "\"after_days\":100,\"prefix\"");
        let e = Settings::parse(&short).unwrap_err();
        assert!(e.contains("180"), "{e}");
        let long = DEST.replace("\"prefix\"", "\"after_days\":4000,\"prefix\"");
        assert!(Settings::parse(&long).unwrap_err().contains("3650"));
        assert!(Settings::parse(&DEST.replace("https://s3", "http://s3")).is_err());
        assert!(!Settings::parse(&DEST.replace("\"enabled\":true,", "")).unwrap().enabled);
    }

    fn facts(kind: &str, status: &str, updated: i64) -> Facts {
        Facts { kind: kind.into(), status: status.into(), updated_at_micros: updated, ..Default::default() }
    }

    #[test]
    fn closed_rows() {
        let cutoff = 1_000;
        assert!(closed(&facts("consumable", "completed", 999), cutoff));
        assert!(closed(&facts("consumable", "revoked", 999), cutoff));
        assert!(closed(&facts("consumable", "rejected", 999), cutoff));
        assert!(!closed(&facts("consumable", "completed", 1_000), cutoff));
        assert!(!closed(&facts("consumable", "granted", 999), cutoff));
        assert!(!closed(&facts("non_consumable", "completed", 999), cutoff));
        assert!(!closed(&facts("non_consumable", "revoked", 999), cutoff));
        assert!(closed(&facts("subscription", "expired", 999), cutoff));
        assert!(!closed(&Facts { access_until_micros: 5_000, ..facts("subscription", "completed", 999) }, cutoff), "a period still running");
        assert!(!closed(&Facts { chain_last: true, ..facts("subscription", "expired", 999) }, cutoff));
        assert!(!closed(&Facts { chain_first: true, ..facts("subscription", "expired", 999) }, cutoff));
        assert!(!closed(&Facts { first_paid: true, ..facts("subscription", "revoked", 999) }, cutoff));
        // A renewal stays `completed` after its period: archived once its access ended before the cutoff.
        let ended = Facts { owned: true, access_until_micros: 900, ..facts("subscription", "completed", 999) };
        assert!(closed(&ended, cutoff));
        assert!(!closed(&Facts { access_until_micros: 1_000, ..ended.clone() }, cutoff), "access until the cutoff");
        assert!(!closed(&Facts { chain_last: true, ..ended.clone() }, cutoff));
        assert!(!closed(&Facts { first_paid: true, ..ended.clone() }, cutoff));
        assert!(!closed(&Facts { owned: true, ..facts("non_consumable", "completed", 999) }, cutoff));
        for f in [
            Facts { has_work: true, ..facts("consumable", "completed", 999) },
            Facts { owned: true, ..facts("consumable", "completed", 999) },
            Facts { leased: true, ..facts("consumable", "completed", 999) },
            Facts { blocked: true, ..facts("consumable", "completed", 999) },
        ] {
            assert!(!closed(&f, cutoff));
        }
    }

    #[test]
    fn scrub_removes_ids() {
        let row = json!({
            "id": "google:GPA.1", "store": "google", "user_id": "p-1", "previous_user_id": "p-0",
            "app_instance_id": "dev", "purchase_token": "tok", "price_micros": 990000, "x": 1,
            "attempts": 3, "lease_until_micros": 5, "country": "DE"
        });
        let out = scrub_purchase(&row, "google");
        assert_eq!(out["user_id"], erased_user_id("p-1"));
        assert_eq!(out["previous_user_id"], erased_user_id("p-0"));
        assert_eq!(out["purchase_token"], "tok");
        assert_eq!(out["price_micros"], 990000);
        assert_eq!(out["country"], "DE");
        for gone in ["app_instance_id", "x", "attempts", "lease_until_micros"] {
            assert!(out.get(gone).is_none(), "{gone}");
        }
        let empty = scrub_purchase(&json!({"user_id": "", "previous_user_id": ""}), "google");
        assert_eq!(empty["previous_user_id"], "", "an empty id stays empty");
        for account_store in ["amazon", "meta", "telegram"] {
            let out = scrub_purchase(&json!({"purchase_token": "amzn-user"}), account_store);
            assert_eq!(out["purchase_token"], erased_user_id("amzn-user"), "{account_store}");
        }
    }

    #[test]
    fn scrub_log_keeps_details_of_allowed_events_only() {
        let t = scrub_log("transferred", "user a -> b", 7);
        assert_eq!(t["event"], "transferred");
        assert_eq!(t["at_micros"], 7);
        assert!(t.get("details").is_none());
        assert!(scrub_log("verified", "user=p-1 product=gems", 7).get("details").is_none());
        assert_eq!(scrub_log("counted_refund", "990000 granted", 7)["details"], "990000 granted");
        assert_eq!(scrub_log("partial_refund", "500", 7)["details"], "500");
    }

    #[test]
    fn scrub_order_hashes_accounts() {
        let out = scrub_order("steam_order", &json!({"order_id": 5, "steam_id": "7656", "user_id": "p-1"}));
        assert_eq!(out["steam_id"], erased_user_id("7656"));
        assert_eq!(out["user_id"], erased_user_id("p-1"));
        assert_eq!(out["order_id"], 5);
        assert_eq!(out["table"], "steam_order");
        let numeric = scrub_order("steam_order", &json!({"steam_id": 76561198000000000u64}));
        assert_eq!(numeric["steam_id"], erased_user_id("76561198000000000"), "a numeric id is hashed too");
    }

    #[test]
    fn object_key_layout() {
        assert_eq!(object_key("/purser/", 20440, 1_766_000_000_000, 3), "purser/dt=2025-12-18/1766000000000-3.jsonl");
        assert_eq!(object_key("", 20440, 1, 0), "dt=2025-12-18/1-0.jsonl");
    }

    #[test]
    fn put_is_signed() {
        let s = Settings::parse(DEST).unwrap();
        let call = put(&s, "AKID:secret", "purser/dt=2025-12-18/1-0.jsonl", "{}\n", 1_766_000_000_000).unwrap();
        assert_eq!(call.method, "PUT");
        assert_eq!(call.url, "https://s3.us-east-1.amazonaws.com/bkt/purser/dt%3D2025-12-18/1-0.jsonl");
        assert!(call.headers.iter().any(|(k, _)| *k == "x-amz-content-sha256"));
        assert!(call.headers.iter().any(|(k, v)| *k == "Authorization" && v.starts_with("AWS4-HMAC-SHA256")));
        assert!(call.headers.iter().any(|(k, v)| *k == "Content-Type" && v == "application/x-ndjson"));
        assert!(put(&s, "", "k", "", 0).is_err());
        assert!(put(&s, "nocolon", "k", "", 0).is_err());
    }
}
