# Purser server: in-app purchase billing on SpacetimeDB

A replacement for Adapty: a SpacetimeDB module that verifies Google Play, App Store and Amazon Appstore purchases itself, keeps a transaction ledger, consumes/acknowledges Google purchases, delivers rewards into the game and sends events to GA4. The client engine doesn't matter: GameMaker, Unity and anything else work over plain HTTP+JSON.

This is the server reference: tables, secrets, the HTTP API and admin calls. To get started, see the [quick start](../README.md#quick-start).

- Your database name goes into `spacetime.json` (copy `spacetime.example.json`) for `seed.py`, `bulk_setup.py`, `setup_google.py` and `mcp_server.py`; `backup.py`, `migrate.py`, `publish_check.py` and `upgrade.py` take it as an argument. The scripts use the token of `spacetime login`, or `PURSER_TOKEN` when it is set.
- `upgrade.py` — upgrades a database through every release after the one it runs, in order, in place (a release's migration matches the release before it); `releases.py` is what it and `publish_check.py` know about Purser's releases. See [docs/self-hosting.md](../docs/self-hosting.md#upgrading).
- `mcp_server.py` — an MCP server for Claude and other MCP clients; see [docs/mcp.md](../docs/mcp.md).
- SpacetimeDB **2.19.0**, HTTP handlers (`features = ["unstable"]`, beta).
- `core/` — pure logic without SpacetimeDB (JWT, parsing store responses and notifications, delivery contract), covered by tests.
- `spacetimedb/` — the module: tables, admin reducers, HTTP routes, ledger and worker.

```
client ──POST /verify/<store>──▶ billing ──▶ Google / Apple / Amazon API (verification)
                                         │
                                         ├─▶ purchase ledger (verified)
                                         ├─▶ delivery to the game: SpacetimeDB reducer or webhook  (granted)
                                         ├─▶ Google consume / acknowledge                         (completed)
                                         └─▶ GA4 purchase
Google RTDN / App Store Notifications V2 / Amazon RTN ──▶ /notify/<store> ──▶ renewals, refunds, expirations
```

## Tokens: one, or a new one every time?

| Target | How |
|---|---|
| SpacetimeDB HTTP API (billing → game database) | One long-lived token (`POST /v1/identity` → `{identity, token}`, the token has `exp: null`). Stored in `credential` as `spacetime_token` and sent as `Authorization: Bearer …`. No need to reconnect. |
| Google Play Developer API | A JWT (RS256) is signed with the service account key and exchanged for an OAuth token (valid for 1 h). The token is cached in `access_token_cache` and refreshed when less than 5 min remain. |
| App Store Server API | We sign the JWT ourselves (ES256, `.p8` key), valid for 50 min, cached per account + bundle id. |
| Amazon Receipt Verification Service | The shared key of the developer account is part of the request URL; nothing to refresh. |
| Steam `ISteamMicroTxn` | The publisher Web API key goes in the `x-webapi-key` header of every call (never in a URL); nothing to refresh. |
| Huawei IAP | The App ID and App secret are exchanged for an app-level token (client credentials, about 1 h), cached like Google's and sent as `Basic base64("APPAT:" + token)`. |
| Samsung (Galaxy Store Developer API) | A JWT (RS256, `iss` = the service account id, scope `publishing`) is signed with the service account's private key and exchanged for an access token at `devapi.samsungapps.com/auth/accessToken`; sent as `Bearer` with the `service-account-id` header. Samsung's tokens do not expire; the cache keeps one for an hour and drops it when an API refuses it. The receipt API (`iap.samsungapps.com/iap/v6/receipt`) takes no credentials. |
| Telegram Bot API | The bot token is part of the method URL (`/bot<token>/…`); errors never show it. Nothing to refresh. |
| Meta Horizon Store (`graph.oculus.com`) | The app access token `OC\|<App ID>\|<App secret>` goes in the `access_token` parameter (form body, or the query of GET calls); errors never show it. Nothing to refresh. |

## SpacetimeDB limitations to keep in mind

- An outgoing HTTP request from the module can fail or time out. That's why a ledger row is written first and every external step is retryable: whatever didn't finish is completed by the queue drainers (`drain.rs`) with backoff 1m → 5m → 15m → 1h → 3h → 6h → 12h.
- A client request spends at most 3 s on store and delivery calls, counted from its start, and a worker run at most 40 s (`ctx::Budget`): every call is cut at that deadline (and at 10 s, `net::TIMEOUT_SECS`). A request that waits for a call holds one of the host's module instances, which every route shares, so a store that hangs must not hold them for long. What a request leaves is due at once and wakes a drainer: `/verify` answers `success` once the reward is delivered and the consume / acknowledge follows seconds later, or `pending` when the delivery did not fit; a store look-up that does not answer in time is `502`, and the SDK sends the purchase again.
- Outboxes (integration events, alerts, Apple refund answers) are one-shot scheduled rows the host deletes before the call: every attempt first puts a stand-in row back (due 5 minutes later, one attempt more) and removes it when it ends, so an attempt cut short by a restart or a trap is made again, not lost.
- Queue drainers: up to `worker_lanes` (server setting, default 2, at most 8) run at once, each calling the stores and games one at a time, builds taking turns, so a slow store holds at most that many instances. A ledger write that leaves a purchase due (a request out of time, an admin grant, an import) starts them at once, the minute worker (`process_pending`) when retries come due; a build whose host does not answer is left for a minute. `/healthz` reports the queue (`due_purchases`, `oldest_due_secs`), says `backlog` when a purchase has waited 15 minutes, and the `queue_behind` alert names the build.
- HTTP to private addresses (`127.0.0.1`, `10.x`, …) is forbidden: the webhook and the game database must be publicly reachable.
- HTTP handlers are in beta. If the API breaks, the same logic can be called as procedures through the stable `POST /v1/database/<db>/call/<procedure>`.

## Admin panel

`https://maincloud.spacetimedb.com/v1/database/<your-billing-db>/route/admin` — a page for configuration without the CLI. The module serves it itself (`GET /admin`), so no separate hosting is needed. On a self-hosted server where `/sql` and `/logs` are closed to the outside, open the admin panel through an SSH tunnel ([docs/self-hosting.md](../docs/self-hosting.md)).

Features:
- **Overview:** server status, counters (`admin_overview`), net revenue for 30 days, purchases by status, the purchases the worker still has to finish with what each waits for (`running`, `blocked` until the setup is fixed, the game's answer, `due`, `retry`, `later`) and its error.
- **Revenue:** net revenue, refunds, purchases, subscriptions and MRR in USD, charts and breakdowns by app, product and currency; see [docs/analytics.md](../docs/analytics.md).
- **Apps:** one page per app (its Android and iOS builds share a `game_key`) with the tabs **Setup** (setup check, URLs to paste into the stores), **Products** (one table for both builds, **Import from Google Play**, copy to iOS), **Delivery** (also Steam settings of Steam builds), **Paywalls** (placements, paywalls and A/B tests, [docs/paywalls.md](../docs/paywalls.md)), **Integrations** (with **Resend** for dropped events), **Keys** (every secret the builds need and where it comes from), **Purchases** and **Revenue**. The **Add an app** wizard creates an app end to end. The apps list reads one row per build from `admin_apps_summary`; each build keeps its own product price (e.g. a higher App Store price).
- **Developer accounts:** keys shared by every app of an account. **Server:** allowed SpacetimeDB hosts, the public address, the worker (`worker_lanes`, `retention_days`), all secrets by scope.
- **Secrets:** list of names and writing new values (a `.json` / `.p8` file can be uploaded). The page never reads or displays values.
- **Integrations:** connecting AppsFlyer, event names, “Send test event”.
- **Purchases:** the newest purchases of a period, filtered by app and status on the server (`admin_list_purchases`); search by player, transaction id or token; purchase history; “Retry now”; refund a Google Play order and extend a Google Play or App Store subscription in the store; manual grant; entitlements check.
- **Player profile** (`#player/<user_id>`, opened from **Open player** on Purchases, “Find player / transaction” in Ctrl+K, or any player id in a table or purchase): one player across every app: builds seen, first and last purchase, spending in USD (same rules as Revenue), entitlements exactly as `/entitlements` returns them, every ledger row, attribution ids, delivery problems. Actions: manual grant, revoke (with a confirmation and a reason), retry now, copy ids. Data comes from the `admin_user_profile` and `admin_find_player` procedures.
- Module **Logs** and **Admins**.
- **Alerts:** Telegram, Slack, Discord or webhook messages about failing deliveries, rejected store keys, dropped integration events, silent or rejected store notifications; see [docs/alerts.md](../docs/alerts.md).

Sign in with the database owner's token:

```bash
spacetime login show --token
```

Only the owner can read private tables, and admin reducers check the identity against the `admin` table. The page itself contains nothing secret. The token is stored only in the browser: in `sessionStorage`, or in `localStorage` if “Remember” is checked. The page is served with CSP (`connect-src 'self'`), `X-Frame-Options: DENY` and `no-store`.

## Configuration

Everything is configured through admin reducers. Admins are the identity that published the database (`init`, the **owner**) plus anyone added on the Admins page. If the module was published over a database created in the dashboard, `init` did not run: the owner adds itself with `spacetime sql <db> "INSERT INTO admin (identity, protected, role, name, added_by, added_at_micros, game_keys) VALUES (0x<your identity>, true, 'admin', '', '', 0, '')"` (only the owner can write private tables) and starts the worker with `spacetime call <db> admin_ensure_worker`. The admin page does both with one button. All tables are private: only the owner can read them via `spacetime sql`.

### Apps (`game_app`)

One row = one **build**: an app in one store. The builds of the same game (Google Play, App Store, Amazon Appstore, ...) share a common `game_key`, so purchases are visible on all of them.

| Field | Meaning |
|---|---|
| `store_app_id` | the build's id in its store: the package / bundle id for Google Play, the App Store, Amazon, Huawei and Samsung (part of the store API calls), the Steam App ID, any id for a web build. Builds of different stores may share it: the build's key is `{store}:{store_app_id}` (e.g. `google:com.example.mygame`, `apple:com.example.mygame`), which every other admin call, table and secret scope uses as `app_id` |
| `platform` | `android` \| `ios` \| `amazon` \| `steam` \| `web` |
| `store` | `google` \| `apple` \| `amazon` \| `huawei` \| `samsung` \| `meta` \| `steam` \| `stripe` \| `xsolla` \| `telegram`; empty = the platform's default store (`android` → `google`, `ios` → `apple`, `amazon` → `amazon`, `steam` → `steam`). A `web` build must name its store |
| `game_key` | shared game key for `/entitlements` |
| `account` | secrets profile (developer account), see below |
| `delivery` | `spacetimedb` \| `spacetimedb_idc` \| `webhook` \| `none` (the game needs no server of its own, the client grants the reward, see “Games without a backend”) |
| `spacetime_url`, `spacetime_db`, `grant_reducer`, `revoke_reducer` | for `spacetimedb`: each reducer takes one `BillingEvent` |
| `spacetime_db` (`spacetimedb_idc`) | the game database's identity (64 hex digits): a database on the same SpacetimeDB server or cluster, called through inter-database calls (`purser_grant` / `purser_revoke`, once per call, no token; docs/game-integration.md) |
| `webhook_url` | for `webhook` (https only) |
| `allow_sandbox` | accept sandbox / license-tester purchases (needed for App Review and QA) |
| `client_consumes` | the client consumes in Google itself (for example, while purchases still go through Adapty). Off (default): a consumable that Google reports as already consumed but that isn't in the ledger is rejected, see “Protection against double grants” |
| `apple_refund_mode` | App Store builds: how refund requests (`CONSUMPTION_REQUEST`) are answered: empty / `off`, `inform`, `prefer`; see [docs/store-setup.md](../docs/store-setup.md#refund-requests). Answers wait in `apple_consumption_outbox` |

The admin page names an app by its `game_key` unless it has a display name in `app_profile` (`game_key`, `display_name`), set with `admin_set_app_name(game_key, name)` (empty removes it) or the pencil next to the app's name. The key itself never changes: paywalls, placements, revenue and shared entitlements are keyed by it.

### SpacetimeDB hosts for delivery (`spacetime_host`)

The game's `spacetime_token` is sent to `spacetime_url`. That's why delivery only goes over `https://` and only to allowed hosts. `maincloud.spacetimedb.com` is always allowed. Your own servers, e.g. `stdb.example.com`, are added to the `spacetime_host` table: in the admin panel it's Settings → Server → SpacetimeDB hosts, via CLI — `admin_add_spacetime_host` / `admin_remove_spacetime_host`, via `seed.py` — the `spacetime_hosts.json` file.

Only the **database owner** can change the list, regular admins can't: otherwise an admin could redirect delivery, along with the token, to their own server. An app with a disallowed host won't be saved. If a host is removed, delivery to it fails and keeps retrying until the app is moved to another host.

### Stores and platforms

Every per-store fact lives in one registry, [`core/src/registry.rs`](core/src/registry.rs): the platforms a store serves, its secrets (and which are per developer account), its routes, whether purchases come from client receipts (`/verify/<store>`) or webhooks (`/notify/<store>` only), what happens after the grant (Google consume / acknowledge, a client-side finish, nothing), whether the store reports prices, account binding, catalog import and subscription re-checks. The module's routes, verification, setup check and secret names and the admin page (`admin-ui/src/lib/registry.json`, a snapshot kept in sync by a test) read it.

| Store | Platform | Verification | Notifications | Secrets |
|---|---|---|---|---|
| `google` | `android` | `/verify/google` (purchase token) | `/notify/google` (RTDN, Pub/Sub push with an OIDC token of the build's service account) | `google_service_account_json` |
| `apple` | `ios` | `/verify/apple` (transaction id) | `/notify/apple` (ASSN V2) | `apple_issuer_id`, `apple_key_id`, `apple_private_key_p8`, `apple_notification_secret` |
| `amazon` | `amazon` | `/verify/amazon` (receipt id + Amazon user id) | `/notify/amazon?app=<app_id>` (RTN via SNS) | `amazon_shared_secret` |
| `xsolla` | `web` | none: checkout `/checkout/xsolla`, granted by webhooks | `/notify/xsolla?app=<app_id>` (signed webhooks) | `xsolla_project_id`, `xsolla_api_key`, `xsolla_webhook_secret` |
| `stripe` | `web` | webhooks; `/checkout/stripe` creates the Checkout Session, `/verify/stripe` confirms one after the redirect, `/manage/stripe` opens the customer portal | `/notify/stripe?app=<app_id>` (signed webhooks) | `stripe_secret_key`, `stripe_webhook_secret` |
| `steam` | `steam` | `/checkout/steam` (server `InitTxn`), then `/verify/steam` (order id) | none: the worker polls `GetReport` | `steam_publisher_key` |
| `huawei` | `huawei` | `/verify/huawei` (purchase token; subscriptions also the `subscriptionId` as `order_id`) | `/notify/huawei?app=<app_id>&secret=` (server notifications v2, looked up again) | `huawei_client_id`, `huawei_client_secret`, `huawei_notify_secret`, `huawei_site` |
| `samsung` | `android` | `/verify/samsung` (the `purchaseId` as `purchase_token`) | `/notify/samsung?app=<app_id>` (Instant Server Notifications, RS256 with the IAP key, looked up again) | `samsung_service_account_id`, `samsung_private_key`, `samsung_iap_public_key`, `samsung_package_name` |
| `telegram` | `web` | none: `/checkout/telegram` creates an invoice link of the bot, `/checkout/telegram/status` answers from the ledger | `/notify/telegram?app=<app_id>` (the bot's webhook, `X-Telegram-Bot-Api-Secret-Token`) | `telegram_bot_token`, `telegram_webhook_secret` |
| `yandex_pay` | `web`, `android`, `ios` | none: `/checkout/yandex_pay` creates an order and its payment page, `/checkout/yandex_pay/status` answers from the ledger (an open order is read from Yandex Pay) | `/notify/yandex_pay` as the Callback URL (Yandex Pay calls `…/v1/webhook`; JWT signed with ES256, looked up again) | `yandex_pay_merchant_id`, `yandex_pay_api_key`, `yandex_pay_tax` (optional) |
| `meta` | `android` | `/verify/meta` (Meta user id as `store_user_id` + a user proof as `store_user_proof`; `order_id` optional) | none: subscriptions are re-checked by the worker | `meta_app_id`, `meta_app_secret` |

### Products (`product`)

`kind`: `consumable` (Google consume), `non_consumable` (acknowledge), `subscription` (acknowledge). Amazon `CONSUMABLE` / `ENTITLED` / `SUBSCRIPTION` receipts must match the kind. `price_micros` + `currency` are used for GA4 revenue when neither the store nor the client sent a price.

`catalog_id` is the app's own id of the product, the same in every store (the Unity config's product `id`): paywalls list it, `/entitlements` and webhook events (`catalog_product_id`) carry it, and the admin page shows one row per catalog id with each build's store id. Empty means the same as `product_id`, which is what a product needs while every store uses one id; set it when a store has its own id (a Stripe Price id, a reverse-domain App Store id, an Amazon term SKU). One catalog id per build; in `admin_upsert_products` a missing `catalog_id` keeps the stored one and an empty one clears it. Create in store sets it when the store's id differs. The ledger, store calls and revenue keep the store ids.

Optional store listing: `title`, `description`, and for subscriptions `period` (`P1W`, `P1M`, `P3M`, `P6M`, `P1Y`) and `apple_group` (App Store subscription group). They prefill **Create in store** and are written back when a product is created there; the store catalog import fills `period`, and the Unity config carries it as the fallback period. The store keeps its own copy: edits in the store consoles do not come back. In `admin_upsert_products` a field that is left out keeps its stored value; an empty string clears it.

### Secrets (`credential`) — bound to an app or an account

A secret key is `{scope}/{name}`, where scope is an app id, an account name or `default`. Lookup follows the chain **`{app_id}` → `{account}` → `default`**. This way apps from different Google Play / App Store Connect accounts and games on different SpacetimeDB servers each use their own keys. The token cache is also split by the scope the key came from.

| `name` | What it is |
|---|---|
| `google_service_account_json` | JSON key of a service account with access to the app in Play Console (Financial data + Manage orders); its `client_email` is also who the RTDN push tokens must name |
| `apple_issuer_id`, `apple_key_id`, `apple_private_key_p8` | App Store Connect → Users and Access → Integrations → In-App Purchase |
| `apple_notification_secret` | optional secret in the Apple notifications URL |
| `amazon_shared_secret` | Amazon Developer Console → Shared Key (one per developer account) |
| `xsolla_project_id`, `xsolla_api_key`, `xsolla_webhook_secret` | Xsolla Publisher Account: the project ID (not secret, kept with the keys), an API key (company-wide or per project), the project's webhook secret key |
| `stripe_secret_key` | Stripe secret key `sk_live_…` / `sk_test_…` or a restricted key `rk_…` (one per Stripe account) |
| `stripe_webhook_secret` | signing secret `whsec_…` of the build's webhook endpoint |
| `steam_publisher_key` | Steamworks publisher Web API key (Users & Permissions → Manage Groups; one per publisher group) |
| `spacetime_token` | long-lived token of an identity trusted by the game module |
| `webhook_secret` | HMAC key for webhook delivery |
| `archive_s3_access_key` | `ACCESS_KEY_ID:SECRET_ACCESS_KEY` of the archive's storage, `default` scope, allowed to put objects; see [docs/archive.md](../docs/archive.md) |
| `alert_telegram_bot_token`, `alert_slack_webhook_url`, `alert_discord_webhook_url`, `alert_webhook_secret` | alert channels, in the scope of the channel (`alert-<id>`; set them on the Alerts page); see [docs/alerts.md](../docs/alerts.md) |

### Loading: `seed.py`

```bash
cd server
cp -r seed.example secrets
python seed.py
```

In `secrets/` (the folder is in `.gitignore`) fill in `spacetime_hosts.json`, `apps.json`, `products.json`, `credentials.json`; key files are referenced in the `value_file` field. A build of `apps.json` gives `store_app_id` (its id in the store), `platform` and, when it is not the platform's default, `store`; the server keys it `{store}:{store_app_id}` (`google:com.example.mygame`), and the other files name the build by that key (`app_id`, a build's secret scope, `store_commission_by_app`). The script takes the server and database from `spacetime.json` (`--server` / `--database` override them) and calls `admin_add_spacetime_host`, `admin_upsert_game_app`, `admin_upsert_products`, `admin_set_credential`. Hosts are loaded first, because apps are validated against that list. Placeholders like `<…>` are skipped.

After `integrations.json` it loads, when present: `paywalls.json` (`admin_upsert_paywall`), `placements.json` (`admin_upsert_placement`; A/B tests are started in the admin page), `alerts.json` (`{"channels": [{name?, kind, enabled, settings, secret?, game_keys?, rules?}], "rules": {...}}` → `admin_upsert_alert_channel`, `admin_set_alert_rules`; channels are found by `name`, which defaults to the kind; a channel without `secret` keeps the stored one) and `settings.json` (`public_base_url`, `store_commission_percent`, `store_commission_by_app`, `store_commission_after_year_percent`, `retention_days` → `admin_set_setting`). The format of every file is in the docstring of `seed.py` and in `seed.example/`.

- `python seed.py --export DIR` writes the configuration of the database to `DIR` in the same format (owner only; it refuses a non-empty `DIR` without `--force`). Secret values are never read: `credentials.json` lists the keys that are set with the value `<set me>`, which `seed.py` skips until you fill it in.
- `python seed.py --init` is a guided first setup: it asks for the database, the app and its Google Play / App Store / Amazon builds, the delivery and the store keys (the questions come from the store registry), generates the notification secrets, writes the answers to `--dir` (default `secrets/`), uploads them, offers the Google Play catalog import, runs the setup check and prints the notification URLs and the Unity `BillingConfig` JSON.
- `python seed.py --check-all` runs the setup check of every enabled build of the database (`--jobs` at a time, default 4) and prints a table: OK / WARN / FAIL per build, the totals and every failed check; the exit code is 1 when anything failed.

### Many apps: `bulk_setup.py`

`python bulk_setup.py --apps apps.csv --products products.csv [--from-stores] [--dry-run]` creates or updates builds (`game_key,platform,store,store_app_id,account,delivery`) and products (`app_id,product_id,kind,catalog_id`, `app_id` = the build key) from CSV or JSON tables through `admin_upsert_game_app` and batched `admin_upsert_products`. Every row is checked first and errors are reported per line; an empty cell keeps the stored value, so a second run changes nothing; `--dry-run` prints the diff (new / changed / unchanged); `--from-stores` adds the products `admin_list_store_products` finds in Google Play and the App Store with their prices and periods. `setup_google.py` sets up any number of Google Play builds, 20 per call (all of them, or the ones named by `--package <package name>`). The order for hundreds of apps and the file formats: [docs/bulk-setup.md](../docs/bulk-setup.md).

### Setup check

`admin_check_app(app_id, options_json)` (a procedure; the app's **Setup** tab in the admin panel, `python seed.py --check-only`) checks one app and returns a report with a level (`ok` / `warn` / `fail`) and a fix for every item:

- the app and its products (Android products without a price are counted as 0 revenue);
- which secrets are set and from which scope; the service account's `client_email` (the account to invite in Play Console), the `.p8` key;
- Google Play API access with the app's permissions; App Store Server API access and, on the next run, whether Apple delivered the test notification to the server; whether Amazon RVS accepts the shared secret; whether Xsolla accepts the API key and lists the products as enabled virtual items; whether Stripe accepts the key (and its mode fits the build's sandbox setting) and every product is an active Stripe Price of the right type;
- whether store notifications arrive, and whether they are refused (a wrong secret, signature or push token); for Amazon the endpoint confirmation token to paste into the Developer Console;
- delivery: the host allowlist, the billing identity and its token, and that the game database has the grant / revoke reducers with the right number of arguments (they are never called); webhook reachability;
- GA4 (validation endpoint), AppsFlyer settings, purchases that keep failing.

`options_json`: `{"online": false}` checks only the configuration (no HTTP); `{"apple_test": false}` skips the Apple test notification. `admin_ping_webhook(app_id)` sends a signed `{"event":"ping"}` to the webhook.

One-click store setup (`store_setup.rs`; `base` is the public route base, the `public_base_url` setting wins): `admin_setup_apple_notifications(app_id, base)` sets the App Store Server Notifications URLs of the app through the App Store Connect API (Team key, Configure); `admin_setup_stripe_webhook(app_id, base, replace)` creates or repairs the build's Stripe webhook endpoint and stores its signing secret (Secrets); `admin_setup_google(json)` sets up the Google Cloud side of Google Play with a one-time access token of the project's owner: APIs, the service account and its key, the RTDN topic with Google Play's publisher grant and a push subscription per build, authenticated as the build's service account for the audience `purser-rtdn:<app_id>` (Secrets; `{"project", "app_ids", "access_token", "scope"?, "topic"?, "route"?, "new_key"?, "dry_run"?}`, also `server/setup_google.py`). The token is not stored. The setup check reports the App Store URLs (`apple_notification_url`) and the Stripe endpoint (`stripe_webhook_endpoint`). `admin_list_store_products(app_id)` lists the store catalog compared with the configured products: Google Play (one-time products and subscriptions with US prices) or the App Store (in-app purchases and subscriptions through the App Store Connect API, without prices; needs the Team key secrets `apple_connect_key_id` and `apple_connect_private_key_p8`, see [docs/store-setup.md](../docs/store-setup.md#catalog-import-optional)).

Creating products in the stores ([docs/store-setup.md](../docs/store-setup.md#creating-products-from-the-admin-page)):

- `admin_store_create_preview(json)` takes `{"app_ids": [...], "products": [{"product_id", "kind", "title", "description", "price_micros", "currency", "period", "apple_group"}]}` and returns, per build and product:
  - `create`;
  - `exists`, with the build's id in the store as `store_product_id`;
  - `unsupported` or `invalid`, with a `reason`;
  - plus the App Store subscription groups.
- `admin_store_create(json)` (a reducer, same input) queues one `store_create_job` per build and product.
- The scheduled `run_store_create_job` makes up to 8 store calls per run. Its steps are built by `purser_core::store_create`, each safe to repeat; a transient failure retries up to 6 times with backoff.
- A finished job writes the build's `product` row: the Stripe Price id, otherwise the product id.
- `admin_dismiss_store_job(id)` removes a job; a pending one stops.

### Admin roles and the audit log

Every admin entry point checks the caller's role (`purser_core::roles`):

| Role | May |
|---|---|
| Owner | everything; only the owner allows delivery hosts, imports purchases and manages admins with the Admin role |
| Admin | everything else, including keys (`admin_set_credential`) and editors, support and viewers |
| Editor | builds, products, store creation, paywalls, integrations, alerts, settings, FX, setup checks |
| Support | manual grants, revokes and retries of purchases |
| Viewer | read only |

Every role reads everything except secret values (the page only learns key names).

Managing admins:

- `admin_upsert_admin(json {identity, name, role, game_keys?})` adds an admin or changes one. `game_keys` limits the admin to those apps: they see and change only their builds, products, paywalls, integrations, purchases, players and revenue, and the secrets of their builds; server settings, developer account and default secrets, alerts, hosts, imports and admins need an admin without `game_keys` (`[ERR_SCOPE]` otherwise).
- `admin_remove_admin(identity)` removes one. Nobody can remove themselves or change their own role.
- `admin_me()` returns the caller's `{identity, name, role, owner}`.

Signing in through an OpenID Connect provider ([docs/self-hosting.md](../docs/self-hosting.md#sign-in-with-google-github-and-other-accounts)): `admin_set_sign_in(issuer, client_id)` (procedure, Admins: reads the provider's discovery document and keeps its authorization and token endpoints in the `sign_in` setting; an empty issuer turns it off), `admin_invite_admin(json {email, name, role, game_keys?})` (Admins: the first sign-in with this verified email within 7 days makes them an admin; inviting the same email again replaces the invitation), `admin_cancel_invite(email)`, `admin_upsert_domain_rule(json {domain, role, game_keys?, require_hosted_domain?})` (Admins: everyone with a verified email of `domain` joins as `role`, `viewer` or `support` only, on their first sign-in; public email domains are refused; `require_hosted_domain` also needs the token's `hd` claim to equal the domain; a change applies to who already joined through it), `admin_delete_domain_rule(domain)` (removes the rule and the admins who joined through it), and `admin_accept_invite()` (called by the admin page after a sign-in through the provider: claims the invitation of the token's verified email if the token was issued for this server's client). `GET /admin/sign-in` answers the provider the page signs in with (`{issuer, client_id, authorization_endpoint, token_endpoint}`, `{}` when none): all of it is public at the provider. Invitations are in `admin_invite`, domain rules in `admin_domain_rule`, people removed from a rule in `admin_domain_block`; admins who joined through either in `admin_sign_in` (identity, issuer, client id, email, `domain_rule`). Every admin check refuses their identity with a token of another issuer or client, and an admin of a domain rule also while the rule is gone or the token shows no verified address of its domain.

Moving to another server ([docs/moving-servers.md](../docs/moving-servers.md), `moving.rs`; Owner): `admin_set_move(mode, target)` (procedure: `paused` answers every client, server-key and store route with `503` + `Retry-After` and holds the worker, deliveries, integration events, alerts, Apple consumption answers and store product creation; `forwarding` sends every such route on to `target`, the new server's route base, after checking it answers `/healthz` with the same version, and counts what still arrives in `forwarded_daily`; an empty mode ends the move), `admin_mark_moved_in(from)` (the new database: copied from `from`; drops a carried-over move; empty clears it) and `admin_move_checklist()` (procedure, Read: per build whether purchases and store notifications reach this server since the move, provider sign-in, `spacetimedb_idc` builds and this database's identity, admins with tokens). `migrate.py --switch` calls them in order.

Admins who are not the owner cannot read private tables with `/sql`. The admin page reads through `admin_select(query_json)` instead (`{"table", "columns"?, "where"?: {"column", "equals": value or [values]}}`): it applies the role check, looks rows up through the table's indexes, returns only the asked columns and never credential values.

Every change is recorded in `admin_audit`: who, the reducer, the target and a short detail with secret-looking fields hidden. Rows are kept 180 days, at most 10 000.

Other admin reducers: `admin_set_setting("public_base_url", url)` (the route base `https://<host>/v1/database/<db>/route`, or a stable address of your own in front of it, see [docs/moving-servers.md](../docs/moving-servers.md); also `store_commission_percent`, `store_commission_after_year_percent`, `store_commission_by_app` for the proceeds estimate, see [docs/analytics.md](../docs/analytics.md), `analytics`: `full` (default), `light` or `off`, see [docs/analytics.md](../docs/analytics.md#analytics-modes), and `retention_days`: player profiles, attribution ids of players without an active subscription, paywall view counts and which players saw a paywall are deleted this many days after their last change, default 730; the ledger and revenue are kept), `admin_delete_game_app`, `admin_delete_product`, `admin_delete_credential`, `admin_upsert_admin`, `admin_remove_admin`, `admin_requeue_purchase(id)` (retry now), `admin_grant_manual(json)` (manual grant: compensations and promos; goes through the same ledger and delivery, not sent to GA4; its ledger id is `manual:<game_key>.<transaction_id>`), `admin_revoke_purchase(purchase_id, reason)` (procedure: revokes a purchase the player owns through the ledger; the game receives `revoke` with `reason = admin`; idempotent; the store still counts it bought, so a non-consumable or running subscription cannot be bought again), `admin_reinstate_purchase(purchase_id, note)` (procedure, Support: undoes an admin's revoke: the game receives `grant` with `reason = reinstated`, revenue and integrations stay as they are, a subscription period that ended meanwhile is only marked expired; a store refund is undone by the store only, `[ERR_NOT_REINSTATABLE]`), `admin_transfer_purchase(purchase_id, new_user_id)` (procedure, Support: moves an owned non-consumable or subscription to another player, `revoke` with `transfer` then `grant`), `admin_set_transfer_policy(game_key, json)` / `admin_transfer_policy(game_key)` (how restores move purchases between player ids: `{"mode": "always" | "cooldown" | "never", "cooldown_days", "max_transfers"}`; a refused restore answers `[ERR_TRANSFER_LIMIT]`), `admin_refund_purchase(purchase_id, note)` (procedure, Support: refunds a Google Play order in the store with `orders.refund` and access revoked, then revokes it as a store refund: revenue, integrations, the game's `revoke`; App Store purchases are refunded by Apple only), `admin_extend_subscription(purchase_id, days, reason)` (procedure, Support: moves the next renewal later, Google Play `defer` 1-365 days or App Store Extend Renewal Date 1-90 days with Apple's `reason` code 0-3, then reads the subscription back and grants the new expiry), `admin_export_player(game_key, user_id)` (procedure, Support: everything stored about a player of an app, for a GDPR access request) and `admin_erase_player(game_key, user_id)` (Support: deletes the profile, attributes, attribution ids and which paywalls the player saw; purchases stay for revenue under `erased:<hash>`, also in their history and the audit log).

**An admin revoke is not a refund.** Revenue and integrations stay as they are, because the store kept the money; the purchase is marked in the `admin_revoke` table. If the store refunds it later, the refund is counted then (and sent to integrations) without a second `revoke` to the game. A store purchase that the store still reports as active comes back when the player restores it: the store stays the source of truth for paid products.

## HTTP API

Base: `https://maincloud.spacetimedb.com/v1/database/<your-billing-db>/route`

Client routes (`/verify/*`, `/restore`, `/entitlements`, `/attributes`, `/paywall`, `/paywall/event`, `/offers/apple/sign`, `/checkout/*`) go through one guard (`client_guard.rs`, rules in `purser_core::client_api`):

- **The build.** `app_id` is the build's id in its store (package, bundle id, Steam App ID, the web build's id). Routes whose path names the store (`/verify/<store>`, `/checkout/<store>`, `/offers/apple/sign`, ...) need nothing else; the others (`/entitlements`, `/restore`, `/paywall`, `/paywall/event`, `/attributes`, `/redeem`, `/wallet`, `/wallet/spend`) also take `store` (`google`, `apple`, ...): a Google Play build and an App Store build may share an id. A missing `store` answers `400 [ERR_BAD_REQUEST]`. The game-backend routes `/server/*` take the same pair.

- **Player tokens.** A build with `client_auth = signed` refuses requests without `Authorization: Bearer <token>`: an HS256 JWT `{"sub": <user_id>, "exp": <unix seconds>, "aud": <game_key>}` (`aud` required: a token without it would work for every app sharing the secret) signed by the game's backend with the build's `client_auth_secret` (at least 32 characters; the Delivery tab creates one). The answer is `401 {"status": "error", "code": "ERR_CLIENT_AUTH"}`. An open build (the default) takes any `user_id`, so player ids must be hard to guess, and `/attributes` refuses personal keys (`email`, `phone`, `name`, `first_name`, `last_name`) there.
- **Rate limits.** Token buckets per player of a build, and per build for what costs the build something: store look-ups (`client_api::STORE_CALLS`, 600 a minute per build, taken by `/verify` and each `/restore` item only after the request was checked, so junk requests cannot use them up), `/attributes` (1,200) and `/paywall/event` (6,000). Per player (`client_api::limits`): `/verify` 30 a minute, `/restore` 6, `/entitlements` and `/paywall` 60, .... In open builds the player id is the client's word: anyone who knows a player's id can use up that player's bucket, so use ids nobody can guess, or player tokens (`client_auth = signed`). Over a limit: `429 {"code": "ERR_RATE_LIMITED"}` with `Retry-After: <seconds>`. Buckets live in `rate_bucket`; the worker deletes idle ones.
- **Signed answers.** With a `response_signing_key` (Ed25519 seed, 32 bytes base64; the Delivery tab creates one in the browser), `/entitlements` and `/restore` answers carry `X-Purser-Signature: <base64 signature of the exact body>`; `admin_response_public_key(app_id)` shows the public key games check it with.

### `POST /verify/<store>`: `/verify/google`, `/verify/apple`, `/verify/amazon`, `/verify/steam`, `/verify/huawei`, `/verify/samsung`, `/verify/meta`

One route per client-receipt store of the registry; a build's purchases go to its store's route. The body:

```json
{
  "app_id": "com.example.mygame",
  "user_id": "<player identity hex>",
  "product_id": "diamonds_150",
  "purchase_token": "<Google purchaseToken / Samsung purchaseId>",
  "order_id": "<Apple transactionId / Amazon receiptId (required) / Google orderId (optional)>",
  "store_user_id": "<Amazon userId (required for Amazon)>",
  "app_instance_id": "<Firebase app_instance_id, optional>",
  "price_micros": 2990000,
  "currency": "USD"
}
```

| HTTP | `status` | What the client should do |
|---|---|---|
| 200 | `success` | Reward granted. The transaction can be finished in the SDK. |
| 202 | `pending` | Purchase verified and recorded, the worker will deliver the reward. The transaction can be finished. |
| 200 | `pending_or_canceled` | Payment hasn't gone through yet (or was canceled). Retry later. |
| 200 | `expired` / `revoked` | Subscription expired / purchase refunded. |
| 400 | `invalid` / `error` | The store doesn't know this purchase, or the request is invalid. |
| 403 | `forbidden` | The consumable already belongs to another player or is bound to another account; the consumable was already consumed outside this server (`[ERR_CONSUMED_ELSEWHERE]`); sandbox is not allowed. |
| 502 / 500 | `error` | Store unavailable / configuration error. Retry later. |

The response also contains `transaction_id`, `product_id`, `is_sub`, `expires_date_ms`, `environment`, `delivery` (`client`: the game grants the reward; `server`: billing delivers it) and `message`. Only `revoked`, `expired`, `forbidden`, `invalid`, `pending`, `pending_or_canceled`, `success` and `error` are answered as `status`.

`/verify/steam` takes `{"app_id": "<Steam App ID>", "user_id": "...", "order_id": "<order_id from /checkout/steam>"}` (`product_id` optional: the order knows it) after the game received `MicroTxnAuthorizationResponse_t`. The server calls `FinalizeTxn`, then `QueryTxn` (or `GetUserAgreementInfo` for a subscription), and records `steam:<transid>`. Only the player who started the checkout can verify its order. A denied authorization answers `pending_or_canceled`. Calling it again is safe: a finalized order is only queried.

`/verify/samsung` takes the Samsung `purchaseId` as `purchase_token` (`order_id` optional). A one-time product is checked with the receipt API (`GET https://iap.samsungapps.com/iap/v6/receipt?purchaseID=…`: its package must be the build's, `samsung_package_name` or the app id, and its `itemId` the product) and recorded as `samsung:<orderId>`; a subscription is read with the Subscription API (`GET devapi.samsungapps.com/iap/seller/v6/applications/<package>/purchases/subscriptions/<purchaseId>`) and recorded per period as `samsung:<latestOrderId>`, its token the subscription's first purchase id. After the grant the server consumes consumables and acknowledges subscriptions and non-consumables (`PATCH …/iap/v6/applications/<package>/purchases/<purchaseId>`); `delivery` = `none` leaves consumables to the client. Receipt errors 9135 / 9153 (no such order, bad purchase id) answer `invalid`; others are retried.

### `POST /checkout/steam`

`{"app_id": "480", "product_id": "gems_100", "user_id": "...", "steam_id": "<SteamID64>", "language": "<ISteamApps::GetCurrentGameLanguage(), e.g. english>", "ticket": "<hex Web API auth ticket>"}`. `ticket` (optional) comes from `ISteamUser::GetAuthTicketForWebApi("purser")`: the server checks with `AuthenticateUserTicket` that it belongs to `steam_id` and answers 403 otherwise; a build with `require_ticket` refuses checkouts without one. The server asks `GetUserInfo` for the player's wallet currency and country, picks the price (the item's price in that currency, else the catalog `price_micros` + `currency`, which Steam converts), generates the order id and calls `InitTxn`; Steam shows the overlay. Answer: `{"status": "ok", "order_id": "<u64 as a string>", "trans_id": "...", "currency": "EUR", "amount": 179, "environment": "production" | "sandbox"}` (`amount` in hundredths). Errors: 400 `error` (bad request, e.g. not logged in to Steam), 403 `forbidden` (locked account, restricted country), 500 / 502 `error` (configuration / Steam unavailable).

Orders live in `steam_order` (`initiated` → `authorized` → `finalized`, or `denied` / `failed` / `refunded`). The worker re-queries orders the client never verified (10 min after the checkout, backoff to 24 h, then given up), finalizes ones the player authorized, and every 5 minutes per build polls `GetReport` (`GAMESALES`, cursor in `steam_report`) to revoke refunded and charged-back purchases. Steam settings per build: `admin_set_steam_build` (`{"app_id", "steam_app_id"?, "sandbox"?, "require_ticket"?}`; a missing `require_ticket` keeps its value) and per product `admin_upsert_steam_items` (`{"app_id", "product_id", "item_id"?, "description"?, "prices"?: {"USD": 199}, "period"?, "frequency"?}`), or `steam.json` for `seed.py`. See [docs/store-setup.md](../docs/store-setup.md#steam).

### `POST /entitlements`

`{"app_id": "...", "store": "...", "user_id": "..."}` → what the player owns across all apps with the same `game_key`, keyed by catalog product id (a product bought in any store of the app is the same entitlement): the access levels the products unlock (the Products tab, `product.access`), the active subscriptions with their renewal state, the non-consumables. Only what gives access now is listed; an access level shows the purchase that lasts longest.

```json
{"access": {"premium": {"product_id": "month_sub", "store": "google", "expires_at_ms": 1793876523123, "purchased_at_ms": 1791188212478,
                        "will_renew": true, "in_grace": false, "billing_issue": false, "trial": false}},
 "subscriptions": {"month_sub": {"product_id": "month_sub", "store": "google", "expires_at_ms": 1793876523123, "family_shared": false, "...": "the same fields"}},
 "paused": {"vip": {"product_id": "vip", "store": "google", "resumes_at_ms": 1800403200000}},
 "non_consumables": ["one_time_sub"], "server_time_ms": 1791188212478, "game_key": "...", "user_id": "..."}
```

`paused` lists Google Play subscriptions the player paused (no access until `resumes_at_ms`); `family_shared` marks an App Store purchase a family member shared.

`expires_at_ms` is when access ends (the store's grace period after a failed renewal included; 0 = never); `renews_to` names a pending downgrade.

### `POST /restore`

`{"app_id": "...", "store": "...", "user_id": "...", "store_user_id": "<Amazon userId>", "purchases": [{"product_id": "...", "purchase_token": "..." | "order_id": "..."}]}` (up to 20; an item may carry its own `store_user_id`). Runs verify for every purchase the store SDK returned on “Restore purchases” and returns `{results, entitlements}`. The whole call spends at most 5 s on store and delivery calls: items past it answer `503` / `error` ("restore again") and the next call goes on; the same purchase twice is looked up once.

### `POST /offers/apple/sign`

`{"app_id": "...", "product_id": "...", "offer_id": "...", "user_id": "...", "transaction_id": "<optional>"}` → a signature for an App Store **promotional offer** of a subscription: `{status, key_id, nonce, timestamp, signature, app_account_token, signed_offer_jws, expires_at_ms}`. The signature is bound to the player's `appAccountToken` and made with the build's In-App Purchase key (`apple_key_id`, `apple_private_key_p8`; `apple_issuer_id` for the V2 `signed_offer_jws`). `400` for an unknown/disabled/Android build or a product that is not a subscription, `500 [ERR_OFFER_KEY]` when the key is missing. See [docs/apple-offers.md](../docs/apple-offers.md).

### `POST /paywall`

`{"app_id": "...", "store": "...", "placement": "main_paywall", "user_id": "..."}` → what to show at a placement:
`{placement, paywall_id, paywall_name, variant_id, test_id, products: [{id, store_id, kind}], remote_config}`
(`id`: the catalog product id; `store_id`: this build's store id).
During an A/B test the player is assigned by a hash of the test id and `user_id` (no `user_id`: the
default variant). Unknown or disabled placement: `404 {"status": "not_found", "code": "ERR_PLACEMENT_NOT_FOUND"}`.
`/verify` accepts optional `placement`, `variant_id`, `test_id`, `paywall_id` to attribute the purchase.
See [docs/paywalls.md](../docs/paywalls.md).

### `POST /paywall/event`

`{"app_id": "...", "store": "...", "placement": "...", "variant_id": "...", "test_id": "...", "event": "view"}` → `200 {"status": "ok"}`.
A paywall view for A/B test results (counted per day and variant).

### `POST /attributes`

`{"app_id": "...", "store": "...", "user_id": "...", "attributes": {"email": "player@example.com", "level": 7, "old_key": null}}` →
`200 {"status": "ok", "attributes": {...}}`. Custom attributes of a player for the admin page's player profile: keys
`a-z0-9_` (up to 40 characters, at most 30 per player and build), values strings / numbers / booleans stored as text,
`null` or `""` removes a key.

### `POST /redeem`

`{"app_id": "...", "store": "...", "user_id": "...", "code": "SUMMER-2026"}` → the shape of `/verify`: `200 success` (granted) or `202
pending` (on its way to the game) with `transaction_id`, `product_id`, `catalog_product_id`, `is_sub`, `expires_date_ms`,
`delivery`; `404 invalid` with `code: ERR_CODE_INVALID` (no such code, or turned off), `409 invalid` with
`ERR_CODE_EXPIRED` / `ERR_CODE_USED_UP`. A promo code of the app (`promo_code`, admin page → the app → Promo codes,
`admin_upsert_promo_code` / `admin_delete_promo_code`) gives its catalog product to each player once, through the
ledger like a manual grant (store `manual`, no revenue; a subscription code lasts its `duration_days`); redeeming it
again answers that grant. Rate limit: 10 a minute per player, 600 per build (codes are guessed by trying: generate
long random codes, the admin page does, and use player tokens).

### `POST /wallet`, `/wallet/spend`

A player's virtual currency (docs/wallet.md): `{"app_id", "store", "user_id"}` → `{"status": "ok", "balances": {"gems": 120}}`;
`/wallet/spend` `{"app_id", "store", "user_id", "currency", "amount", "reference", "note"}` → `{"status": "ok", "balance",
"repeated"}`, `409` `ERR_INSUFFICIENT_FUNDS` / `ERR_REFERENCE_USED`, `403 ERR_SIGNED_ONLY` for builds without player
tokens. Products with `wallet` (`gems:100`) credit it when granted and take it back when refunded
(`wallet_balance`, `wallet_tx`; `admin_wallet_adjust(game_key, user_id, currency, delta, note)` for support).

### `POST /server/entitlements`, `/server/grant`, `/server/revoke`, `/server/wallet`, `/server/wallet/grant`, `/server/wallet/spend`

For the game's backend, with `Authorization: Bearer psk_…` (a server key of the app, table `server_key`: only the
SHA-256 of the key, its scopes `read` / `grant` / `revoke` / `wallet` and its app). See docs/game-integration.md, "Your backend:
server keys". `admin_add_server_key` (`{"game_key", "name", "scopes", "key_id", "key_hash"}`, Secrets capability) and
`admin_revoke_server_key(key_id)` manage them; the admin page makes the key in the browser, `seed.py --server-key`
in the terminal.

`/verify`, `/restore`, `/entitlements`, `/paywall` and `/attributes` also take an optional
`client: {device, os, app_version, sdk_version}` (the Unity package sends it). The server keeps, per player and build
(`player_profile`), the latest device info, the attributes and when it first and last heard from the player
(`last_seen` is rewritten at most once an hour). The player profile shows them with the billing country of the
newest purchase.

### `POST /notify/google`

Play Console → Monetization setup → Real-time developer notifications → Pub/Sub topic. Create a **Push** subscription to this URL with **authentication** on: service account = the `client_email` of the build's `google_service_account_json`, audience = `purser-rtdn:<app_id>` (no secret in the URL, nothing to leak into logs). Pub/Sub sends `Authorization: Bearer <OIDC token>`; the module accepts it when it is signed by Google (RS256 with a key of `https://www.googleapis.com/oauth2/v3/certs`, cached in `google_cert`, fetched again for an unknown key id at most once a minute and when a day old), issued by `accounts.google.com`, for that audience and service account (`email_verified`), and current (60 s skew). No token answers 401, a refused one 403 (both reported by the setup check and the `notification_rejected` alert); keys that cannot be fetched answer 503, so Pub/Sub retries. A test notification from the console should return `200 {"status":"ok","message":"test"}`. The module doesn't trust notification contents: it always re-queries Google by `purchaseToken`. The exception is voided purchases, which are protected by the token.

### `POST /notify/apple`

App Store Connect → App Information → App Store Server Notifications → **Version 2**, Production and Sandbox URL. The `signedPayload` must be signed by Apple (ES256, `x5c` chain up to Apple Root CA - G3); anything else is refused with 401. You can add `?secret=` and set `apple_notification_secret` as an extra check. Only `transactionId` is taken from `signedPayload`; the transaction is re-queried from Apple, an auto-renewable subscription with Get All Subscription Statuses (`GET /inApps/v1/subscriptions/{transactionId}`): its latest transaction (a renewal, an upgrade within the group) and renewal info (grace period, billing retry, auto-renew, a pending downgrade). `/verify/apple` does the same, so an old `transactionId` from the client still finds the current period. You can test the setup with `POST /inApps/v1/notifications/test`. A `CONSUMPTION_REQUEST` (a player asked for a refund) is answered with `PUT /inApps/v2/transactions/consumption/{transactionId}` when the build's `apple_refund_mode` is on and the player consented (`attribution.refund_data_consent = "true"`).

### `POST /notify/amazon?app=<app_id>`

Amazon Developer Console → the app → **App Services → Real-Time Notifications** → endpoint URL (one per app, so `?app=` names the build). Amazon delivers through Amazon SNS: the module verifies the SNS signature (certificate from `https://sns.<region>.amazonaws.com/…pem`, cached for a day, SHA1 and SHA256 signatures) and rejects anything else with 401, as well as messages more than 6 hours old and, when the build pins one (`sns_topic_arn`), messages of another topic. The endpoint confirmation message is stored, and the next setup check shows its token: paste it into the console within 48 hours. Notifications only name a receipt: the module looks it up again with RVS and applies refunds (`*_CANCELLED`), renewals and expirations. Receipts the client has not verified yet are ignored.

Without notifications, Amazon subscriptions are still re-checked by the worker shortly after their renewal date (`store_poll` table; backoff 1 h → 24 h, then dropped until the client verifies or restores again). Google Play and App Store subscriptions are re-checked the same way when their access ends, so a lost notification never leaves a renewal ungranted or an ended subscription active; a Google Play grace period (the store reports no end for it) keeps access a day at a time, re-checked daily. Refunds are read from the stores as well, in case a notification was lost: every 6 hours per Google Play and App Store build the worker reads the Voided Purchases API (refunds, chargebacks, revocations of the last 30 days; the service account needs *View financial data*) and the App Store notification history (`REFUND` notifications, App Store Server API key), and revokes what the ledger still has as paid; a refund of some units of a multi-quantity Google purchase (`voidedQuantity`, or a `voidedPurchaseNotification` with `refundType` 2) reads the purchase again and counts their share of the price as a partial refund, the purchase stays granted (`refund_sweep` table; the setup check shows the last reading and how many refunds the notifications had missed; `admin_sweep_refunds(app_id)`, Support, reads them now). An Amazon subscription keeps one receipt across renewals: a renewal updates `expires_at_ms` of its ledger row and the game gets `grant` again with the new expiry (no separate renewal revenue).

### `POST /notify/samsung?app=<app_id>`

Seller Portal → the app → **In App Purchase** → the ISN URL of each item. The body is a JWT signed with the app's IAP key (RS256, `iss` = `iap.samsungapps.com`, `aud` = the package): it must verify with `samsung_iap_public_key` and name the build's package, else 401. Without `?app=` the build is the one whose app id is the notification's package name. `ITEM_PURCHASED` / `ITEM_REFUNDED` look the receipt up again (a refund revokes), `ARS_*` events the subscription's status (`ARS_UPDOWNGRADED` both subscriptions); `ARS_REFUNDED` revokes the refunded period's row when the ledger has it. `TEST` only counts for the setup check.

### `POST /checkout/xsolla`

`{"app_id": "<Xsolla build>", "product_id": "<item SKU>", "user_id": "...", "sandbox": false, "return_url": "https://… or mygame://…", "country": "DE", "currency": "EUR", "language": "de", "attribution": {…}}` (all but the first three optional) → `200 {"status": "ok", "token", "order_id", "url", "sandbox", "product_id"}`. Creates an Xsolla Pay Station payment token for one item (`POST https://store.xsolla.com/api/v3/project/<project_id>/admin/payment/token`, Basic `project_id:api_key`, one call) with the billing `user_id` as the Xsolla user id; open `url` (`https://secure.xsolla.com/paystation4/?token=…`, sandbox: `sandbox-secure.xsolla.com`). Without `country` the server forwards the first `X-Forwarded-For` address as `X-User-Ip`. A `return_url` that is an app link (`<scheme>://…` with a scheme of the game's own; `javascript`, `data`, `file`, `intent` and the like are refused) gets `settings.redirect_policy` `{"redirect_conditions": "any", "delay": 0}`, so Pay Station returns to the game right away. `400 error` for an unknown build / product, a subscription product or a bad value; `400 invalid` when Xsolla refuses the item (unknown or disabled SKU); `403 forbidden` for `sandbox` on a build without sandbox purchases; `500` for missing or rejected keys (an owner alert); `502` when Xsolla is unavailable.

### `POST /checkout/xsolla/status`

`{"app_id": "...", "user_id": "...", "order_id": "<from /checkout/xsolla>"}` → the order's state from the ledger, in the shape of `/verify`: `200 success` (granted), `202 pending` (paid, delivery to the game pending), `200 pending_or_canceled` (no payment webhook yet), `200 revoked` / `expired`, `403 forbidden` (another user's order); with `transaction_id`, `product_id`, `is_sub`, `expires_date_ms`, `environment`, `delivery`. No Xsolla call: poll it every few seconds while the player pays.

### `POST /claim/xsolla`

`{"app_id": "<Xsolla build>", "user_id": "...", "xsolla_token": "<Xsolla Login JWT>"}` → `200 {"status": "ok", "claimed": [{"product_id", "purchase_status"}], "skipped": [{"product_id", "reason"}]}`. Moves what a player bought through an old client-side Xsolla integration (device-id login, Xsolla inventory): the server reads `GET https://store.xsolla.com/api/v2/project/<project_id>/user/inventory/items` with the token as `Bearer` (up to 10 pages of 50) and records each SKU that is a **non-consumable** of the build as owned by `user_id`: ledger id `xsolla:inventory:<sub>:<sku>`, `purchase_token = inventory:<sub>` (`sub` of the token), price 0; not a sale (no revenue, no integration events), delivered to the game as a grant. Consumables and unknown SKUs are skipped. Idempotent; the same `sub` from another user moves the item as a restore does (transfer limits apply). `400 invalid [ERR_XSOLLA_TOKEN]` for a token that is not a JWT, of another login project (`xsolla_login_project_id`, when set) or refused by Xsolla (401/403); `502` when Xsolla is unavailable. Rate limit: 3 per player per minute.

### `POST /notify/xsolla?app=<app_id>`

Publisher Account → the project → **Project settings → Webhooks**: this URL, and the project's secret key stored as `xsolla_webhook_secret`. Every webhook must carry `Authorization: Signature <sha1(raw body + secret key)>`; a wrong or missing signature answers `400 {"error":{"code":"INVALID_SIGNATURE"}}` (shown by the setup check), a webhook of another project (`settings.project_id` ≠ `xsolla_project_id`) `400 INVALID_PARAMETER`. Success is `204` without a body.

- `user_validation`: `204` for any well-formed billing user id (users are not registered on this server), else `400 INVALID_USER`.
- `order_paid` (combined model, payment data under `billing`) and `payment` (separate model): recorded for the user id of the payment token and granted; the ledger id is `xsolla:<transaction id>`, so both webhooks of one payment and Xsolla's retries grant once. The product is the first bought item SKU that is in the catalog (bundle contents and bonus items are skipped), or the subscription plan id. Price and currency: `payment_details.payment` (what the player paid), else the purchase total; the country from `user.country`; `transaction.dry_run = 1` (or a sandbox order) is a sandbox purchase, ignored unless the build allows sandbox purchases. An `order_paid` without payment data (separate model) is acknowledged and left to the `payment` webhook. An unknown SKU answers `500`, so Xsolla retries after the product is added.
- `refund`, `order_canceled`: the purchase is revoked (`revoke` with reason `refund`, counted as a refund in revenue). `partial_refund` is acknowledged and changes nothing (the order stays paid).
- Subscriptions (best effort; sold outside `/checkout/xsolla`): a `payment` with `purchase.subscription` grants the plan id product until `date_next_charge` (renewals are new transactions in the same chain, `purchase_token = subscription:<id>`); `cancel_subscription` shortens the subscription to `date_end`, or expires it (revoke) when `date_end` has passed. `create_subscription`, `update_subscription`, `non_renewal_subscription` and other types are acknowledged with `204`.

### `POST /checkout/stripe`

`{"app_id": "<Stripe build>", "product_id": "<Stripe Price id>", "user_id": "...", "success_url": "https://…", "cancel_url": "https://…"}` → `{"status": "ok", "session_id": "cs_…", "url": "https://checkout.stripe.com/…"}`. Creates a Checkout Session (one call to Stripe): `mode=payment` for consumables and non-consumables, `mode=subscription` for subscriptions, the user in `client_reference_id`, `app_id` / `product_id` / `user_id` in the metadata of the session and of its PaymentIntent or Subscription. The return URLs must be https (`http://localhost` too on builds with sandbox purchases); `success_url` may contain `{CHECKOUT_SESSION_ID}`. Open `url` in the browser.

### `POST /verify/stripe`

`{"app_id": "...", "user_id": "...", "session_id": "cs_…"}`. Optional: lets the client get its answer right after the redirect instead of waiting for the webhook. Fetches the session (with its Subscription) and records it like the webhook would; the answer has the shape of `/verify/<store>`: `success` / `pending` once paid, `pending_or_canceled` while the session is open or after it expired, `403 forbidden` for a session of another user. Either path grants once.

### `POST /manage/stripe`

`{"app_id": "...", "user_id": "...", "return_url": "https://…"}` → `{"status": "ok", "url": "https://billing.stripe.com/p/session/…"}`. A customer portal session (cancel, change the payment method, invoices) for the Stripe customer of the player's newest active subscription of the build: the Subscription is fetched for its customer, then the session is created. Only builds with player tokens (`403 ERR_PLAYER_TOKENS_REQUIRED` otherwise: use Stripe's portal login link); `404 ERR_NO_SUBSCRIPTION` without an active subscription; `400` with Stripe's message when the portal is not set up in the Dashboard. Rate limit: 10 a minute per player.

### `POST /notify/stripe?app=<app_id>`

Stripe webhooks of one build (an endpoint per build, its signing secret in `stripe_webhook_secret`). `Stripe-Signature` is checked (HMAC-SHA256 of `{t}.{body}`, any `v1`, 5 minutes tolerance); a failure answers 400 and shows in the setup check. Events:

| Event | Effect |
|---|---|
| `checkout.session.completed`, `checkout.session.async_payment_succeeded` | grants a paid one-time purchase (transaction id = PaymentIntent id) or the first subscription period (transaction id = Subscription id; one call fetches the Subscription for the period end) |
| `invoice.paid`, `invoice.payment_succeeded` | `subscription_create`: the first period (same row); `subscription_cycle`, `subscription_update`: a renewal or a plan change (transaction id = Invoice id, original = Subscription id); the product is the Price the invoice charges, and a period of another product ends the previous one (`revoke` with `replaced`) |
| `customer.subscription.updated` (to `canceled` / `unpaid` / `incomplete_expired`), `customer.subscription.deleted` | the newest period expires (`revoke` with `expire`); an active one only updates `auto_renew_off` (`cancel_at_period_end`) |
| `charge.refunded`, `charge.dispute.created` | a full refund or a dispute revokes the purchase or period and counts a refund; a partial refund keeps it and counts the refunded amount (`refunded_micros`); a subscription payment is found by its invoice (`charge.invoice`, or one `GET /v1/invoice_payments` call on newer API versions) |
| `charge.dispute.closed` (`won`) | the disputed purchase is granted again (`grant` with `reinstated`) and its money counts again |

Prices come from the event (minor units, zero- and three-decimal currencies handled); test-mode events (`livemode: false`) are sandbox purchases; the country is the customer's billing address. Retried and duplicate events are idempotent (the ledger id is the store transaction), and an event never makes a refunded or ended purchase active again. Events without our metadata (Payment Links, other integrations) are acknowledged and ignored.

### `GET /healthz`

For uptime monitors. `200` with `status`: `healthy`; `starting` right after a publish (the worker has not run yet); `backlog` when a purchase has been due for 15 minutes (the queue is not keeping up: a slow store or game, or more due than the drainers take). `503 worker_stopped` when the minute worker has not run for 5 minutes; `moving` (with `moving`: `paused` or `forwarding`) while the server moves to another one ([docs/moving-servers.md](../docs/moving-servers.md)). The numbers: `pending_purchases` (rows the worker still has to finish, including those waiting for a later retry), `due_purchases` and `oldest_due_secs` (due now, and how long the oldest has waited), `queue_drainers` (running or scheduled), `stuck_purchases` (retried 3 times or more, or blocked), `blocked_purchases` (waiting for a fix of the setup: a missing secret, a host that is not allowed, a deleted build), `queued_integration_events`, `worker_age_secs`, `version`.

### `GET /metrics`

Prometheus text format (gauges) for a scraper with the `metrics_token` secret (`default` scope; the admin page's Server page creates it): `Authorization: Bearer <token>`, 401 with a wrong one, 404 while the secret is not set. `purser_build_info{version}`, `purser_worker_age_seconds`, the queue as in `/healthz` (`purser_pending_purchases`, `purser_due_purchases`, `purser_oldest_due_seconds`, `purser_stuck_purchases`, `purser_blocked_purchases`, `purser_queue_drainers`), `purser_integration_outbox`, `purser_integration_dead`, `purser_alerts_active`, ledger rows by build and status (`purser_purchases{app_id,status}`), `purser_store_notification_age_seconds{app_id}`, and today's production numbers per build (UTC): `purser_revenue_today_gross_usd`, `purser_revenue_today_refunded_usd`, `purser_paid_purchases_today`, `purser_refunds_today`; the archive's `purser_archived_purchases_total` and `purser_archive_last_ok_timestamp_seconds` (once it stored a file). Every number is read from a counter table or today's revenue rows: a scrape costs the same however long the ledger is.

## Delivery to the game

The event format, the reducer / webhook contract, idempotency rules, transfers and games without a backend are in [docs/game-integration.md](../docs/game-integration.md).

## Integrations (GA4, AppsFlyer, Adjust, Tenjin, AppMetrica, Amplitude, Mixpanel, Meta, Singular, Branch, Kochava, Braze, OneSignal, webhook, Cloud Storage, S3)

Every significant purchase event — `purchase`, `subscription_start`, `renewal`, `refund` (partial refunds too, with the refunded amount), `expire`, and the subscription changes `cancel`, `uncancel`, `billing_issue`, `billing_recovered`, `product_change`, `pause`, `resume` — is queued in `integration_outbox` in the same transaction as the status change. The `send_integration_event` procedure sends the event to every integration enabled for the app. On network errors, 429 and 5xx it retries (up to 6 attempts, backoff 1m → 5m → 15m → 1h → 3h, about 4.4 h). A 4xx response is final: it is logged and raises the `integration_failed` alert. Events an integration did not take are kept 30 days in `integration_dead`; the Integrations tab sends them again (**Resend**, `admin_replay_integration_events`). Platforms that deduplicate get the event's id (the same on retries).

Every kind also takes `events` (the event kinds to send; empty: all) and `skip_client_purchases` (leave out first purchases of Google Play, the App Store and Amazon that the game's own SDK of that platform reports).

`integration_health` keeps, per build and integration, when an event was last sent, the last failure (retried or dropped) and the last event skipped because the client did not send the device id the integration needs (`appsflyer_id`, `adjust_id`, ...). The Integrations tab shows it under each build ("Sent 5 min ago", "Failed, retrying", "Event dropped", "Skipped: no device id") and the setup check reports it: a failure or a skip after the last sent event is a warning (a dropped event is a failure).

Integrations are configured per build on the app's **Integrations** tab in the admin panel, or with `admin_upsert_integration` (`{"app_id": "...", "kind": "...", "enabled": true, "settings": {...}}`; `admin_delete_integration(app_id, kind)` removes one) plus the integration's secret (`admin_set_credential`, resolved app → account → default like every secret):

| `kind` | Settings | Secret | The client sends in `attribution` |
|---|---|---|---|
| `ga4` (Measurement Protocol) | `firebase_app_id`, `send_sandbox`, `send_user_id` (the billing user id as GA4's `user_id`: only when the game gives Firebase the same id with `SetUserId`), `event_names`, `revenue` | `ga4_api_secret` | optionally `app_instance_id` (a field of `/verify`) and `ga_session_id` (the event's `session_id`) |
| `appsflyer` (S2S Events API v3) | `app_id` (package or `id123456789`), `send_sandbox`, `event_names`, `revenue` | `appsflyer_s2s_key` | `appsflyer_id`; recommended `advertising_id` / `idfa`, `idfv`, `att` |
| `tenjin` (S2S Purchase API) | `send_sandbox`, `send_expire`, `revenue` | `tenjin_sdk_key` | `tenjin_id` (analytics_installation_id), `os_version`; recommended `advertising_id` / `idfa`, `idfv`, `app_version` |
| `adjust` (S2S events) | `app_token`, `event_tokens` (kind or trial key → token), `send_sandbox`, `revenue` | `adjust_s2s_token` | `adjust_id` (Adjust.getAdid) or `advertising_id` / `idfa` / `idfv` |
| `appmetrica` (Post API) | `application_id`, `use_profile_id`, `send_sandbox`, `revenue` | `appmetrica_post_api_key` | `appmetrica_device_id` (or the profile id = billing `user_id`); recommended `advertising_id` / `idfa`, `idfv`, `os_version`, `app_version` |
| `amplitude` (HTTP V2 API) | `region` (`us` default, `eu`), `send_sandbox`, `event_names`, `revenue` | `amplitude_api_key` | nothing required (events go to the billing `user_id`); optionally `amplitude_device_id` and `amplitude_session_id` (the event's `session_id`) |
| `mixpanel` (Import API) | `project_id`, `region` (`us` default, `eu`, `in`), `send_sandbox`, `event_names`, `revenue` | `mixpanel_service_account` (`username:secret`) | nothing (`distinct_id` = billing `user_id`); optionally `mixpanel_distinct_id`, the SDK's id of the player, which becomes the `distinct_id` (the billing id goes as `purser_user_id`) |
| `meta` (Conversions API, app events) | `dataset_id`, `graph_version` (default `v23.0`), `test_event_code`, `send_sandbox`, `revenue` | `meta_access_token` | `meta_anon_id` or `advertising_id` / `idfa` (with `att` = true); recommended `os_version`, `app_version` |
| `singular` (S2S EVENT endpoint) | `app_id` (empty: the build's), `event_names`, `send_sandbox`, `revenue` | `singular_sdk_key` | `os_version` and `singular_device_id`, or `idfv` (iOS) / `app_set_id` or `advertising_id` (Android); recommended `idfa`, `att`, `app_version` |
| `branch` (v2 Event API) | `send_sandbox`, `revenue` | `branch_key` | `advertising_id` or `oaid` (Android) / `idfv` or `idfa` (iOS); recommended `os_version`, `app_version`, `att` |
| `kochava` (server-to-server events) | `event_names`, `send_sandbox`, `revenue` | `kochava_app_guid` | `kochava_device_id` or `advertising_id` / `idfa`, `idfv`; recommended `os_version`, `app_version`, `att` |
| `braze` (`/users/track`) | `endpoint` (REST endpoint, e.g. `https://rest.iad-01.braze.com`), `app_id`, `send_sandbox`, `event_names`, `revenue` | `braze_rest_api_key` | nothing (`external_id` = billing `user_id`) |
| `onesignal` (Custom Events API) | `app_id` (UUID), `send_sandbox`, `event_names`, `revenue` | `onesignal_api_key` | nothing (`external_id` = billing `user_id`) |
| `webhook` (signed JSON) | `url` (https), `send_sandbox`, `events` (empty: all) | `integration_webhook_secret` | — |
| `gcs` (Cloud Storage export) | `bucket`, `folder`, `send_sandbox`, `events` (empty: all) | `gcs_service_account_json` | — |
| `s3` (S3-compatible export) | `endpoint` (`https://host[:port]`), `region` (default `us-east-1`, `auto` for R2), `bucket`, `prefix`, `send_sandbox` | `s3_access_key` (`ACCESS_KEY_ID:SECRET_ACCESS_KEY`) | — |

Sandbox / license-tester purchases are not sent unless `send_sandbox` is on.

Child-directed apps: `admin_set_app_policy(game_key, true)` (`no_ad_ids`) stores no advertising ids (`advertising_id`, `idfa`, `oaid`, ...) the clients of the app's builds send, so no event carries them.

The client passes device identifiers (`appsflyer_id`, `tenjin_id`, `adjust_id`, `appmetrica_device_id`, `amplitude_device_id`, `meta_anon_id`, `singular_device_id`, `kochava_device_id`, `app_set_id`, `advertising_id`, `oaid`, `idfa`, `idfv`, `att`, `os_version`, `app_version`, and the Apple Ads ids `asa_org_id`, `asa_campaign_id`, `asa_ad_group_id`, `asa_keyword_id`, `asa_ad_id`, `asa_country`) in the `attribution` field of `/verify` and `/restore`. The server remembers the player's latest values (`user_attribution` table) and uses them for events without a client — renewals and refunds. Session ids (`ga_session_id`, Firebase's `GetSessionIdAsync`; `amplitude_session_id`, the Amplitude SDK's) are different: only those of the latest request are kept, with the time they came (`session_at_ms`), and an event takes them only while the session can still be open (30 minutes for GA4, 5 for Amplitude), so a purchase lands in the session the player made it in and a later refund or renewal in none. An attribution integration skips (and logs) events of players without its id: AppsFlyer, Adjust, Tenjin, AppMetrica, Meta, Singular, Branch and Kochava don't accept them.

**Event names.** GA4, AppsFlyer, Singular, Kochava, Amplitude, Mixpanel, Braze and OneSignal take the game's own event names in `event_names` (`{"renewal": "subscription_renewed", "trial_start": "trial_started"}`), so dashboards, funnels and journeys built on another tool's names keep working. The admin page shows every event with a switch (sent or not) and its name; switching on an event that is off by default fills in a ready name (in GA4 `subscription_cancel`, `billing_issue`, `subscription_change`, ...), and **Copy settings from** takes the names and options of the same integration on another build (not its app ids or key). Rules:

- A key is an event kind or a **narrow key**, some of a kind's events named apart: `trial_start` (a `subscription_start` of a free trial), `trial_converted` (the first payment after a free trial, a `renewal`), `trial_cancel`, `trial_uncancel` and `trial_expire` (`cancel`, `uncancel` and `expire` during a free trial), and `subscription_refund` (a `refund` of a subscription; `refund` then names the refunds of other products). A narrow key without a name of its own takes its kind's name.
- An empty name (`""`) turns that event off; a name turns on an event the integration does not send by default (an expiration in AppsFlyer, a subscription change in GA4 or Amplitude).
- Each integration takes the keys it sends: GA4, Amplitude, Mixpanel and OneSignal every kind and narrow key; AppsFlyer, Singular and Kochava the kinds they send and their narrow keys; Braze only its custom events (payments are Braze purchases). GA4 names are a letter, then letters, digits and `_`, at most 40, without the `firebase_`, `google_`, `ga_` prefixes.
- **GA4** sends every payment (purchase, subscription start, renewal, the first payment after a trial) as `purchase` and refunds as `refund` by default: GA4 counts revenue only of its e-commerce events, so a payment named otherwise carries a value that is not revenue. A free trial is `trial_started`, an expiration `subscription_expire`; the subscription changes go out when named, without a value.
- Adjust's `event_tokens` take the narrow keys too (one without a token of its own uses its kind's). Meta and Branch keep their standard events (`Purchase`, `Subscribe`, `StartTrial`): ads are optimized on them. AppMetrica has its own list of types (below).
- Every event carries `trial` (the period is a free trial) and `trial_conversion` (the first paid period after one): the webhook and storage exports get them in the JSON, Braze and OneSignal in the event properties.

- **AppsFlyer** event names: `af_purchase`, `af_subscribe`, `subscription_renew`, `refund` (negative revenue); `expire` isn't sent by default. `event_names` renames or disables them (an empty string disables), at most 45 characters.
- **Tenjin**: purchases, subscription starts and renewals go to the Purchase API, refunds with a negative price; with `send_expire` expirations go to the Event API as `subscription_expire`.
- **Adjust**: each event kind is sent only when it has an event token (create the events in the Adjust dashboard). Purchases, subscription starts and renewals carry `revenue` and `currency`; refunds go without revenue (Adjust takes no negative amounts) and with `refund_amount` in the callback parameters. Sandbox purchases, when enabled, go to the Adjust sandbox environment.
- **AppMetrica**: In-App Revenue import with AppMetrica's types: `one_time_purchase`, `subscription_started` (`trial_started` for a free trial), `subscription_renewed` (`subscription_converted` for the first payment after a free trial), `refund`, `expired`, `cancellation`, `uncancellation`, `billing_issues` (the last four without money); the test event is a custom `purser_test` event. AppMetrica takes no names of its own. AppMetrica only accepts device ids its SDK already sent, and events at most 14 days old.
- **Amplitude**: one event `purser_<kind>` (`purser_purchase`, `purser_subscription_start`, `purser_renewal`, `purser_refund`, `purser_expire`, `purser_test`; the subscription changes only when named in `event_names`) per call to `https://api2.amplitude.com/2/httpapi` (`api.eu.amplitude.com` for `eu`), with the API key in the body, `user_id` = billing user id, `insert_id` = `{transaction_id}:{kind}` for deduplication and `event_properties` `product_id`, `product_kind`, `store`, `environment`, `transaction_id`. Money events carry `productId`, `price` (of one unit), `quantity`, `revenue`, `revenueType` (the kind) and `currency`; refunds have a negative price and revenue. Every platform.
- **Mixpanel**: the same `purser_<kind>` events (or the names of `event_names`) through `POST https://api.mixpanel.com/import?strict=1&project_id=…` (`api-eu` / `api-in` for other regions) with the service account as Basic auth. Properties: `time` (ms), `distinct_id` = billing user id, `$insert_id` (hash of transaction and kind), `product_id`, `product_kind`, `store`, `environment`, `transaction_id`, `platform`, `revenue` (negative for refunds), `currency`, `mp_country_code` when the store reported a country, and `ip` = `0` so Mixpanel does not geolocate the server. Every platform.
- **Meta Conversions API**: app events to `POST https://graph.facebook.com/<graph_version>/<dataset_id>/events` with the token in `Authorization: Bearer` (never in the URL). Purchases and renewals are `Purchase`, paid subscription starts `Subscribe`, free trials `StartTrial`; refunds, expirations and the subscription changes are not sent (Meta has no event for them), nor events older than 7 days. `user_data` carries `madid` (GAID on Android, the IDFA on iOS only with `att` = true), `anon_id` (`meta_anon_id`) and `external_id` (SHA-256 of the billing user id); `app_data` the tracking flags and the 16-field `extinfo` (package, `app_version`, `os_version`; device details the server does not know stay empty). `test_event_code` sends every event to Events Manager → Test events, and makes Send test event post a `Purchase` with value 0; clear it for production. Mobile builds only.
- **Singular**: one form-encoded event per call to `POST https://s2s.singular.net/api/v2/evt` with `sdid` when the client sent `singular_device_id` (the Singular SDK's SDID), otherwise to `/api/v1/evt` with the device ids (`idfv` and `idfa` on iOS, always with `att_authorization_status`; `asid` = `app_set_id`, `aifa` = `advertising_id`, `oaid` on Android; `amid` on Amazon). The SDK key is `a`, `i` the app id, `ve` the OS version (required), `custom_user_id` the billing user id, `utime` the event time. The server does not know the device's IP, so it sends `use_ip=true` with the billing `country`: events without one are skipped. Names: `__iap__` (purchases), `sng_subscribe` / `sng_start_trial` (paid / free subscription starts), `subscription_renewed`, `subscription_refunded` (`refund` for other products), `subscription_cancelled` (cancellations); expirations are off. `event_names` renames or disables them (at most 32 characters). Money events carry `is_revenue_event`, `amt` (negative for refunds), `cur`, `purchase_product_id` and `purchase_transaction_id`; `e` the product, store and transaction. Singular answers HTTP 200 with `{"status": "error"}` for a refused event: the server treats it as a failure (final for `missing` / `invalid` reasons). Mobile builds only.
- **Branch**: `POST https://api2.branch.io/v2/event/standard` with the Branch key in the body: purchases, renewals and paid subscription starts are `PURCHASE` with `event_data.revenue`, `currency`, `transaction_id` and one `content_items` entry (the kind in `customer_event_alias`), free trials `START_TRIAL`; refunds and expirations go to `/v2/event/custom` as `purser_refund` (the amount in `custom_data.refund_amount`: Branch takes no negative revenue) and `purser_expire`. `user_data`: `os`, `os_version`, `environment` = `FULL_APP`, `aaid` / `advertising_ids.oaid` or `idfa` / `idfv`, `limit_ad_tracking` (iOS, from `att`), `app_version` and `developer_identity` = the billing user id. Mobile builds only.
- **Kochava**: `POST https://control.kochava.com/track/json` with `action` = `event`, `kochava_app_id` = the App GUID, `kochava_device_id` and `data.device_ids` (`idfa`, `idfv` / `adid`); `data.event_name` (`Purchase`, `Subscribe` / `Start Trial`, `Renewal`, `Refund`; expirations are off; `event_names` renames them), `data.currency`, `data.usertime` and `data.event_data` with the revenue in `sum` (refunds: `refund_amount`). The server knows neither the device's IP nor its user agent: `device_ua` is empty with `User-Agent: Unknown`, `device_ver` is `unknown-<OS>-<os_version>`. Mobile builds only.
- **Braze**: `POST <endpoint>/users/track` with the REST API key as `Authorization: Bearer`. Purchases, subscription payments and refunds (a negative `price`) are `purchases` of `external_id` = the billing user id (`product_id`, `currency`, `price` of one unit, `quantity` up to 100, `time`, `properties` with the store, transaction and kind); free trials, expirations, the subscription changes and the test are custom `events` `purser_<kind>` (or the names of `event_names`). A 201 answer that lists the object in `errors` is a failure. Every platform.
- **OneSignal**: `POST https://api.onesignal.com/apps/<app_id>/custom_events` with `Authorization: Key <App API key>`: one event `purser_<kind>` (or the name of `event_names`) for `external_id` = the billing user id with `timestamp`, an `idempotency_key` (the same on retries) and `properties` (product, store, transaction, and on money events the signed `revenue`, `currency`, `quantity`). Every event kind, subscription changes included. A 202 answer that lists the event in `errors` is a failure. Custom Events need a paid OneSignal plan. Every platform.
- **Webhook**: `POST url` with the event as JSON (`kind`, `app_id`, `product_id`, `price_micros`, `currency`, `user_id`, `transaction_id`, `environment`, `attribution`, `trial`, `trial_conversion`, …) and the headers `X-Billing-Event: <kind>`, `X-Billing-Event-Id` (the same on every retry of the event) and `X-Billing-Signature: t=<unix seconds>,v1=<hex(HMAC-SHA256(secret, "<t>." + body))>` (signed when sent; check it as in docs/game-integration.md). Answer 2xx; other answers are retried as above.

- **Cloud Storage**: every event becomes one object `{folder}/dt=YYYY-MM-DD/{time}-{kind}-{transaction}.json` holding one JSON line (the webhook body), uploaded with the service account's OAuth token. Point a BigQuery external table at `gs://bucket/folder/*` (NEWLINE_DELIMITED_JSON, hive partitioning on `dt`) or load the files into any warehouse. The service account needs Storage Object Creator on the bucket.
- **S3-compatible storage**: the same objects as the Cloud Storage export at `{prefix}/dt=YYYY-MM-DD/{time}-{kind}-{transaction}.json`, uploaded with a path-style `PUT https://<endpoint>/<bucket>/<key>` (AWS S3, Cloudflare R2, MinIO, ...) signed with AWS Signature V4 (`purser_core::sigv4`, the `x-amz-content-sha256` of the body; `region` `auto` for R2). The key needs permission to put objects into the bucket (`s3:PutObject`).
- **Apple Ads** has no server API for purchase events. With `collectAppleAdsAttribution` the Unity SDK resolves the install's campaign on the device (AdServices token → Apple's attribution API, once per install) and sends the `asa_*` ids, which reach the webhook and Cloud Storage exports.

Revenue is the store price (Apple, Google subscriptions) or the localized price sent by the client (Google one-time products), i.e. before the store's commission. What GA4, AppsFlyer, Adjust, Tenjin, AppMetrica, Amplitude, Mixpanel, Meta, Singular, Branch, Kochava, Braze and OneSignal report is set per integration with `revenue` in its settings ("How the revenue is sent" in the admin panel):

| `revenue` | Sent amount |
|---|---|
| `gross` (default) | the price the player paid |
| `proceeds` | the price minus the estimated store commission: the app's rate from Revenue → Store fee (`store_commission_percent`, `store_commission_by_app`), lowered to `store_commission_after_year_percent` for subscription periods after the first paid year |
| `net` | also without the VAT / GST the price includes: the tax Google Play reported for the order (`tax_micros` in the event), else estimated from the buyer's billing country with the standard rate (`purser_core::tax`; US and Canadian store prices exclude tax, unknown countries deduct nothing) |

Both are estimates: the stores do not report the fee, and only Google Play reports the tax of an order. The commission rate is fixed when the event is queued (`commission_percent` in the event). The webhook and the Cloud Storage and S3 exports always carry every amount: `price_micros` (gross), `proceeds_micros`, `net_micros`, with `country` and `commission_percent`.

Test the setup without a purchase (like “Send test event” in Adapty): Integrations → **Send test**, or

```bash
spacetime call <your-billing-db> admin_test_integration '"{\"app_id\":\"com.example.mygame\",\"kind\":\"appsflyer\",\"attribution\":{\"appsflyer_id\":\"<id from the device>\"}}"'
spacetime logs <your-billing-db>
```

Adding a new integration:
1. A constant in `purser_core::integrations::integration_kind`.
2. A settings struct and a `build(event, settings, key) -> Built` function (pure, with tests) in `core/src/integrations.rs`.
3. Branches in `build_call`, `validate_settings` and `secret_for` in `spacetimedb/src/integrations.rs`, and an entry in `KINDS` of `admin-ui/src/components/integration-kinds.tsx` (its secret and `secretScope`) with its form fields in `components/integrations.tsx`.

## Client integration

**Unity:** the package [`unity/com.yevhenii.purser`](../unity/com.yevhenii.purser/README.md) on Unity IAP 5. Other clients (GameMaker, …): see [docs/game-integration.md](../docs/game-integration.md#client-integration).

## Build, tests, publishing

```bash
cargo test -p purser-core
cargo test -p purser
cargo build -p purser --target wasm32-unknown-unknown --release
spacetime publish --bin-path target/wasm32-unknown-unknown/release/purser.wasm <your-billing-db>
```

`cargo test -p purser` runs the module's own tests on `spacetimedb::test_utils` (SpacetimeDB 2.12+). They use an in-memory database, and an HTTP mock stands in for Google Play, the game database and the FX API, so no server or keys are needed. The tests cover grant and consume, idempotent repeated `/verify`, worker retries with backoff, protecting consumables from another account, `/restore` onto a new `user_id`, refunds via RTDN, admin permission checks, the setup check, the product import and the revenue aggregates. Test code: [`spacetimedb/src/tests.rs`](spacetimedb/src/tests.rs).

Since SpacetimeDB 2.16.3 the test datastore no longer builds the SpacetimeDB host (`spacetimedb-core`, OpenSSL, wasmtime): the tests need no Perl or C toolchain.

Dependency versions in `Cargo.lock` come from SpacetimeDB 2.12.0's own lockfile; the upgrades since only updated the `spacetimedb*` crates (`cargo update -p spacetimedb --precise <version>`). Don't run a full `cargo update`: it may pull crates newer than the ones SpacetimeDB is built and tested with.

Locally: `spacetime start`, then `spacetime publish --server local … billing-local`. Note that a local server can't deliver to private addresses.

### Protection against double grants

The fact of a grant is stored in the `purchase` ledger (`verified` → `granted` → `completed`). The server consumes in Google only after granting, so every consumed purchase granted by this server has a ledger row. If Google reports a consumable as already consumed but there's no row, someone else granted it: a previous billing server migrated without its ledger, Adapty, or the client itself. Such a purchase is granted neither via `/verify` (response `403 forbidden`, `[ERR_CONSUMED_ELSEWHERE]`) nor via RTDN. This way a resent old `purchase_token` won't grant the reward a second time. Disabled by the app's `client_consumes` flag.

Apple and Amazon have no consumed flag, so there double grants are prevented only by migrating the ledger and by the game's idempotency on `transaction_id`.

### Moving to another server

See [docs/migrating-from-adapty.md](../docs/migrating-from-adapty.md#moving-the-ledger-to-another-server).

### Self-hosted server

See [docs/self-hosting.md](../docs/self-hosting.md).

### Useful queries

```bash
spacetime sql <your-billing-db> "SELECT id, status, attempts, last_error FROM purchase WHERE next_attempt_at_micros > 0"
spacetime sql <your-billing-db> "SELECT * FROM purchase_log WHERE purchase_id = 'google:GPA.1234-5678-9012-34567'"
spacetime logs <your-billing-db> -f
```
