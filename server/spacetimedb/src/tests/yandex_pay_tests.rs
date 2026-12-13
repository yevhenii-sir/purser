//! Yandex Pay.

use super::*;
use purser_core::yandex_pay::testing as yt;

/// The build's key and its id in the store.
pub(super) const YA_APP: &str = "yandex_pay:com.studio.game.web";
pub(super) const YA_ID: &str = "com.studio.game.web";
pub(super) const YA_KEY: &str = "ya-api-key-1";

pub(super) fn add_yandex_pay_build(w: &World) {
    w.as_admin(false);
    let app = json!({
        "store_app_id": YA_ID, "platform": "web", "store": "yandex_pay", "game_key": "game", "delivery": "spacetimedb",
        "spacetime_url": "https://maincloud.spacetimedb.com", "spacetime_db": "game-db",
        "grant_reducer": "billing_grant", "revoke_reducer": "billing_revoke",
    });
    w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::admin_upsert_game_app(ctx, app.to_string())).unwrap();
    let products = json!([
        { "app_id": YA_APP, "product_id": "gems", "kind": "consumable", "price_micros": 299_000_000, "currency": "RUB", "title": "Pile of gems" },
        { "app_id": YA_APP, "product_id": "vip", "kind": "subscription", "price_micros": 499_000_000, "currency": "RUB" },
        { "app_id": YA_APP, "product_id": "usd_item", "kind": "consumable", "price_micros": 990_000, "currency": "USD" },
    ]);
    w.test.with_reducer_tx(TestAuth::internal(), |ctx| crate::admin_upsert_products(ctx, products.to_string())).unwrap();
    w.set_secret(purser_core::yandex_pay::MERCHANT_ID, yt::MERCHANT);
    w.set_secret(purser_core::yandex_pay::API_KEY, YA_KEY);
    w.script("POST https://pay.yandex.ru/api/merchant/v1/orders ", 200, r#"{"status":"success","data":{"paymentUrl":"https://pay.yandex.ru/l/abc"}}"#);
    w.script("POST https://sandbox.pay.yandex.ru/api/merchant/v1/orders ", 200, r#"{"status":"success","data":{"paymentUrl":"https://sandbox.pay.ya.ru/l/abc"}}"#);
    w.script(&format!("GET {}", purser_core::yandex_pay::JWKS_URL), 200, &yt::jwks(yt::KID));
    w.script(&format!("GET {}", purser_core::yandex_pay::SANDBOX_JWKS_URL), 200, &yt::jwks(yt::KID));
}

pub(super) fn ya_checkout(w: &World, product: &str, user: &str, sandbox: bool) -> crate::web::Answer {
    let r = crate::yandex_pay::CheckoutRequest {
        app_id: YA_APP.into(),
        product_id: product.into(),
        user_id: user.into(),
        return_url: "mygame://shop".into(),
        sandbox,
        attribution: Default::default(),
    };
    crate::yandex_pay::checkout(&mut w.ctx(), &r)
}

pub(super) fn ya_status(w: &World, order: &str, user: &str) -> crate::web::Answer {
    let r = crate::yandex_pay::StatusRequest { app_id: YA_APP.into(), user_id: user.into(), order_id: order.into() };
    crate::yandex_pay::checkout_status(&mut w.ctx(), &r)
}

/// What `GET /v1/orders/{order}` answers from now on.
pub(super) fn ya_order_is(w: &World, order: &str, payment_status: &str, refunds: &[&str]) {
    let needle = format!("GET https://pay.yandex.ru/api/merchant/v1/orders/{order}");
    w.fake.borrow_mut().overrides.retain(|(n, ..)| *n != needle);
    w.script(&needle, 200, &yt::order_answer(order, payment_status, "299.00", refunds));
}

pub(super) fn ya_webhook(w: &World, order: &str, payment_status: &str) -> crate::web::Answer {
    let token = yt::token(yt::KID, &yt::order_event(yt::MERCHANT, order, payment_status), w.now_secs());
    crate::yandex_pay::handle_webhook(&mut w.ctx(), &token)
}

fn order_id(answer: &crate::web::Answer) -> String {
    answer.1["order_id"].as_str().unwrap().to_string()
}

#[test]
fn yandex_pay_orders_are_paid_on_the_payment_page_and_granted_from_the_webhook() {
    let w = World::new();
    add_yandex_pay_build(&w);
    let (http, body) = ya_checkout(&w, "gems", "player-1", false);
    assert_eq!((http, body["url"].as_str()), (200, Some("https://pay.yandex.ru/l/abc")), "{body}");
    let order = order_id(&(http, body));
    let call = w.fake.borrow().calls.iter().find(|c| c.starts_with("POST https://pay.yandex.ru/api/merchant/v1/orders")).cloned().unwrap();
    assert!(call.contains(&format!("[auth=Api-Key {YA_KEY}]")) && call.contains(&format!(r#""orderId":"{order}""#)), "{call}");
    assert!(call.contains(r#""amount":"299.00""#) && call.contains(r#""onSuccess":"mygame://shop""#), "{call}");
    assert_eq!(ya_checkout(&w, "usd_item", "player-1", false).0, 400, "a price in another currency than RUB");
    assert_eq!(ya_checkout(&w, "vip", "player-1", false).0, 400, "no subscriptions");
    let bad_return = crate::yandex_pay::CheckoutRequest {
        app_id: YA_APP.into(),
        product_id: "gems".into(),
        user_id: "player-1".into(),
        return_url: "javascript://x".into(),
        sandbox: false,
        attribution: Default::default(),
    };
    assert_eq!(crate::yandex_pay::checkout(&mut w.ctx(), &bad_return).0, 400);

    // Still on the payment page.
    ya_order_is(&w, &order, "PENDING", &[]);
    assert_eq!(ya_status(&w, &order, "player-1").1["status"], "pending_or_canceled");
    assert_eq!(ya_status(&w, &order, "player-2").0, 403);

    // Paid: the webhook names the order, the order is read back and granted.
    ya_order_is(&w, &order, "CAPTURED", &[]);
    let (http, answer) = ya_webhook(&w, &order, "CAPTURED");
    assert_eq!((http, answer["status"].as_str()), (200, Some("success")), "{answer}");
    let id = format!("yandex_pay:{order}");
    let p = find(&w, &id).expect("ledger row");
    assert_eq!((p.status.as_str(), p.user_id.as_str(), p.environment.as_str()), (status::COMPLETED, "player-1", "production"));
    assert_eq!((p.price_micros, p.currency.as_str()), (299_000_000, "RUB"));
    assert_eq!(w.calls("/call/billing_grant"), 1);
    assert_eq!(ya_status(&w, &order, "player-1").1["status"], "success");
    ya_webhook(&w, &order, "CAPTURED");
    assert_eq!(w.calls("/call/billing_grant"), 1, "a repeated webhook grants once");

    // A refund of part of it keeps the purchase; the rest of it revokes it.
    ya_order_is(&w, &order, "PARTIALLY_REFUNDED", &["100.00"]);
    ya_webhook(&w, &order, "PARTIALLY_REFUNDED");
    let p = find(&w, &id).unwrap();
    assert_eq!((p.status.as_str(), p.refunded_micros), (status::COMPLETED, 100_000_000));
    ya_order_is(&w, &order, "REFUNDED", &["100.00", "199.00"]);
    ya_webhook(&w, &order, "REFUNDED");
    assert_eq!(find(&w, &id).unwrap().status, status::REVOKED);
    assert_eq!(w.calls("/call/billing_revoke"), 1);
    assert_eq!(ya_status(&w, &order, "player-1").1["status"], "revoked");
}

#[test]
fn yandex_pay_webhooks_must_be_signed_by_yandex_for_the_builds_merchant() {
    let w = World::new();
    add_yandex_pay_build(&w);
    let order = order_id(&ya_checkout(&w, "gems", "player-1", false));
    ya_order_is(&w, &order, "CAPTURED", &[]);
    let now = w.now_secs();

    let other_key = yt::token("unknown-key", &yt::order_event(yt::MERCHANT, &order, "CAPTURED"), now);
    let (http, answer) = crate::yandex_pay::handle_webhook(&mut w.ctx(), &other_key);
    assert_eq!((http, answer["reasonCode"].as_str()), (401, Some("UNAUTHORIZED")), "{answer}");
    let other_merchant = yt::token(yt::KID, &yt::order_event("11111111-2222-5333-8444-555555555555", &order, "CAPTURED"), now);
    assert_eq!(crate::yandex_pay::handle_webhook(&mut w.ctx(), &other_merchant).0, 403);
    let expired = yt::token(yt::KID, &yt::order_event(yt::MERCHANT, &order, "CAPTURED"), now - 3_600);
    assert_eq!(crate::yandex_pay::handle_webhook(&mut w.ctx(), &expired).1["reasonCode"], "TOKEN_EXPIRED");
    assert_eq!(crate::yandex_pay::handle_webhook(&mut w.ctx(), "not a token").0, 400);
    assert!(find(&w, &format!("yandex_pay:{order}")).is_none(), "nothing granted");
    assert_eq!(w.calls(&format!("GET https://pay.yandex.ru/api/merchant/v1/orders/{order}")), 0, "refused tokens are not looked up");

    // An order of another shop of the merchant: acknowledged, nothing done.
    let foreign = yt::token(yt::KID, &yt::order_event(yt::MERCHANT, "site-order-17", "CAPTURED"), now);
    assert_eq!(crate::yandex_pay::handle_webhook(&mut w.ctx(), &foreign).0, 200);

    // The keys were fetched once for all of these.
    assert_eq!(w.calls(&format!("GET {}", purser_core::yandex_pay::JWKS_URL)), 1);
    assert_eq!(ya_webhook(&w, &order, "CAPTURED").0, 200);
    assert_eq!(w.calls(&format!("GET {}", purser_core::yandex_pay::JWKS_URL)), 1, "cached");
    assert_eq!(find(&w, &format!("yandex_pay:{order}")).unwrap().status, status::COMPLETED);
}

#[test]
fn a_lost_yandex_pay_webhook_is_made_up_by_the_status_request_and_the_worker() {
    let w = World::new();
    add_yandex_pay_build(&w);
    keep_google_token_valid(&w, 90);
    // The player waits: the status request reads the order itself, at most every 15 seconds.
    let first = order_id(&ya_checkout(&w, "gems", "player-1", false));
    ya_order_is(&w, &first, "PENDING", &[]);
    assert_eq!(ya_status(&w, &first, "player-1").1["status"], "pending_or_canceled");
    ya_order_is(&w, &first, "CAPTURED", &[]);
    assert_eq!(ya_status(&w, &first, "player-1").1["status"], "pending_or_canceled", "looked up a moment ago");
    w.advance_clock(16);
    assert_eq!(ya_status(&w, &first, "player-1").1["status"], "success");

    // The player left: the worker reads the order two minutes after the checkout.
    let second = order_id(&ya_checkout(&w, "gems", "player-1", false));
    ya_order_is(&w, &second, "CAPTURED", &[]);
    w.advance_clock(121);
    w.run_worker();
    w.run_drainers();
    assert_eq!(find(&w, &format!("yandex_pay:{second}")).unwrap().status, status::COMPLETED);

    // An order that failed is closed and not read again; one never paid is read a few times, then forgotten.
    let failed = order_id(&ya_checkout(&w, "gems", "player-1", false));
    let open = order_id(&ya_checkout(&w, "gems", "player-1", false));
    ya_order_is(&w, &failed, "FAILED", &[]);
    ya_order_is(&w, &open, "PENDING", &[]);
    for _ in 0..8 {
        w.advance_clock(8 * 3_600);
        w.run_worker();
    }
    assert_eq!(w.calls(&format!("GET https://pay.yandex.ru/api/merchant/v1/orders/{failed}")), 1);
    assert_eq!(w.calls(&format!("GET https://pay.yandex.ru/api/merchant/v1/orders/{open}")), 5);
    let pruned = std::cell::Cell::new(0);
    w.write(|tx| pruned.set(crate::yandex_pay::prune_unpaid(tx, NOW_MICROS + 8 * 86_400_000_000, 100)));
    assert_eq!(pruned.get(), 2, "the failed and the unpaid order; the paid ones stay");
    assert_eq!(ya_status(&w, &first, "player-1").1["status"], "success");
}

#[test]
fn yandex_pay_sandbox_orders_use_the_sandbox_and_the_merchant_id() {
    let w = World::new();
    add_yandex_pay_build(&w);
    let order = order_id(&ya_checkout(&w, "gems", "player-1", true));
    let call = w.fake.borrow().calls.iter().find(|c| c.starts_with("POST https://sandbox.pay.yandex.ru/")).cloned().unwrap();
    assert!(call.contains(&format!("[auth=Api-Key {}]", yt::MERCHANT)), "{call}");
    w.script(
        &format!("GET https://sandbox.pay.yandex.ru/api/merchant/v1/orders/{order}"),
        200,
        &yt::order_answer(&order, "CAPTURED", "299.00", &[]),
    );
    assert_eq!(ya_webhook(&w, &order, "CAPTURED").0, 200);
    assert_eq!(w.calls(&format!("GET {}", purser_core::yandex_pay::SANDBOX_JWKS_URL)), 1, "the sandbox's keys");
    assert_eq!(find(&w, &format!("yandex_pay:{order}")).unwrap().environment, "sandbox");

    w.write(|tx| {
        let mut app = tx.db.game_app().app_id().find(YA_APP.to_string()).unwrap();
        app.allow_sandbox = false;
        tx.db.game_app().app_id().update(app);
    });
    assert_eq!(ya_checkout(&w, "gems", "player-1", true).0, 403);
}

#[test]
fn support_refunds_a_yandex_pay_order_from_the_admin_page() {
    let w = World::new();
    add_yandex_pay_build(&w);
    let order = order_id(&ya_checkout(&w, "gems", "player-1", false));
    ya_order_is(&w, &order, "CAPTURED", &[]);
    ya_webhook(&w, &order, "CAPTURED");
    let id = format!("yandex_pay:{order}");

    let refund_url = format!("POST https://pay.yandex.ru/api/merchant/v2/orders/{order}/refund");
    w.script(&refund_url, 200, r#"{"status":"success","data":{"operation":{"operationId":"op-1","orderId":"x","operationType":"REFUND","status":"PENDING","amount":"299.00"}}}"#);
    let r = proc_json(crate::store_actions::admin_refund_purchase(&mut w.ctx(), id.clone(), "charged twice".into()));
    assert_eq!(r["ok"], true, "{r}");
    let call = w.fake.borrow().calls.iter().find(|c| c.starts_with(&refund_url)).cloned().unwrap();
    assert!(call.contains(r#""refundAmount":"299.00""#) && call.contains(&format!("purser-refund-{order}")), "{call}");
    assert_eq!(find(&w, &id).unwrap().status, status::COMPLETED, "the refund is still running in Yandex Pay");

    // Done: the webhook revokes it.
    ya_order_is(&w, &order, "REFUNDED", &["299.00"]);
    ya_webhook(&w, &order, "REFUNDED");
    assert_eq!(find(&w, &id).unwrap().status, status::REVOKED);
    let r = proc_json(crate::store_actions::admin_refund_purchase(&mut w.ctx(), id, String::new()));
    assert!(r["error"].as_str().unwrap().contains("ERR_NOT_REVOCABLE"), "{r}");
}

#[test]
fn the_setup_check_reads_yandex_pay_keys_and_prices() {
    let w = World::new();
    add_yandex_pay_build(&w);
    w.set_secret(purser_core::yandex_pay::TAX, "9");
    w.script("GET https://pay.yandex.ru/api/merchant/v1/orders/ya000", 401, r#"{"status":"fail","reasonCode":"UNAUTHORIZED"}"#);
    let opts: crate::doctor::Options = serde_json::from_value(json!({ "online": true })).unwrap();
    let report = crate::doctor::check_app(&mut w.ctx(), YA_APP, &opts).unwrap();
    let check = |id: &str| report["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).cloned().unwrap_or(Value::Null);
    assert_eq!(check("yandex_pay_tax")["level"], "fail");
    assert_eq!(check("yandex_pay_api")["level"], "fail", "{}", check("yandex_pay_api"));
    let prices = check("yandex_pay_prices");
    assert!(prices["detail"].as_str().unwrap().contains("vip") && prices["detail"].as_str().unwrap().contains("usd_item"), "{prices}");
}
