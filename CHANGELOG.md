# Changelog

## Unreleased

### Added

- **Reinstate** on the player page (`admin_reinstate_purchase`): undoes an admin's revoke, which the store never follows (an App Store non-consumable stays bought, so the player could not buy it again). The game receives `grant` with reason `reinstated`; revenue and integrations stay as they are, as the revoke left them; a subscription period that ended meanwhile is only marked expired. A store refund is undone by the store only. New table `admin_reinstate` (migrates in place). The revoke dialog says the store keeps the purchase and points to a store refund for taking the money back.
- Unity: sample **Xsolla native Pay Station**: Pay Station with Xsolla's own Android and iOS SDKs and its WebGL widget, for the payment token the server created, reporting whether the player paid or closed it. `XsollaOptions.OpenUrl` becomes `XsollaOptions.PayStation` (breaking for code that set it), and `PurserBrowser` (Custom Tabs, `androidx.browser`) is removed: by default Pay Station opens in the system browser. No server change.

### Changed

- SpacetimeDB 2.17.0 (was 2.16.3; publish to a 2.17.0+ server, the Docker image and CI use it; publishes in place). The server's Wasmtime 48 closes the host's open security advisories, and `spacetimedb_idc` delivery keeps up to 16 calls in flight to the game's database instead of one. The module's code does not change.

### Fixed

- The Add an app wizard's Store keys step called a key "set" when only default had it: for a build of another developer account that is another account's key, marked **from default: another account's key** now. A key typed for a build on the default account replaced the one every other app reads from default without a word: the field names those apps, and saving asks first.

## 0.15.0 - 2026-11-28

**In short:** a build is its store and its id in the store, so Google Play and App Store builds may share a bundle id; a catalog import maps store ids to the app's products and brings store listings and App Store prices; currencies the ECB does not publish (UAH, VND, ...) get market rates; GA4, Amplitude and Mixpanel events land in the player's session and on the player their SDKs know; the Unity package keeps Unity IAP in stripped IL2CPP builds and restores owned purchases on the first launch.

**Upgrade:** needs a publish with `--delete-data` over 0.14.0: the builds' keys change (Breaking, below). Load the setup again with `seed.py` (or the admin page) afterwards. Clients name the build's store in every request: update the Unity package (or the SDK) to 0.15.0 together with the server.

### Breaking

- A build is its store and its id in the store, so a Google Play build and an App Store build (or an Amazon, Huawei, Samsung build) may share a package name / bundle id. `game_app` gets `store_app_id` (the id in the store: package, bundle id, Steam App ID, any id of a web build) and its key `app_id` becomes `{store}:{store_app_id}` (`google:com.example.mygame`, `apple:com.example.mygame`); products, ledger rows, secrets scopes, integrations, revenue rows and every admin call use the key. Store API calls, notification URLs (`/notify/amazon?app=<package>`, ...), the game's `BillingEvent.app_id` and integration events carry the id in the store. The `.amazon` / `.huawei` / `.samsung` / `.quest` suffixes are no longer needed, and the `samsung_package_name` secret is gone (the build's id is the package).
- Client requests name the build by its id in the store and its store: routes whose path names no store (`/entitlements`, `/restore`, `/paywall`, `/paywall/event`, `/attributes`, `/redeem`, `/wallet`, `/wallet/spend`) and the game-backend routes `/server/*` take `store`; the SDKs send it (Unity from its store adapter, TypeScript `store`, Godot and Defold a `store` setting). Older clients are refused with `400 [ERR_BAD_REQUEST] store is required`.
- `admin_upsert_game_app` takes `store_app_id` instead of `app_id`; seed files (`apps.json`: `store_app_id`; the other files: build keys), `bulk_setup.py` (`store_app_id` column, product rows by key), `setup_google.py --package`, `import_revenuecat.py` (`--app apple=<bundle id>` → `apple:<bundle id>`) follow.
- Needs a publish with `--delete-data`: the builds' keys change. Load the setup again with `seed.py` (or the admin page) afterwards.

### Added

- Exchange rates for the currencies the ECB does not publish (UAH, VND, KZT, ...): the market rates of the open `fawazahmed0/currency-api` (jsDelivr, its `currency-api.pages.dev` mirror next; no key), fetched with the ECB's every 6 hours and backfilled a day per file back to the first sale (history from 2024-03-02). The ECB stays the source of its own currencies and a manual rate wins over both. New table `fx_market_day` (migrates in place); the report's `by_currency` rows say where each rate comes from (`rate_source`: `ecb`, `market`, `manual`, `telegram`), shown on Revenue → By currency, and `fx.market_as_of` gives the latest market day.
- A store catalog import maps every store id to a product of the app (a **→ Product** column): the build's own product, else the id without the bundle in front and a store suffix (`com.example.game.coins_700.ios` → `coins_700`), editable or picked from the app's products. A store id under a product of another build joins it (its id in this store), and two store ids under one product, or a product this build already has under another id, are refused before saving.
- App Store builds can have their own title and description (the App Store takes 35 and 55 characters, Google Play 55 and 200): the product dialog has App Store fields (empty: the shared ones) and character counts against each store's limit; Create in store sends each store its own text and shows the counts before the check; a catalog import fills each build's own listing, and a new row of another store only with what fits there.
- The catalog import brings the store listing (title and description, in English when the store has one) of Google Play and App Store products, and the App Store's prices (the US price, else the base territory's): a call or two per App Store product. The listing fills only fields that are empty here.
- The Setup tab asks Apple for a test notification from each App Store build's card (**Test notification**, next to Set in App Store Connect) instead of one button for every App Store build.
- The Products tab is a sortable grid with hideable columns, a search (product id, store ids, title), type and "missing in <build>" filters, and bulk actions on the checked rows: change the type, add to or remove from a build, create in the store, delete. The product dialog has **Delete** too (the product goes from every build; purchases of it stay in the ledger). `RichTable` takes an optional row selection.
- The Add an app wizard asks for the app's name first and derives the app key from it (`Magnet Rings` → `magnet-rings`) until the key is typed; the name is saved with the builds (`admin_set_app_name`). A name with no Latin letters leaves the key to the app id, as before.

### Changed

- A catalog import from Google Play (which does not say whether a one-time product is used up) suggests `non_consumable` for new one-time products whose id names a lasting unlock (`no_ads`, `remove_ads`, `premium`, `unlock`, `lifetime`, `vip`, ...) and `consumable` for the rest, marks the guess **check**, and a store id that joins an existing product takes that product's kind. `admin_list_store_products` rows carry `kind_known`.
- GA4 events can carry the player: `send_user_id` (**Send the player's user id as GA4 user_id**, off by default) sends the billing user id as GA4's `user_id`, for games that give Firebase the same id; and a purchase lands in the session it was made in when the client sends `attribution.ga_session_id` (Firebase's session id). Session ids are kept only from the latest request and used within 30 minutes of it (`session_at_ms`, set by the server), so refunds and renewals do not reopen an old session.
- Amplitude events land in the player's session when the client sends `attribution.amplitude_session_id` (the SDK's session id, used within 5 minutes), and Mixpanel events go to the player Mixpanel already knows when it sends `attribution.mixpanel_distinct_id` (the SDK's `distinct_id`, `$device:...` allowed; the billing id then goes as `purser_user_id`).
- The admin page names a build by its store ("Google Play", "App Store", "Steam"), with the platform only for a store of several platforms ("Xsolla (Android)"), instead of "Android · Google Play"; the import menu says "From Google Play".

### Fixed

- The setup check said when refunds were last read as "read 0 h ago": it says "just now", minutes, hours or days now.
- An App Store build whose app is not on the App Store yet failed with "App Store rejected the API key (HTTP 401)": Apple refuses production requests for such an app with 401, not 404, and Purser took the refusal for a wrong key without asking the sandbox. A transaction look-up, the refund sweep and the setup check go on to the other environment; the key is reported wrong only when both refuse it.
- A store catalog import with "Also add to" other builds overwrote their products: an App Store import (which carries no prices) set the Google Play prices to 0. The other builds now get only the products they do not have, and a store that reports no price keeps the price a product has. "Also add to" starts unchecked.
- The Apple keys are labelled by where they come from: the In-App Purchase key (Users and Access > Integrations > In-App Purchase) checks purchases, the Team key (App Store Connect API > Team Keys) imports the catalog and sets up the App Store.
- The refund sweep of Google Play builds read voided purchases from exactly 30 days back, which Google refuses ("Start time must be within [30] days of data"): it starts a day later now, so refunds no notification reported are found again.
- Set up with Google Cloud: a push subscription refused with `iam.serviceAccounts.actAs` says which service account it authenticates as (the build key's, possibly of another project) and that the token's account needs Service Account User; the role is in the list of needed roles too (docs/store-setup.md).
- Importing the catalog of a Google Play app without subscriptions (or one-time products) failed with `bad subscriptions response: EOF`: Google answers an empty list with an empty body. The refund sweep read an empty voided-purchases answer the same way.

## 0.14.0 - 2026-11-27

**In short:** Google Play notifications are authenticated by Pub/Sub's push token instead of a secret in the URL; integrations take the game's own event names and name free trials and subscription refunds apart, and GA4 counts renewals as purchases; releases carry a signed build provenance, and every page of the docs is rewritten for reading.

**Upgrade:** in place over 0.13.0 (one new table): no `--delete-data`, no backup needed. Google Play builds set up before need their push subscriptions changed (Breaking, below): until then their notifications are refused.

### Breaking

- Google Play notifications are authenticated by Pub/Sub's push token instead of a secret in the URL (a query string ends up in logs): the push subscription sends an OIDC token of the build's service account with the audience `purser-rtdn:<app_id>`, and the server checks it against Google's published keys (cached in the new table `google_cert`, fetched again for an unknown key at most once a minute). The push URL is `/notify/google` without `?secret=`, and `google_rtdn_secret` is gone. A Google Play build set up before needs its push subscription changed: run the Google Cloud setup again (Setup tab, or `setup_google.py`), or turn on authentication in the subscription by hand (docs/store-setup.md). The module publishes in place: no `--delete-data`.

### Added

- Releases carry a signed build provenance attestation of `purser.wasm` and `seed.example.zip`: `gh attestation verify purser.wasm -R yevhenii-sir/purser` checks that the file was built by the release workflow from the tagged commit (README, docs/getting-started.md).
- CI runs the Godot addon's tests on Godot 4.2, the oldest supported version.
- docs/releases.md, *Versions and upgrades*: Purser has not run a live game yet, how far each store has been tried (automated tests, sandbox and live purchases), what a release promises before and after 1.0, how often releases come out and how to upgrade. The README and the docs site's front page say the status.
- GitHub releases carry their notes from the changelogs (`tools/release_notes.py`: the release's section of `CHANGELOG.md` and of the Unity package's), and a tag without a changelog section publishes nothing. Every released section starts with **In short** and **Upgrade** lines, added to the earlier releases too.
- README: *Performance*, the measured answers per second and what limits them.
- Integrations take the game's own event names: `event_names` in GA4, Amplitude, Mixpanel, Braze (custom events) and OneSignal, next to AppsFlyer, Singular and Kochava; a name turns on an event the integration does not send by default, an empty one turns it off. Narrow keys name some of a kind's events apart: free trials (`trial_start`, `trial_converted`, `trial_cancel`, `trial_uncancel`, `trial_expire`) and refunds of subscriptions (`subscription_refund`); one without a name takes its kind's, and Adjust's `event_tokens` take them too. The admin page edits them in an **Event names** section of the integration, a switch and a name per event (switching on an event that is off by default fills in a ready name); for these integrations the switches replace the **Events** checkboxes (Braze keeps them for the payments it gets as purchases). The integration dialog is wider and split into **Connection** and **Events** tabs, with the **Enabled** switch next to its title; the **Events** checkboxes of the other integrations are grouped into payments and subscription changes, start checked (unchecked: not sent) and list only the events the integration sends (Adjust has none: its event tokens choose; Tenjin's `expire` is its `send_expire`); it has **Copy settings from**: the names and options of the same integration on another build of the app, without that build's app ids and key. Every integration event carries `trial` and `trial_conversion` (webhook and storage exports, Braze and OneSignal properties; `docs/bigquery-schema.json`).
- AppMetrica gets free trials as `trial_started`, the first payment after one as `subscription_converted`, and cancellations, re-enabled renewals and billing issues as `cancellation`, `uncancellation`, `billing_issues`.

### Changed

- GA4 gets renewals and the first payment after a free trial as `purchase` (was `subscription_renew`): GA4 counts revenue only of its e-commerce events, so renewals were missing from its revenue. A free trial is `trial_started` instead of a `purchase` of value 0, and the subscription changes (cancellations, billing issues, pauses, ...) go out when named in `event_names`.
- SECURITY.md: what anyone who knows a player id can read without player tokens, and turning them on instead of relying on ids nobody can guess.
- Docs: the README and the docs site's front page list every implemented store (Huawei AppGallery, Samsung Galaxy Store, Meta Quest and Telegram Stars were missing) and the SDKs for other engines.
- The module's tests are split by area (`server/spacetimedb/src/tests/`: the harness in `mod.rs`, one `<area>_tests.rs` per area) instead of one file of 10,800 lines.
- Docs: every page rewritten for reading, with the same facts: an opening that says what the page is for, numbered steps, tables for options and cases, warnings for what loses data or money, shorter sentences. The docs site's sidebar groups the pages (Get started, Stores, Your game, Selling, Revenue and alerts, Running the server, Migrating, Reference) and shows the open page's sections as a tree, with breadcrumbs above the page.
- CONTRIBUTING.md: `main` stays linear; work from side branches and agents' worktrees lands as rebased or squashed commits.

## 0.13.0 - 2026-11-26

**In short:** Moving to another server without losing a purchase (`migrate.py --switch`); admins sign in with Google, GitHub or Discord through an OpenID Connect provider, invited by email or by company domain; the admin page shows each role only what it can do.

**Upgrade:** in place over 0.12.0 (new tables only): no `--delete-data`, no backup needed.

### Added

- Moving to another server without losing a purchase (`docs/moving-servers.md`). `migrate.py --switch` pauses the old server (every client, server-key and store route answers `503` + `Retry-After`, its worker, deliveries, integration events and alerts wait), copies the database, marks the new one as moved in and then forwards every route of the old server to the new one, body and headers as they were, until nothing reaches it. The old server's Server page counts what still arrives per route and build; the new one lists per build whether purchases and store notifications reach it yet and what else points back (provider sign-in, inter-database delivery, admins with tokens); every page of a moving server says so. `/healthz` reports `moving`. Owner procedures `admin_set_move`, `admin_mark_moved_in`, `admin_move_checklist`; the new table `forwarded_daily` migrates in place.
- Docs: a stable address of your own in front of the server (Caddy and Cloudflare Worker recipes) so a move needs no new game build and no store console changes, and everything that knows the server's address. The public address setting accepts such an address (`https://billing.example.com`), not only the route base.
- Admins sign in with Google, GitHub, Discord and other accounts through an OpenID Connect provider: SpacetimeAuth on maincloud, any provider on a self-hosted server (docs/self-hosting.md, *Sign-in with Google, GitHub and other accounts*). Admins → *Sign-in with a provider* sets the issuer and client ID (Purser checks the provider's discovery document: exact issuer, PKCE with S256); coworkers are invited by email with a role and apps, and the first sign-in with that verified email within 7 days makes them an admin. They stay bound to the provider and client they joined with: a token another application got from the same provider is refused. Tokens keep working. Domain rules let everyone with a verified email of a company domain in as Viewer or Support, optionally only accounts of the organization (Google Workspace's `hd` claim); public email domains are refused, the docs list the rules of use, removing the rule removes its admins, and someone removed stays out of the rule until invited. New tables `admin_invite`, `admin_sign_in`, `admin_domain_rule` and `admin_domain_block` migrate in place.
- A logo (`docs/images/purser.svg`): the docs site's logo and favicon, the admin page's favicon and its mark in the sidebar.
- Docs: *How it works* (`docs/flows.md`), sequence diagrams of purchases, store notifications, delivery retries, restores on another player, Stripe, Steam and Telegram checkout, analytics events, paywalls and the wallet.

### Changed

- Admin page: every role sees only what it can do. Viewers get no buttons that change anything and read settings as disabled fields; support sees the player actions and manual grants; editors no keys, store setup or account keys; server-wide actions (rates, store fee, revenue rebuild, worker, metrics, delivery hosts) are hidden from admins limited to some apps or, for the hosts, from everyone but the owner. The demo takes `?role=viewer` (or `support`, `editor`, `admin`) to show it.
- Add an app wizard: an editor (no keys capability) sets up the app without keys: the delivery and store key steps say which keys an admin adds on the Keys tab instead of asking for them.
- Admins page: the admin list is a sortable grid with a search (name, email, identity, apps) and a role filter (one of them: the admins of domain rules); an admin's apps show as a control like the role (the first app and how many more, all of them in its tooltip); picking apps (admins, invitations, domain rules, alert channels) names the chosen ones above the list, lists them first and ticks everything a filter matches at once; lists of apps in tables take one line; *Needs attention* on the Overview pages through every problem with a filter instead of showing 12; changing the role or apps of an admin who joined through a domain rule asks first, since it detaches them from the rule.

## 0.12.0 - 2026-11-26

**In short:** Samsung Galaxy Store and Meta Quest; virtual currency wallets; paywall audiences and install cohorts; Google Play subscription add-ons and price changes of subscriptions; Singular, Branch, Kochava, Braze and OneSignal integrations and an S3-compatible export; client SDKs for TypeScript, Godot and Defold.

**Upgrade:** publish with `--delete-data` and keep the data with `backup.py` (see Breaking).

### Breaking

- Publish with `--delete-data` (keep the data with `backup.py`): `purchase` gains `price_change` and `price_change_micros`, `placement` gains `audiences_json`, `product` gains `wallet`, `revenue_report_job` gains `subs_next_ms` and `subs_json` (not backed up: reports are counted again). The new `running_subscription` is derived from the ledger: the restore's reindex fills it.

### Added

- Large ledgers: the subscriptions running now are counted a batch per scheduled call, in windows of when their access ends, from a new in-memory table of the paid subscriptions players own (`running_subscription`, kept in step with the ledger like `owned_purchase`, with what is counted: no step reads the ledger) (`subs_count.rs`): the daily snapshot (`subscription_daily`) is a walk of its own (new tables `subscription_snapshot_job`, `subscription_snapshot_tick`), and the full report counts `active_now`, MRR and the renewal states in a phase of its background job. Both read every subscription players own in one call until now (~0.3 s of native code at 100,000 purchases, growing with the subscribers).
- Google Play subscription add-ons: the other line items of a subscription purchase (products bought and billed with it) are recorded as subscriptions of their own (ledger id `google:{order}+{product}`, token `{token}#{product}`): granted to the purchase's owner, counted in revenue and `/entitlements`, renewed and ended with the purchase, and ended alone when the player removes one. Only the first line item was recorded until now. The subscription is the purchase's first line item.
- Price changes of subscriptions: a price increase announced by Google Play (`priceChangeDetails`) or the App Store (`priceIncreaseStatus`, `renewalPrice`) is kept on the purchase (`price_change`: `consent_needed`, `accepted`, `scheduled`; `price_change_micros`). The purchase page shows it, the purchase list filters the subscriptions whose player has not accepted an increase (they end with their period unless the player does), and the full report counts them (`price_consent_needed_now`, on the Revenue page). `purchase` gains `price_change` and `price_change_micros`.
- Audiences of a placement (docs/paywalls.md "Audiences"): groups of players who get their own paywall instead of the variants and the A/B test, by the build's platform, the client's app version, days since the player was first seen, a running subscription, products owned and player attributes (`/attributes`: country, spender segment, ...). The first matching audience wins; its paywall is served and counted as variant `audience.{id}`. Edited in the placement dialog of the Paywalls tab. `placement` gains `audiences_json`.
- Install cohorts in the full revenue report and on the Revenue page: players by the month the server first heard from them, with how many paid and their cumulative net revenue per installed player by month since the install (docs/analytics.md). New table `install_daily` (new players per build and day, counted from this version on): publish in place.
- Virtual currency wallets (docs/wallet.md): a product's `wallet` (`gems:100`, per unit) credits the player's balance when the purchase is granted and takes it back when it is refunded or revoked (the balance may go below zero), again when it is reinstated. The game reads and spends balances with `/wallet` and `/wallet/spend` (builds with player tokens) or from its backend with `/server/wallet`, `/server/wallet/grant`, `/server/wallet/spend` (server key scope `wallet`); every change has a reference and is applied once. The player page shows balances and history and adjusts them (Support); exports and erasures include the wallet. New tables `wallet_balance`, `wallet_tx`; `product` gains `wallet`.
- Samsung Galaxy Store (store `samsung` of `android` builds): `/verify/samsung` checks one-time products with Samsung's receipt API (by `purchaseId`) and subscriptions with the Galaxy Store Developer API (service account: `samsung_service_account_id`, `samsung_private_key`); after the grant the server consumes consumables and acknowledges subscriptions. Instant Server Notifications (`/notify/samsung?app=…`, a JWT verified with `samsung_iap_public_key`) look the purchase up again; subscriptions are re-checked when their period ends. `samsung_package_name` names the package when the app id is not it. The price paid and the buyer's country come from Samsung. No schema change.
- Imported purchases of the last 62 days count in the builds' sales (`build_sales_daily`), so business alerts work right after moving from another backend (`admin_import_purchases`, `import_revenuecat.py`) instead of a week later.
- S3-compatible export (`s3`): every event as the same NDJSON object as the Cloud Storage export, uploaded with a path-style `PUT` to AWS S3, Cloudflare R2, MinIO or any S3-compatible endpoint (`endpoint`, `region`, `bucket`, `prefix`; secret `s3_access_key` = `ACCESS_KEY_ID:SECRET_ACCESS_KEY`), signed with AWS Signature V4 (`purser_core::sigv4`, checked against AWS's published test suite).
- Singular integration (`singular`, S2S EVENT endpoint, `singular_sdk_key`): revenue events with the Singular SDK's device id (`sdid`, V2) or the device ids (V1), refunds with a negative amount, cancellations as `subscription_cancelled`; `event_names` renames them. New attribution keys `singular_device_id` and `app_set_id`.
- Branch integration (`branch`, v2 Event API, `branch_key`): purchases, renewals and paid subscription starts as `PURCHASE` with revenue, free trials as `START_TRIAL`, refunds and expirations as custom events.
- Kochava integration (`kochava`, server-to-server events, `kochava_app_guid`): events with the revenue in `sum`, matched by the new attribution key `kochava_device_id` or the device ids.
- Braze integration (`braze`, `/users/track`, `braze_rest_api_key`): purchases (refunds with a negative price) and `purser_<kind>` custom events, subscription changes included, for `external_id` = the billing user id.
- OneSignal integration (`onesignal`, Custom Events API, `onesignal_api_key`): every event as a `purser_<kind>` custom event for `external_id` = the billing user id, with an idempotency key.
- Integrations that answer 2xx and name refused events in the body (Singular, Braze, OneSignal) count those events as failed instead of sent.
- Meta Horizon Store (Meta Quest; store `meta` of `android` builds): `/verify/meta` checks the player's user proof (`store_user_proof`, a nonce from `Users.GetUserProof`, with the Meta user id as `store_user_id`) with `user_nonce_validate`, then looks add-ons up in `viewer_purchases` and subscriptions in `application/subscriptions` with the app access token (`meta_app_id`, `meta_app_secret`). The server consumes consumables after the grant (`consume_entitlement`); Meta sends no notifications, so subscriptions are re-checked when their period ends. `/restore` takes one `store_user_proof` for all its items. The setup check lists the app's add-ons with the token.
- Unity: `MetaQuestStoreAdapter` with its bridge (sample "Meta Quest").
- Client SDKs for other engines (docs/sdks.md): `@purser/client` for TypeScript (`sdks/typescript`: web games, Cocos Creator, PlayCanvas, Telegram Mini Apps; `fetch`, no dependencies; Stripe and Telegram Stars checkout helpers, signed answers checked with Web Crypto), a Godot 4 addon (`sdks/godot`, `HTTPRequest`) and a Defold module (`sdks/defold`, `http.request`, a library dependency). Each covers `/verify/<store>`, `/restore`, `/entitlements`, `/paywall`, `/paywall/event`, `/attributes`, `/redeem`, `/wallet`, `/wallet/spend`, player tokens refreshed after `401 ERR_CLIENT_AUTH`, retries of transport errors, 5xx and 429 (`Retry-After`) but never other 4xx, and the Unity package's rules for finishing store purchases. What each sends is kept in `server/spacetimedb/sdk-requests/` (`typescript.json`, `godot.json`, `defold.json`); the module's tests parse every body, refuse fields the server does not read and replay the purchase flow.
- Unity: Google Play subscription offers chosen by the game (`GetGoogleOffersAsync`, `PurchaseOptions.GoogleOfferToken`)
  through an Android plugin of the package, next to Unity IAP 5, which buys only the first offer of a product. The
  purchase reaches `/verify/google` like any other, with its `offer_id`; the server acknowledges it. No server change.

### Changed

- Overview: a **Needs attention** list of open owner alerts and builds whose setup check warns or fails (a click opens the Alerts page or the build's Setup tab); a waiting purchase's error is a line under its id, the whole text on hover, instead of a column cut off at the table's edge.
- The purchase panel is twice as wide (it stayed at the side sheet's narrow default), so its details and history read without breaking every id.

## 0.11.0 - 2026-11-26

**In short:** Huawei AppGallery and Telegram Stars; promo codes and purchases of several units; prices, taxes and refunds read from the stores' APIs; refunds and extensions from the purchase page; business alerts, `GET /metrics` and an `analytics` = `off` mode for large games.

**Upgrade:** publish with `--delete-data` and keep the data with `backup.py` (see Breaking).

### Breaking

- Publish with `--delete-data` (keep the data with `backup.py`): `purchase` gains `quantity`, `tax_micros`, `refund_share_milli`, `reinstated`, `access_was_until_ms` and `error_log_id` (`backup.py restore` gives the restored purchases `quantity` 1, the rest 0). `revenue_report_row` is gone. The business alerts read the new `build_sales_daily`, which starts empty: `revenue_drop`, `refund_spike` and `no_purchases` compare against a week of sales recorded after the upgrade. The delivery event (`BillingEvent`, the webhook body, the `spacetimedb_idc` struct) gains `quantity` after `kind`: game modules add it to their struct (`server/game-receiver`, docs/game-integration.md).

### Added

- Promo codes: an app's codes (admin page → the app → **Promo codes**, `admin_upsert_promo_code`) give a product of its catalog to each player once, without a payment: `POST /redeem` grants it through the ledger like a manual grant (no revenue, the game gets `grant`; a subscription code lasts its days), limited by a number of players and an end date. Unity: `RedeemCodeAsync`, which raises `PurchaseSucceeded` like a purchase. New tables `promo_code`, `promo_redemption`: publish in place. Redemptions are erased and exported with the player's data.
- Purchases of several units at once: a Google Play product with multi-quantity (refused until now) and a StoreKit purchase with a quantity are granted with `quantity` in the game event and the `/verify` answer (Unity: `PurchaseResult.Quantity`); the ledger row keeps it and its price is the unit price × the quantity (App Store transactions report the unit price, although Apple's reference says the total). Integrations get the quantity (GA4 items, AppsFlyer `af_quantity`) and, where they multiply the price by it (Tenjin, AppMetrica, Amplitude), the unit price. A refund of some units of such a purchase is a partial refund (below).
- Unity: `HuaweiStoreAdapter` and `TelegramStoreAdapter` with their bridges (samples "Huawei AppGallery", "Telegram Mini App").
- Huawei AppGallery (platform `huawei`): `/verify/huawei` looks purchases up in the HMS IAP Order and Subscription services with an app-level token (`huawei_client_id`, `huawei_client_secret`, optional `huawei_site`), server notifications (`/notify/huawei?app=…&secret=…`, version 2 or 1) look the purchase up again, subscriptions are re-checked when their period ends. The price paid and the buyer's country come from Huawei.
- Telegram Stars (store `telegram` of `web` builds): `/checkout/telegram` creates an invoice link of the game's bot for a product priced in `XTR`, the bot's webhook (`/notify/telegram?app=…`, set from the Setup tab) answers pre-checkout queries and grants `successful_payment` / revokes `refunded_payment`, `/checkout/telegram/status` answers from the ledger. Subscriptions renew every 30 days; one that is not paid again ends with its period. Stars count as $0.013 in revenue. New table `telegram_order`: publish in place.
- `analytics` = `off` is the mode for large games: only what purchases need is kept, and business alerts (`revenue_drop`, `refund_spike`, `no_purchases`, `notifications_silent`, the daily summary) and the revenue gauges of `/metrics` keep working. They read a new table `build_sales_daily` (production sales per build, day and currency, counted live in every mode and kept 62 days; publish in place) instead of the revenue aggregates. The `no_purchases` check reads a build's latest purchases backwards from now instead of a whole day of them. docs/self-hosting.md "Large games": a database per game, analytics in the integrations and BigQuery.
- Large ledgers: batched jobs no longer read the rest of a table in every step. A SpacetimeDB range scan hands the module every row of its range at once, so `.take(n)` of an open range read everything after the cursor; the revenue rebuild, the ledger reindex, the background report and `admin_backup_page` now read growing windows of the column (`scan.rs`), and their steps cost the same at 1,000 and at 100,000 purchases (the slowest step of a rebuild of 100,000 purchases was ~190 ms of native code and grew with the ledger). A report reads the subscriptions players own once instead of twice. The player page lists the newest 500 purchases of a player, and every older one that backs an entitlement or is not finished (`purchases_total` counts them all); the purchase list reads at most 5,000 ledger rows per call (was 20,000). `cargo test -p purser --release profile -- --ignored --nocapture` times every feature at growing ledger sizes (`profile.rs`, `PROFILE_SIZES`).
- The purchase worker no longer reads a purchase's history (`purchase_log`, kept on disk and possibly not in memory): whether a row was reinstated, the access end a refund replaced and the history row of the last error are columns of `purchase`. A repeated look-up of a subscription that changed nothing no longer reads the subscription's other periods.
- Analytics modes (server setting `analytics`, Server → Analytics): `full` counts the full revenue report (payer cohorts, LTV, ARPPU, Apple Ads campaigns, trials, subscriptions running now) in a background job, a batch of purchases per scheduled call, so a server-wide report no longer holds purchases and requests while it is counted; `light` keeps only the daily totals (business alerts and `/metrics` keep working, nothing reads the ledger for a report); `off` counts nothing, and turned on again the totals are rebuilt from the ledger. Each step adds what it counts to the job (payer cohorts, LTV, ARPPU, campaigns and trials are counted a payer and a subscription at a time), so no step reads more as the ledger grows. New tables `revenue_report_job`, `revenue_report_tick`, `revenue_report_visit` (not backed up): publish in place.
- Business alerts: `revenue_drop` (yesterday's revenue of a build below half of its average day of the week before), `refund_spike` (more than 20% of yesterday's purchases refunded), `no_purchases` (a build that sells every day recorded nothing for 24 hours), all on with thresholds on the Alerts page, and `digest`, a daily summary of each app (off by default; yesterday's revenue against the day before, purchases, subscriptions, refunds).
- `GET /metrics` in the Prometheus text format: the queue, ledger rows by status, store notifications, integration events, open alerts and today's revenue per build, for a scraper with the `metrics_token` secret (the Server page creates it).
- Prices and refunds from the stores' APIs. Google Play: the server reads the order of each new purchase and subscription period (Orders API, at most 1 s of the request) and records what the buyer paid with tax, the tax and the buyer's country, so revenue no longer depends on the client's or the catalog price, and subscription periods at an introductory price count that price instead of the renewal price; integration events deduct that tax for `net` (`tax_micros` in the event). A refund of some units of a multi-quantity purchase (RTDN `refundType` 2, the voided purchases with `voidedQuantity`) counts their share of the price as a partial refund and keeps the purchase. App Store: a prorated refund (`revocationType` `REFUND_PRORATED`, API 1.19) counts `revocationPercentage` of the price, a reversal gives the same share back; `offerType` 5 is the `retention` offer. The purchase page shows units, tax and refunds.
- Refunds and extensions from the purchase page: **Refund** returns the money of a Google Play order in the store (`orders.refund`, access revoked; `admin_refund_purchase`) and revokes the purchase as a store refund; **Extend** moves the next renewal of a Google Play (`defer`, 1-365 days) or App Store subscription (Extend Renewal Date, 1-90 days with a reason) later and grants the new expiry (`admin_extend_subscription`). Both need the Support role and are in the audit log.
- Refunds a store notification missed are found by the stores themselves: every 6 hours per build the worker reads Google Play's Voided Purchases API (the last 30 days, then from where it stopped) and the App Store notification history (`REFUND`), and revokes what the ledger still has as paid. The setup check shows the last reading and how many refunds the notifications had missed (a sign the notification setup is broken); `admin_sweep_refunds(app_id)` reads them now. New table `refund_sweep`: publish in place.

### Fixed

- `backup.py restore` splits its inserts by size: SpacetimeDB refuses a SQL query over 50,000 bytes, and 200 rows of a wide table (purchases) were more than that. Checked with an upgrade of a 0.10.0 database of 2,000 purchases: backup, `--delete-data` publish of 0.11.0, restore.
- Imported purchases that were refunded or expired before the import (`admin_import_purchases`, `import_revenuecat.py`) count as refunds and churn again: the import logs what the live hooks would have counted, which the revenue rebuild replays; it counted none of them.
- The Alerts page and other tables with an action column without a title no longer fail to render once they have rows.
- The `/metrics` URL on the Server page uses the public address when one is set.
- With `analytics` = `off` the Revenue page and an app's Revenue tab explain the mode (revenue goes to the integrations and BigQuery; alerts and `/metrics` keep working) instead of showing the server's error, and Overview and Apps say why revenue is missing. In `light` mode the active subscriptions card shows the last daily snapshot instead of 0. The demo switches the analytics mode for the open tab, so each mode's revenue pages can be seen.
- The admin page demo shows the current features: Huawei AppGallery and Telegram Stars builds, VAT and multi-unit purchases, a prorated refund, promo codes, an alert channel with business alerts and the daily summary.

## 0.10.0 - 2026-11-25

**In short:** Purchases under load: queue drainers, a 3 s budget per client request, purchases that wait for a setup fix instead of failing; every delivery event has an `event_id` and webhook signatures carry the time; delivery to a game database on the same server (`spacetimedb_idc`); observer mode, bulk setup from CSV and the Stripe customer portal; many revenue, refund and security fixes.

**Upgrade:** publish with `--delete-data` and keep the data with `backup.py` (see Breaking).

### Breaking

- Publish with `--delete-data` and keep the data with `backup.py` around it (docs/self-hosting.md, Upgrading): `purchase` gains `lease_until_micros`, `step_seq`, `step_at_micros` and `blocked`, `pending_purchase` gains `blocked`, `store_notify_health` gains `other_topic`, `revenue_daily` / `revenue_country_daily` gain `trial_expirations`, `subscription_daily` gains `trials`, `paywall_daily` gains `viewers`. Run `admin_rebuild_revenue` after the restore: trial conversions and expired trials are counted by the new rules.
- Revenue: the trial funnel and paid retention are counted apart. The first payment after a free trial is a new subscription (`new_subscriptions`, still also `trial_conversions`), not a renewal; a trial that ends unpaid is a `trial_expiration`, not an expiration; active subscriptions and MRR count paid subscriptions, running trials are `trials_now` (and `trials` in the daily series). Churn and the renewal rate are about paid subscriptions only; `trial_conversion_rate` is new (in total and per month).
- Unity: a purchase the game grants itself after `await PurchaseAsync(...)` (without a `PurchaseSucceeded` handler) is finished in the store after that code ran, not before; `RestoreAsync` with several stores sends each store's purchases to its own build.
- Paywall A/B tests count players, not views: a player counts once per test (outside tests once a day) as a viewer of the variant the test assigns them (new table `paywall_viewer`, kept for `retention_days` after the last view and erased with the player), and conversion is buyers ÷ players. Results gain `viewers`, `buyers` and `arpu_per_viewer_usd_micros` (was `arpu_per_view_usd_micros`); the probability to be best needs 100 players per variant (was 100 views).
- Delivery contract: the event (`BillingEvent`, the webhook body, the `spacetimedb_idc` struct) has `event_id` (the same on every retry of an event, another for every other event of the purchase, a second refund after a reinstatement too) and `occurred_at_ms`. Games apply each `event_id` once: dedup by `(transaction_id, event)` dropped legitimate repeats. Game modules add the two fields to their `BillingEvent` (spacetimedb and spacetimedb_idc deliveries check the struct); `server/game-receiver` and its bindings are updated.
- Webhook signatures carry the time: `X-Billing-Signature: t=<unix seconds>,v1=<hex(HMAC-SHA256(secret, "<t>." + body))>`, signed when sent (every retry anew), for game, integration and alert webhooks; receivers check the HMAC and refuse a `t` more than 5 minutes off (docs/game-integration.md has a checker). Webhooks also get `X-Billing-Event-Id`.

### Changed

- CI: the release workflow runs the whole CI on the tagged commit before it builds anything; GitHub actions are pinned to commits (Dependabot keeps them current); the private-hostname check reads its pattern from the secret `PRIVATE_NAMES_RE` (move it from the repository variable: a variable is printed in the logs) and lists only the files that match. Script tests check that `backup.py` skips every scheduled table and renumbers every auto-increment one; the end-to-end check compares restored rows with the backup and writes the log after a restore.
- SpacetimeDB 2.16.3 (was 2.16.1; publish to a 2.16.3+ server, the Docker image and CI use it). The module tests no longer build the SpacetimeDB host: no Perl, OpenSSL or wasmtime build.
- Integration events, owner alerts and answers to Apple refund requests are no longer lost when an attempt is cut short (a restart, a trap): the host deletes a one-shot row before the call, so each attempt puts a stand-in row back (due 5 minutes later, counting as one attempt more) and removes it when it ends.
- `backup.py` reads the large tables through the new owner-only procedure `admin_backup_page`, which walks the column's index: `/sql` uses an index only for equality, so every window scanned the whole table and held the database meanwhile. A database of an older module is still read with `/sql`. Restores skip the new outbox tables.
- Purchases left for later (a slow store or game, a failed step) are worked through by queue drainers instead of 5 a minute per build: up to `worker_lanes` (new server setting, default 2, at most 8) run at once, builds taking turns, each going on a second later while purchases are due. A purchase left due (a request out of time, an admin grant, an import) starts them at once instead of at the next minute. A load test with the data on disk emptied a queue of 3,700 purchases in 12 seconds; before, a build drained 7,200 a day.
- A client request spends at most 3 s on store and delivery calls (was: started calls for 5 s, each waiting up to 10 s), `/restore` 5 s (was 15). A call that waits keeps one of the host's module instances, which every route shares: a store that hangs no longer stalls `/entitlements`. A look-up that does not answer in time is `502` (the SDK sends the purchase again); a delivery that does not fit is `pending` and a drainer finishes it at once.
- A build whose store or game does not answer is left for a minute by the drainers (was: when a call took 10 s).
- `/restore` per build: 600 a minute (was 120).
- Slow revenue reports are kept: one that took 300 ms or more to count is answered again to the same question for an hour (per range, sandbox and the builds the admin sees) and counted again only when someone asks after that, so nothing runs while nobody looks and admins share one count. `"refresh": true` counts it again at most once a minute; new rates, a rate override and a rebuild drop them. SpacetimeDB computes one call of a database at a time, so a server-wide report keeps purchases waiting while it is counted: with 2,000 builds a 30-day summary took 4 s and a 90-day one 13 s on every visit; a kept answer takes 30 ms. The Overview and Apps pages read the new `admin_revenue_overview` (totals, series and per-app numbers only: 0.7 MB instead of 6 MB with 2,000 builds); they and the Revenue page show when the numbers were counted, with a refresh button that waits out the minute. New table `revenue_report`: publish in place, no `--delete-data`.
- A purchase step that cannot work with the setup as it is (a missing `spacetime_token` / `webhook_secret` / Google service account, a SpacetimeDB host the owner has not allowed, a `spacetime_db` that is not an identity for `spacetimedb_idc`, a deleted build) is **blocked** (`purchase.blocked`) instead of retried with backoff forever: nothing is sent, the `delivery_failing` alert is raised at once, the row is tried again as soon as the build, a secret of its scope or the delivery hosts change (and every 6 hours), and its history says `blocked` / `unblocked` once. `/healthz` reports `blocked_purchases`; `stuck_purchases` and the alert's resolution count blocked rows too.
- The Overview's queue says what each purchase waits for (`admin_overview` → `pending[].waiting`): `running`, `blocked`, `game_answer` (an inter-database call without an answer yet), `due`, `retry` or `later`.
- A revenue report counted for the first time is no longer counted side by side by every admin who opens a page meanwhile (at midnight every open page asks at once): the first count leaves a placeholder, the others get `[ERR_REPORT_COUNTING]` and the admin page asks again every 3 seconds until the count is kept (for 2 minutes at most: a count that never finished no longer holds anyone).

### Added

- Docs brought in line with the code: Unity IAP in the quick starts, the Docker image at 2.16.3 and a body limit in the Caddy configs, `/verify` fields and statuses, `/entitlements` `paused` / `family_shared`, the `/restore` budget, the build's store-call limit, all integration event kinds and their common settings, the stuck-purchase threshold (3), JSON-string arguments in `spacetime call` examples, `spacetimedb_idc` in bulk setup and self-hosting, admin calls missing from the reference, store fees per store, what subscriptions and churn count, and the repository map in AGENTS.md.
- Admin page: dropped integration events per build with **Resend** (`admin_replay_integration_events`; admins read `integration_dead`), Steam build settings (Steam App ID, sandbox, required auth ticket; admins read `steam_build`), and the Server page's Worker section (`worker_lanes`, `retention_days`). Form labels name their fields, and clickable rows and cards open from the keyboard.
- Admins page: a matrix of what each role may do (every admin action of the server by role, marking those an admin limited to some apps cannot use), and the add-admin dialog lists what the chosen role and apps will allow.
- Delivery `spacetimedb_idc`: a game database on the same SpacetimeDB server or cluster gets `purser_grant` / `purser_revoke` through inter-database calls, written with the ledger step and run exactly once, in order, with billing's database as the caller (no token, no HTTP, nothing lost on a restart). `spacetime_db` is the game database's identity; the ledger row waits for the game's answer and retries a refused call with backoff. The reference receiver is `server/game-receiver`; the end-to-end check publishes it and delivers a grant to it. Admin page: the Delivery tab and the wizard offer it; the setup check shows billing's identity for the game's allowlist. New tables `game_grant_outbox`, `game_revoke_outbox`, `idc_call`: publish in place.
- `server/publish_check.py`: asks the server whether a module publishes in place (SpacetimeDB's `pre_publish` migration plan), before publishing; exit code 2 when it needs `--delete-data`.
- docs/self-hosting.md: what SpacetimeDB leaves to the proxy and the operator (open metrics and profiling endpoints, unlimited request bodies, logs and snapshots that are never deleted, `config.toml` defaults, `spacetime lock` for production databases), and the capacity numbers measured with the data on disk.
- The queue in `/healthz`: `due_purchases`, `oldest_due_secs`, `queue_drainers`, and `status: backlog` (200) when a purchase has been due for 15 minutes. Alert rule `queue_behind` (`queue_behind_minutes`, default 15). The Overview shows due purchases, the drainers and a warning when the queue is behind.
- `tools/loadtest.py`: a load test on a local SpacetimeDB with a local proxy as a slow store; docs/self-hosting.md "Capacity" has the numbers and how to size the host's instance pool (`procedure-instance-pool-size`).
- New tables `drain_lane` and `drain_schedule`: publish in place, no `--delete-data`.

- `POST /manage/stripe`: a Stripe customer portal session for the player's subscription (cancel, change the card, invoices), for builds with player tokens; others answer `ERR_PLAYER_TOKENS_REQUIRED` and link Stripe's portal login page. Publish in place: no `--delete-data`.
- `seed.py --server-key <game_key>` (`--key-name`, `--key-scopes read,grant,revoke`) makes a key for the game's backend in the terminal, as the admin page does, and prints it once.
- Bulk onboarding for hundreds of apps (docs/bulk-setup.md): `server/bulk_setup.py` creates or updates builds and products from `apps.csv` / `products.csv` (or JSON), checks every row first and reports errors per line, prints the diff with `--dry-run`, and with `--from-stores` adds the products Google Play and the App Store list with their prices and periods; a second run changes nothing. `seed.py --check-all` checks every enabled build and prints a summary table (exit code 1 on failures). `setup_google.py` sets up any number of Google Play builds, 20 per call, grouped by developer account, on one topic.
- Games that keep their own IAP code (observer mode, docs/observer-mode.md): `/verify` and `/restore` take `client_finished` (the game finished the purchase in the store; honored for builds where the client grants), so the server records and follows the purchase without consuming or acknowledging it.
- Every integration takes `events` (event kinds to send) and `skip_client_purchases` (leave out first purchases of Google Play, the App Store and Amazon that the game's own SDKs report): renewals, refunds, cancellations and web store purchases still go out, nothing is counted twice. Admin page: both on the integration form of every kind.
- Child-directed apps: the app setting **Child-directed app** (`admin_set_app_policy`, table `app_policy`) drops advertising ids the client sends; they are neither stored nor sent to integrations.
- Xsolla builds on Android and iOS next to the app store build (a mobile game that sells some players through Pay Station; attribution integrations get the device ids). `return_url` may be an app link of the game, with a redirect policy that returns the player at once.
- `POST /claim/xsolla` moves the non-consumables of an old client-side Xsolla integration (device-id login, Xsolla inventory) to the billing user, read from Xsolla with the player's Login token; not counted as sales. Optional key `xsolla_login_project_id`.
- Cloud Storage export: `attribution_json` (the device ids as a string) for a BigQuery `JSON` column; docs/bigquery.md with the table schema.
- New table `app_policy`: publish in place, no `--delete-data`.

### Fixed

- A revenue rebuild gives the live numbers whatever happened to a purchase afterwards: the live hooks log what they counted (refund with its amount, expiration, reinstatement) and the rebuild replays it. It counted from the final status before, which differed for upgrades, refunds after expiry, pauses, reinstatements and refunds after an admin revoke.
- Revenue: payers of different apps sharing a player id are separate payers (cohorts, ARPPU); LTV counts only months that are over; Family Sharing rows are not sales; a currency without a rate for two weeks is converted at its last known rate (listed under `fx.stale`) instead of counting 0 USD; MRR takes the product's billing period instead of guessing it from the row's span; a report counted while the kept reports were forgotten (new rates, an override, a rebuild, a commission change) is not kept.
- The store fee estimate uses each store's usual fee (Google Play and App Store 15 %, Amazon 20 %, Steam 30 %, Stripe 3 %, Xsolla 5 %) until a server-wide percent is set; it used 15 % for every store.
- Paywall tests: the probability to be best uses exact Beta posteriors, scores only variants still shown, and is shown once each has 100 views (a variant without data or switched off looked like a likely winner); purchases count for a test only when they reached the game and were paid by the player, and only for the variant the test assigns the player (the client names it).
- Integrations: a Cloud Storage key error and an event that cannot be read keep the event for a replay (they were lost); partial refunds are reported, and a full refund after them reports what was left; AppsFlyer gets `att` as a number and the OS version; AppMetrica gets `transaction_id` to deduplicate; platforms deduplicate by the event id (a second refund after a reinstatement was dropped); Stripe product creation uses a key per job (creating a product again within a day returned the deleted one); Apple refund answers say when the player had a free trial; a catalog import that hit its page limit says so instead of listing products as missing.
- Alerts: "resolved" follows only an alert that was sent (a flapping problem sent resolved messages for alerts it had throttled); one-off alerts (an integration dropped an event) no longer stay open forever; failed answers to Apple refund requests raise an alert.
- Deleting a build stops its queued purchases (with a note in their history) and removes its outbox rows, dropped integration events and inter-database calls; they failed forever and kept raising alerts. Builds whose rows were restored or written with SQL before their counters existed are worked through. A drainer the host starts late no longer takes a lane another one holds.
- Saving a build without `enabled`, `allow_sandbox`, `client_consumes` or `apple_refund_mode` keeps the stored values (the setup wizard turned sandbox purchases back on and re-enabled disabled builds).
- `/healthz` counts at most 10,000 queued rows; the admin page is inflated once per instance for clients without gzip; a declared body over the limit is refused before it is read; ids from unauthenticated requests are quoted and cut in logs.
- Admin page: the Paywalls tab of an app without placements, revoking a server key (the list did not refresh), the purchase panel (an error kept it loading; Retry now reloads it and shows only for rows with work, to roles that may), a new player token secret written to some builds only (it was not shown), a store creation that failed for one build (a retry was refused), the public address (Save before it loaded cleared it), errors that hid sections, Rebuild on an app's page (it rebuilt every app), "Nothing found" while more purchases were to read, an empty store fee saved as 0 %, an invalid exchange rate saved silently, a manual grant to a player id with spaces.

- A refund, restore or re-verify that lands while a grant is on its way to the game no longer lets a second request or drainer send the revoke at the same time (the revoke could arrive first and leave the reward in the game): a step holds the row (`purchase.lease_until_micros`, a new column) and what changed meanwhile runs when it ends. A step that failed after the row changed no longer delays the new work.
- `spacetimedb_idc`: the game's answer is matched to its call (`idc_call.msg_id`, `kind`), so a late answer to the grant no longer completes the revoke. A revoke waits until the game answered the grant (they go through different outboxes), a grant is sent again when the access end changed while it waited, a call without an answer for an hour counts as a failed attempt (alerts, `/healthz`), `admin_requeue_purchase` sends it again, and a changed `spacetime_db` re-sends waiting calls to the new database.
- Paused Google subscriptions are re-checked when they should resume (the re-check was scheduled but skipped), store outages no longer count toward giving up a re-check, a re-check that gives up says so in the purchase's history, and pause and billing facts of a row that already ended are kept.
- A Google purchase whose `obfuscatedAccountId` is the hash of a long player id is no longer recorded for a player named like the hash (the client's verify then got `ERR_TX_CLAIMED`); 64 hex digits name a player only when the server knows one by that id (a SpacetimeDB identity).
- Xsolla: a payment webhook retried or replayed after the refund no longer grants the order again.
- App Store `REFUND_REVERSED` reinstates the transaction it is about (was: the subscription's latest period) and only when Apple does not report it revoked again. Verifying an older transaction of an upgraded subscription records the new product instead of answering `invalid`.
- Google voided-purchase notifications of one-time products are checked with Google before anything is revoked, and a refund of some units of a multi-quantity purchase no longer revokes the whole purchase. Purchases of more than one unit are refused with a retryable error (they were granted as one).
- Amazon: an RVS answer that cannot be read (a proxy page) is retried instead of answering `invalid`, and a product kind that differs from the catalog is a setup error the client retries.
- Store notifications spend at most 5 s on store calls (they had no bound; an App Store notification could hold an instance for 30 s); past it the store gets a 503 and sends it again.
- `/verify` answers only statuses the SDK knows (`revoked`, `expired`, `forbidden` instead of ledger states it retried forever).
- `migrate.py` failed before restoring (`resume` missing). `backup.py`: restored databases give new ids to dropped integration events (they collided), rows of `player_profile` / `user_attribution` touched while the backup ran are kept once (the restore failed on a duplicate key), the restored database keeps its own admins (a copy to a database another identity owns locked its owner out), and `--dry-run` no longer prints secret values. Store product creation jobs nothing wakes (a restart, a restore) are started again by the worker after 10 minutes. `seed.py --export` keeps the products' catalog id, access levels and listing. The release zip has `bulk_setup.py`, `server/README.md` and the store registry `seed.py --init` reads.

### Security

- The price and currency a client reports are used only when believable (a three-letter currency with an exchange rate, at most $10,000 and within 20× of the catalog price); revenue sums saturate. A client could write any revenue (and any currency) before. Google promo-code and rewarded purchases count as 0.
- The build-wide limit of `/verify` and `/restore` is spent per store call, after the request was checked (`STORE_CALLS`, 600 a minute): junk requests could use it up and block every purchase of a build. A `/restore` with the same purchase twice looks it up once. `/attributes` and `/paywall/event` have a ceiling per build too. A player is remembered (`player_profile`) only by a request that reaches the store.
- Report ranges with years outside 1900..9999 are refused (the day arithmetic could overflow and loop over billions of days).
- Admins: a build cannot be named `default` or like a developer account (and an account not like a build), which let an admin limited to some apps write shared secrets; such an admin can no longer move a build to an account other apps use. `public_base_url` and the App Store notification setup need the Secrets capability (the URL carries the notification secret). The delivery webhook URL must be a public https address.
- Player tokens must carry `aud` (the app's game key): a token without it worked for every app sharing the secret.
- Manual grants are recorded within their app (`manual:<game_key>.<transaction_id>`): one app's server key could see whether another app used an id, or take it.
- Amazon notifications: the topic is checked before the signing certificate is fetched, an unpinned build keeps the first topic's confirmation and the setup check warns when a second topic sends signed messages (any AWS account can), and rejected notifications raise the alert like Google's and Apple's.
- Admin page: the token is kept for the tab only (no "Remember on this device"): every database of a SpacetimeDB host shares the page's address, so another database's page could read a token in localStorage.
- Dependency updates. In the module: `bytes` 1.12 (RUSTSEC-2026-0007), `anyhow`, `rand`, `keccak`, `spin`, `chrono`. In the native tests: `time`, `zstd` and others (since SpacetimeDB 2.16.3 the tests no longer build the host: `openssl`, `rustls`, `h2` and `rkyv` left the lockfile). The admin page: `recharts` 3.11, `lucide-react`, `vite` 8.3.8.
- The Audit workflow checks what ships, the module's wasm dependencies, with `cargo deny` (`server/deny.toml`; two accepted advisories in RSA and elliptic-curve signing, with the reasons). The whole lockfile, mostly the SpacetimeDB host the tests run on, is still listed by `cargo audit` for reference.

## 0.9.0 - 2026-11-24

**In short:** Amplitude, Mixpanel and Meta Conversions API integrations; server keys for the game's backend (`/server/entitlements`, `/server/grant`, `/server/revoke`); RevenueCat import; refused integration events kept for a resend; `/entitlements` and `/restore` read what players own from memory; CI runs an end-to-end check on a real SpacetimeDB.

**Upgrade:** publish with `--delete-data` and keep the data with `backup.py` (see Breaking).

### Breaking

- Publish with `--delete-data`: the `purchase` table loses its `app_id`, `transaction_id` and `next_attempt_at_micros` indexes and gains `trial_conversion`, `after_first_year`, `offer_type`, `paused_until_ms` and `family_shared`. `/entitlements` gains `paused`, and every state `family_shared`; game events gain the reason `paused`. `admin_select` still finds a purchase by `transaction_id` (through the ledger id).

### Added

- Integrations: Amplitude (HTTP V2 API, `amplitude_api_key`), Mixpanel (Import API, service account `mixpanel_service_account`) and the Meta Conversions API for app events (`meta_access_token`). Amplitude and Mixpanel get `purser_<kind>` events with signed revenue for the billing user id on every platform; Meta gets `Purchase`, `Subscribe` and `StartTrial` from mobile builds, matched by `meta_anon_id` or the advertising id. New attribution keys `amplitude_device_id` and `meta_anon_id`.
- Server keys for the game's backend: `/server/entitlements` (read a player's customer info), `/server/grant` (give a product without a store purchase, idempotent by `transaction_id`) and `/server/revoke`, with `Authorization: Bearer psk_…`. Keys belong to an app, have scopes and their own rate limit; the server keeps only their SHA-256; the admin page makes and revokes them (Delivery tab), and grants and revokes are audited as `server-key:<id>`.

- `server/import_revenuecat.py`: imports RevenueCat's transactions export (Scheduled Data Exports, CSV) into the ledger as history (docs/migrating-from-revenuecat.md). `admin_import_purchases` takes `family_shared`. CI runs the scripts' unit tests (`server/tests`).

- Integration events an integration refused or kept failing are kept for 30 days (`integration_dead`) and sent again with `admin_replay_integration_events`.
- `/healthz` reports the backlog: `pending_purchases`, `stuck_purchases`, `queued_integration_events`.
- `backup.py`: large tables are read in windows (no single `/sql` answer holds the ledger), the files are readable by their owner only, a restore fills columns a newer module added and drops removed ones, and `--resume` continues a stopped restore.
- CI runs `tools/e2e.py` against a real SpacetimeDB 2.16.1 (routes over HTTP, the admin page's gzip and ETag, server keys, backup → `--delete-data` publish → restore); a weekly `cargo audit` / `npm audit` workflow and Dependabot (npm, GitHub Actions; Rust security updates only).
- docs/troubleshooting.md: every error code and what to do.

### Fixed

- The ledger worker no longer starves builds: it picked its batch from the 2000 oldest due rows, so a build with thousands of rows that keep failing took every run. Builds now take turns (at most 5 rows of a build, 25 in a run), read from an in-memory queue (`pending_purchase`), and an idle run reads no ledger row.
- `/restore` stops starting store checks after 15 seconds: the purchases it did not reach answer `503` in `results` (restore again) instead of holding the request for minutes.
- Requests without a player id (a paywall shown before sign-in) no longer share one player's rate limit: they get a bucket of the build sized for 50 players.
- The release archive `seed.example.zip` lacked `backup.py` (which `migrate.py` imports), `setup_google.py` and `mcp_server.py`.

### Changed

- `/entitlements`, `/restore` and the player profile read the purchases a player owns now (`owned_purchase`, in memory) instead of everything the player ever bought.
- Alerts, the setup check and the Overview read the worker's queue instead of every pending ledger row.
- Google Play subscription pause: a paused subscription is revoked in the game with reason `paused` (integration event `pause`, not churn), `/entitlements` lists it under `paused` with `resumes_at_ms`, the worker looks at it again when it should resume, and a resumed one is granted again (event `resume`).
- Apple Family Sharing: a shared purchase gives access (`family_shared` in `/entitlements`) and counts as no revenue.
- The store's offer wins over the client's: Apple `offerIdentifier` and `offerType` (`offer_type`: `intro`, `promo`, `code`, `winback`), Google offer or base plan id.
- Apple `REFUND_REVERSED` grants the purchase again (reason `reinstated`) and returns its revenue; a subscription period that ended meanwhile only gets its revenue back. The same applies to a won Stripe dispute.
- Xsolla partial refunds take the refunded amount out of revenue (they were ignored).
- `admin_reindex_ledger` (owner) rebuilds the two derived tables from the ledger; `backup.py restore` runs it, and the worker continues an unfinished rebuild.
- `/entitlements`, `/paywall`, `/paywall/event` and `/attributes` are one transaction each (the rate limit is checked in the route's own transaction); `/attributes` writes the player row only when something changed.
- A subscription's trial-conversion and paid-year facts are written with its ledger row (`trial_conversion`, `after_first_year`), so renewals, refunds and integration events no longer re-read the subscription's history. Integration events are not built for builds without integrations.
- Admin reads: the purchase list reads at most 20 000 ledger rows per call (its `next` cursor goes on from there), A/B results outside a test read the game's builds only, active-subscription counts read the owned purchases, `admin_select` reads a table without an index on the column once for all values. Retention, Steam order pruning and player erasure go through indexes.
- The admin page is embedded gzipped and served with `Content-Encoding: gzip`, an `ETag` and `Cache-Control: no-cache` (a repeated visit is a `304`): about 450 KB on the wire instead of 1.6 MB. The page uses the Latin subset of its font only, and the owner's reads of many ids are one `/sql` query per 50 ids. The wasm is stripped of its name section (5.2 MB → 3.5 MB).

## 0.8.1 - 2026-11-20

**In short:** SpacetimeDB 2.16.1 and tiered storage: ledger history and daily aggregates may leave memory.

**Upgrade:** in place, no `--delete-data`.

### Changed

- Needs SpacetimeDB 2.16.1 or newer (the module is built with 2.16.1; the Docker setup uses `v2.16.1`). Publish in place: no `--delete-data`.
- Tables say where their rows may live (tiered storage): the purchase log, admin audit and daily revenue aggregates may leave memory, purchases, player profiles, attribution ids and Steam orders stay at least on disk, everything else stays in memory, also after SpacetimeDB 3.0 changes the default.

## 0.8.0 - 2026-11-16

**In short:** Access levels in `/entitlements`; subscription states (grace period, billing issue, auto-renew off, upgrades) followed and re-checked by the worker; player tokens and rate limits on client routes; player data export and erasure; `backup.py`.

**Upgrade:** publish with `--delete-data` and update the Unity package together with the server (see Breaking).

### Breaking

Publish this version with `--delete-data` and update the Unity package together with the server. `server/backup.py` is new in this version: from here on it keeps a database's data across releases that need `--delete-data` (docs/self-hosting.md, Upgrading).

- Publish with `--delete-data`: the `purchase` table gains `grace_until_ms`, `billing_issue`, `auto_renew_off`, `renew_product_id`, `replaced_by` and `refunded_micros`.
- Game events have two new reasons: `revoke` with `replaced` (another subscription replaced this one) and `grant` with `reinstated` (a won dispute). A subscription's `expires_at_ms` includes the store's grace period. Consumables are deduplicated by `(transaction_id, event, reason)`.
- Stripe webhook endpoints need `charge.dispute.closed` (**Create webhook in Stripe** adds it; the setup check reports it missing).
- `/entitlements` (and the `entitlements` of `/restore`) answers access levels and the state of each subscription: `{"access": {level: state}, "subscriptions": {product: state}, "non_consumables", ...}` with `expires_at_ms`, `will_renew`, `in_grace`, `billing_issue`, `trial`, `store`, `renews_to` per item, instead of `{"subscriptions": {product: expiry}}`. The Unity package of this version reads it.
- The `/verify` answer has no `token` field any more (it was unused). `/verify` takes an optional `offer_id`, stored on the purchase.
- Client routes are rate limited (`429` + `Retry-After`), and `/attributes` refuses personal keys (`email`, `phone`, `name`, ...) unless the build uses player tokens.
- `product` gains `access`, `game_app` gains `client_auth`.

### Added

- Access levels: a product lists what it unlocks (`premium`, `no_ads`; Products tab, `access` in `admin_upsert_products`); `/entitlements` answers them with the subscription behind each.
- Subscription changes for the integrations (webhook and Cloud Storage export): `cancel` (auto-renew off), `uncancel`, `billing_issue`, `billing_recovered`, `product_change` (with `previous_product_id`).
- Admin page: the purchase list pages past its first 500 rows (**Load more**), filters by kind and by subscription state (active, grace period, payment failed, auto-renew off) and exports CSV; `admin_list_purchases` takes `kind`, `store`, `subscription` and the `next` cursor of its answer.
- Revenue: ARPPU of the period and LTV per payer after 1, 3, 6 and 12 months (`arppu`, `ltv`).
- docs/openapi.yaml describes every route (Amazon, Steam, Stripe, Xsolla, checkout), player tokens, `401` / `429`; a test keeps it in step with the routes and the crate version. CI runs clippy (`-D warnings`) and the admin page lint.
- Player data: **Export data** and **Erase** on the player page (`admin_export_player`, `admin_erase_player`: profile, attributes and attribution ids deleted, purchases kept under an anonymous id), **Move to another player** for an owned purchase (`admin_transfer_purchase`), and a transfer policy per app for restores on another player id (`admin_set_transfer_policy`: always, at most once per N days, never; at most N moves per purchase).
- `server/backup.py`: backs a database up to JSON files through the owner's `/sql` and restores them into a freshly published one, so a release that needs `--delete-data` keeps its data (docs/self-hosting.md, Upgrading). `migrate.py` copies a whole database to another server with it (it copied only the ledger).
- `/healthz` reports the ledger worker: `503 {"status": "worker_stopped"}` when it has not run for 5 minutes, `starting` before its first run; the Overview shows a stopped worker with a button to restart it.
- Revenue: subscriptions that will not renew, are in a grace period or have a payment issue (`auto_renew_off_now`, `in_grace_now`, `billing_issue_now`; Active subscriptions on the Revenue page).
- Client security (app Delivery tab): player tokens signed by the game backend (`client_auth = signed`, `client_auth_secret`), and signed `/entitlements` / `/restore` answers (`response_signing_key`, Ed25519, `X-Purser-Signature`; `admin_response_public_key`). The setup check reports both.

### Fixed

- Subscription upgrades no longer leave the old subscription active: a Google purchase that replaces another (`linkedPurchaseToken`), an App Store upgrade within a subscription group (`isUpgraded`) and a Stripe plan change end the replaced subscription (`revoke` with reason `replaced`, no churn in revenue or integrations).
- App Store subscriptions are looked up with Get All Subscription Statuses: an old `transactionId` from the client finds the latest period, and a billing grace period keeps access instead of ending it.
- Google Play: a grace period keeps access (re-checked daily), an account hold ends the subscription with a billing issue, `SUBSCRIPTION_REVOKED` is a refund instead of an expiry.
- Google Play and App Store subscriptions are re-checked by the worker when their access ends, so a lost notification no longer leaves a renewal ungranted.
- Stripe: partial refunds count in revenue (the purchase stays), a won dispute grants the purchase again, a plan change switches the product, `cancel_at_period_end` is recorded.
- Admin page: fields of two-column dialogs line up at the top when one of them has a hint or a longer label.

## 0.7.0 - 2026-11-15

**In short:** Compatibility code removed (one `app_id` in every request, no Adapty-era delivery format); alert routing by channel; admins limited to some apps; one-click store setup; a price per build; an admin page for many apps.

**Upgrade:** publish with `--delete-data` and update the Unity package together with the server (see Breaking).

### Breaking

Purser has no production users yet, so compatibility code is removed instead of kept. Publish this version with `--delete-data` and update the Unity package together with the server.

- Client requests name the build `app_id` everywhere: `/verify/*` and `/offers/apple/sign` no longer take `bundle_id` (the value is the same build id), and the promotional offer answer carries `app_id`. Every `#[serde(alias)]` is gone: `/verify/*` takes `order_id` and `store_user_id` only, `/verify/stripe` `app_id` and `session_id`, the paywall and attribution routes `app_id` and `placement`.
- The `legacy` delivery format (Adapty-era `server_fulfill_purchase` / `adapty_webhook_event` reducers) and the `args_format` column are removed: game reducers take one `BillingEvent`.
- `admin_add_admin` is removed (use `admin_upsert_admin`).
- The released-SDK fixtures (`sdk-requests/<version>.json`) are replaced by one contract, `sdk-requests/current.json`, of what the current Unity SDK sends.
- Upgrade-only code is gone: `#[default]` column attributes, the revenue version gate (aggregates are rebuilt after imports and on request only), the unused `fx_day.fetched_at_micros`, the platform-default store for build rows without one, and optional fields of integration events queued by older versions.
- The admin page and the scripts no longer handle older modules (no `app_profile`, missing columns) or the pre-0.2.0 Unity config format; `seed.py --init` prints the current Unity config (it printed the old format).

### Added

- Alert routing: several channels per kind, each with a name and optional app and rule filters (server-wide alerts go to channels without an app filter); a flood cap of 10 messages per 10 minutes per channel, the rest summed up in one message; a rejected store key alerts once per developer account. Channels are keyed by `id` (`admin_delete_alert_channel(id)`, `admin_test_alert(id)`) and keep their secret under `alert-{id}`.
- Admins limited to some apps: an admin's **Apps** (Admins page, `game_keys` in `admin_upsert_admin`) restricts every read and action to those apps and their builds' secrets; server-wide pages (Server, Developer accounts, Alerts, Admins, Audit log, Logs) are for admins of every app. The `admin` table gains `game_keys`.
- One-click store setup on the app's Setup tab, once the store's key is stored (store keys themselves can only be created in the stores' consoles):
  - **Set in App Store Connect** (`admin_setup_apple_notifications`): the App Store Server Notifications URLs, production and sandbox, version 2, through the App Store Connect API (Team key). The setup check compares them with this server's (`apple_notification_url`).
  - **Create webhook in Stripe** (`admin_setup_stripe_webhook`): the build's webhook endpoint with every event Purser handles, its signing secret stored as `stripe_webhook_secret`; an existing endpoint gets the missing events. The setup check reports the endpoint (`stripe_webhook_endpoint`).
  - **Set up with Google Cloud** (`admin_setup_google`): with a one-time access token (`gcloud auth print-access-token`) the server enables the APIs, creates the service account and its key (stored, never shown), the RTDN topic with Google Play's publisher grant, a `google_rtdn_secret` and a push subscription per build. The token is not stored; steps already done are skipped. Inviting the service account in Play Console and naming the topic there stay manual (no API).
- `server/setup_google.py`: the Google Cloud setup (`admin_setup_google`) from the terminal, with the access token of your own `gcloud` login (`--dry-run`, `--new-key`, `--rotate-rtdn-secret`).
- Each build can have its own product price (the App Store often sells higher): the product dialog has a price for all builds and an optional price per build; Create in store uses each build's price. `admin_upsert_products` checks prices (not negative) and currencies (3 letters, normalized to upper case).
- `admin_select(query_json)` replaces `admin_read` for admins who are not the owner: one call for many values (`"where": {"column", "equals": [..]}`), only the asked columns, looked up through the tables' indexes.
- `admin_apps_summary`: one small row per build for the Apps page instead of three whole tables; `admin_dismiss_alerts` dismisses several open problems at once.
- Admin page for many apps: a searchable app picker (Purchases filter, Manual grant, Entitlements, Revenue), revenue by app with names, paging and CSV, paged Apps cards, the secrets list with search and paging, the audit log by period, open alert problems with an app filter and "Dismiss all", a command menu that stays fast with hundreds of apps, and the app list refreshed when the window gets focus.

### Changed

- Revenue rebuilds can cover some builds only (`admin_rebuild_revenue(app_ids_json)`); a purchase import rebuilds the imported builds only, the others keep counting live.
- Retention: once a day the worker deletes player profiles, attribution ids of players without an active subscription and paywall view counts older than `retention_days` (setting, default 730), and expired cached tokens. The ledger and revenue are never deleted. Deleting a build also deletes its players, attribution ids and open alerts.
- The Create in store preview checks the stores for at most 20 s; builds it did not reach come back as `pending` and the dialog checks them on request.
- **Breaking: publish with `--delete-data`.** `product.default_price_micros` is now `price_micros` (the build's price; also in `admin_upsert_products`, `seed.py` products and the MCP server), and the module gains tables and indexes. Nobody runs Purser in production yet, so the schema was changed instead of keeping old columns.
- The Overview reads ledger counts from the new `purchase_count` table (kept by every ledger write) instead of counting the ledger, and shows apps and builds.
- Revenue reports for one app or game read only its builds, through new `(app_id, day)` indexes of the daily tables and an `(app_id, created_at)` index of the ledger; the purchase list filtered by app uses `(app_id, updated_at)`.
- The worker serves builds fairly: at most 5 rows of one build per run, a build whose call ran into the timeout waits for the next run, and purchases use at most 25 s of the 40 s run so subscription re-checks and Steam keep their turn. Steam refund reports are polled oldest first, up to 10 builds per run.
- Changing a secret drops only the tokens built from it (a Google key: that scope's OAuth token; an App Store key: its JWTs); other secrets and the cached SNS certificates stay.
- Deleting a build also deletes its products, integrations, checks, health and Steam rows (the ledger and revenue stay).

## 0.6.0 - 2026-11-12

**In short:** Security hardening: App Store notifications verified up to Apple's root certificate, SNS replays and foreign topics refused, Steam auth tickets checked, no secrets in logged URLs, a strict CSP for the admin page, request body limits; outbound work bounded by time.

**Upgrade:** not recorded (the changelog says it from 0.7.0 on).

### Security

- App Store notifications must be signed by Apple: the `signedPayload` JWS is verified (ES256, its `x5c` chain up to Apple Root CA - G3, which ships with the module, and Apple's marker extensions). Before, a build without `apple_notification_secret` accepted anything; the secret is now an optional extra check.
- Amazon SNS messages older than 6 hours are refused (replays), and a build can pin the SNS topic its notifications must come from (new `game_app.sns_topic_arn`, "SNS topic" on the Delivery tab; the setup check shows the topic last seen). Before, any AWS account could subscribe its own topic and replace the confirmation token.
- `/checkout/steam` checks the player's Web API auth ticket when the client sends one (`ticket`: hex of `GetAuthTicketForWebApi("purser")`, verified with `ISteamUserAuth/AuthenticateUserTicket`) and requires it when the build sets `require_ticket` (new `steam_build.require_ticket`, via `admin_set_steam_build`). Before, any client could start an order for any SteamID.
- Errors of outbound requests never contain the query string: GA4 `api_secret` and AppMetrica `post_api_key` could reach logs, `integration_health`, the setup check and alert messages on a timeout.
- Storing or deleting an alert channel's secret needs the secrets capability (Admin), not Configure (Editor).
- A Google RTDN refund only revokes purchases of the package that sent it.
- Google consume / acknowledge: the purchase state Google reports decides whether it is done; the error text only when the state cannot be read.
- Webhook integrations and alert channels accept only https URLs of public host names (no user info, IP address or local name). Xsolla `return_url` follows the Stripe rules (https; http only to localhost on sandbox builds).
- Request bodies are limited to 256 KiB; query parameters are percent-decoded.
- `admin_delete_credential` drops cached access tokens like `admin_set_credential`; `admin_grant_manual` validates the user and transaction ids and needs an enabled build.
- Google account binding compares user ids exactly (Apple tokens stay case-insensitive); a Google purchase without `purchaseState` grants nothing; path segments `.` / `..` are refused.
- The admin page is served with a CSP that allows only its own inline script (by hash, `admin/csp.txt` written by the build) instead of `'unsafe-inline'`; the demo build carries the same policy in a meta tag.
- Admin page: secret fields are masked, the setup wizard no longer overwrites the delivery token or webhook secret of a shared developer account, the sign-in token is kept after network errors, and CSV exports neutralize formula-like cells.
- Scripts: `seed.py --init` reads keys without echo and writes `credentials.json` with mode 0600 (now gitignored); `stdb.py` sends the token only over https or to localhost and drops it on cross-host redirects; `migrate.py` takes `PURSER_FROM_TOKEN` for a source server on another host; the MCP server answers malformed requests with errors instead of exiting.
- CI and release: checkouts no longer keep the token, the release builds without write access and publishes in a separate job, third-party actions are pinned by commit, and the personal-names check reads its pattern from the `PRIVATE_NAMES_RE` repository variable.

### Changed

- Outbound work is limited by time instead of by counts sized for the old 500 ms cap: a client request starts store and delivery calls for at most 5 s (`ctx::REQUEST_BUDGET_SECS`) and leaves the rest to the worker; a worker run starts calls for at most 40 s (`ctx::WORKER_BUDGET_SECS`). A slow store can no longer hold a run for minutes.
- New error code `[ERR_ALERT_SECRET_MISSING]` when an alert channel is enabled without its secret (was `[ERR_BAD_ALERT]`).
- Internal cleanup: shared HTTP plumbing in the module (`web.rs`), one implementation of percent-encoding, Basic auth and constant-time comparison (`purser_core::encoding`), amounts (`purser_core::money`, with overflow checks), dates, UUIDs and X.509 / DER (`purser_core::x509`); `Purchase::new`; dead code and stale comments removed.

## 0.5.0 - 2026-11-11

**In short:** Store listings of products (title, description, subscription period) and one catalog id per product across stores.

**Upgrade:** not recorded (the changelog says it from 0.7.0 on).

- Products keep an optional store listing: title, description, and for subscriptions the billing period and the App Store subscription group (new `product` columns `title`, `description`, `period`, `apple_group`).
  - Edited in the product dialog; Create in store starts from it and saves what it used.
  - The store catalog import fills the period, Download JSON / From JSON carry the fields, and the Products table shows "/ month" next to a subscription's price.
  - `admin_upsert_products` takes the fields optionally: a field left out keeps its value, so older callers (`seed.py`, scripts) do not erase them.
- The Unity config carries a subscription's period (`period`), both ways.
- One product id across stores: a product row's new `catalog_id` is the app's own id of the product, while `product_id` stays the store's id (Stripe Price ids, reverse-domain App Store ids). Empty means the same as the store id, so existing data keeps working.
  - Paywalls list catalog ids; `/paywall` answers each build with its store id (`{id, store_id}`).
  - `/entitlements` is keyed by catalog id; webhook events get `catalog_product_id` (the `v1` reducer argument is unchanged).
  - The Products tab shows one row per product with each build's store id, and the product dialog edits the store ids per build. The Unity config import and export map the config's `id` / `storeIds` to them; Create in store keeps the picked id as the catalog id of a Stripe Price.

## 0.4.0 - 2026-11-11

**In short:** Admin roles (Owner, Admin, Editor, Support, Viewer) and an audit log; products created in Google Play, the App Store, Stripe and Xsolla from the Products tab.

**Upgrade:** not recorded (the changelog says it from 0.7.0 on).

- Admin roles: Owner, Admin, Editor, Support, Viewer. Every admin reducer and procedure checks the caller's role.
  - On the Admins page you add a coworker with a name and a role and generate a token for them, shown once. Admins can also be renamed, given another role, or removed. Only the owner manages admins with the Admin role.
  - Admins who are not the database owner can now use the admin page: it reads through the new `admin_read` procedure, which never returns key values, instead of `/sql`.
  - The page hides what a role cannot use.
  - New `admin_upsert_admin` and `admin_me`.
  - `admin_add_admin` now needs the owner.
  - New `admin` columns: `role`, `name`, `added_by`, `added_at_micros`. Existing admins keep the Admin role.
- Audit log: every admin change is recorded in `admin_audit` (who, what, target; secret values never) and shown in Settings → Audit log. Rows are kept 180 days.
- Products tab: the buttons are grouped into Import, Export and Sync menus. New: Export → Download JSON.

- Create in store: the Products tab creates products and subscriptions in Google Play, the App Store, Stripe and Xsolla. You set the title, description, price and period; the store converts the price to the other countries, and the result is shown before anything is created. Each product runs as a background job (`store_create_job`, procedures `admin_store_create_preview`, `admin_store_create`, `admin_dismiss_store_job`) that retries transient failures. A product the store already has is skipped, and a created one is added to the build's products. New registry field `product_create`.
- Outbound requests get an explicit 10 s timeout. The 500 ms limit noted in the docs was outdated: SpacetimeDB 2.14 allows up to 180 s.

- Compatibility test: `server/spacetimedb/sdk-requests/` keeps the request bodies every released Unity SDK sends (0.1.0, 0.2.0, 0.3.0); the module tests check the server still accepts all of them and replay the purchase flow, so a change that would break shipped game builds fails CI.

## 0.3.0 - 2026-11-10

**In short:** Player profiles; integrations send gross revenue or proceeds; the Unity config copied and imported with prices; display names of apps.

**Upgrade:** not recorded (the changelog says it from 0.7.0 on).

- Player profile in the admin page: per build, when the server first and last heard from the player, the device the client reported (model, OS, app and SDK version, the optional `client` object of `/verify`, `/restore`, `/entitlements`, `/paywall`), the custom attributes the game set (new `POST /attributes`) and the billing country of the newest purchase. New table `player_profile`; `last_seen` is rewritten at most once an hour. The release workflow checks `PurserInfo.Version` too.

- Integrations choose how revenue is sent, like Adapty: **Gross revenue**, **Proceeds after store commission** or **Proceeds after store commission and taxes** (`revenue`: `gross`, `proceeds`, `net` in the settings of GA4, AppsFlyer, Adjust, Tenjin and AppMetrica). The commission comes from the Store fee settings (per app, lowered after a subscription's first paid year) and is fixed when the event is queued; the tax is estimated from the buyer's billing country with the standard VAT / GST rate (`purser_core::tax`). The webhook and the Cloud Storage export carry all three amounts (`price_micros`, `proceeds_micros`, `net_micros`) with `country` and `commission_percent`.

- **Copy Unity config** on an app's Products tab copies its builds and products (with default prices) for the Unity inspector without running the new app wizard; Unity previews the changes and merges them (add and update, or match the admin panel).

- Unity config import and export carry prices: a pasted Unity config's fallback prices become the default prices of products that have none on the server (the server's price wins), and the wizard's Unity config includes the default prices. The Unity package fills `StoreProduct` from them where the store shows no price, and its inspector opens the admin page.

- Apps can have a display name (the pencil next to an app's name in the admin page): shown in the header, the sidebar, the apps list, the command menu, revenue and player pages. The app key (`game_key`) stays as it is. New table `app_profile`, reducer `admin_set_app_name`; `seed.py` loads and exports `app_names.json`; the MCP `list_apps` tool returns the name.

## 0.2.0 - 2026-11-10

**In short:** The Unity config is keyed by store, so a game can have several builds of one platform, and it goes both ways between the admin page and the Unity inspector.

**Upgrade:** not recorded (the changelog says it from 0.7.0 on).

- Unity package: the config is keyed by store (`builds`, per-product `storeIds`), so one game can have several web builds (Stripe and Xsolla); **Copy config for admin panel** in the inspector; fixes for purchases without a product id, Amazon receipts the server rejected, web purchases without attribution and paywall, hanging purchases and game handler exceptions. Breaking for the package API: see `unity/com.yevhenii.purser/CHANGELOG.md`.
- Admin page: the Unity config goes both ways. **Paste from Unity** on the first step of the new app wizard fills in the builds (merged by store and app id) and the products from the JSON the Unity config inspector copies; **Import from Unity** on an app's Products tab compares the pasted products with the app's (new, changed, same), saves them to every build with the store's own product id and keeps existing prices, and lists builds the app does not have instead of creating them. The config is keyed by store (`builds: [{store, appId}]`, `products: [{id, type, storeIds}]`); the wizard's Unity config now lists every build (Steam and web included) and per-store product ids. Configs in the old format (`androidAppId`, ...) are refused with a hint to copy them again from Unity.

## 0.1.0 - 2026-11-10

**In short:** First public release: Google Play, App Store, Amazon Appstore, Steam, Stripe and Xsolla; the ledger with retries; the admin page with the setup check; revenue in USD; paywalls and A/B tests; alerts; GA4, AppsFlyer, Adjust, Tenjin, AppMetrica, webhook and Cloud Storage integrations; the MCP server and the admin page demo.

**Upgrade:** a first install; databases of earlier builds need a publish with `--delete-data`.

- Catalog import from the App Store: "Import from App Store" on the Products tab and in the new app wizard lists the app's in-app purchases (with the real consumable / non-consumable kind) and subscriptions (with their period) through the App Store Connect API, next to the existing Google Play import. Needs an App Store Connect API Team key (new optional account secrets `apple_connect_key_id`, `apple_connect_private_key_p8`; the issuer id is shared). An app with several importable builds gets a button for each. Importing a product the store lists without a price keeps its configured price.
- App Store refund requests: when a player asks Apple for a refund (`CONSUMPTION_REQUEST`), the server answers within the 12 hours Apple gives with whether the purchase was delivered and used, and optionally the outcome it recommends (decline for delivered purchases, a full refund when the delivery failed, prorated for subscriptions). Per build: `game_app.apple_refund_mode` (`off`, `inform`, `prefer`), set on the app's Delivery tab. Only for players who consented in the game (`attribution.refund_data_consent`, `SetRefundDataConsent` in the Unity package). Answers are queued in `apple_consumption_outbox`, retried until the deadline and listed in the purchase history; the setup check shows the mode.
- Integration health: for every build and integration the module keeps the last sent event, the last failure (retried or dropped, with the error) and the last event skipped because the client did not send the device id the integration needs (`integration_health`). The Integrations tab shows it under each build, and the setup check reports failures and missing device ids instead of only checking the settings.
- Fixed: the setup check reported the keys of GA4, Tenjin, Adjust, AppMetrica, the webhook integration and Cloud Storage as missing even when they were set; it now reads the key of every integration kind.
- `seed.py`: new optional files `paywalls.json`, `placements.json`, `alerts.json` (channels and rules) and `settings.json` (public address, store fee); `--export DIR` writes a database's configuration in the seed format (keys of the secrets only, never their values); `--init` is a guided first setup that writes the seed files, generates the notification secrets, uploads them, offers the Google Play catalog import, runs the setup check and prints the store console URLs and the Unity `BillingConfig` JSON. `seed.py` now calls the admin reducers over HTTP like the other scripts, so `PURSER_TOKEN` works for it too.
- MCP server (`server/mcp_server.py`, Python standard library only): Claude Code, Claude Desktop or any MCP client can read apps, the overview, revenue, players, purchases, setup checks, integration health, paywall results and logs through the admin procedures; `--allow-writes` adds manual grants, revokes and requeues. No free-form SQL, no secrets. See docs/mcp.md. `stdb.py` has raising variants of its HTTP helpers (`StdbError`) and takes the token from `PURSER_TOKEN` when set.
- Admin panel demo: a read-only build of the admin page with made-up apps, a year of purchases, subscriptions, integrations and a paywall test, no server and no sign-in (`npm run build:demo`; published with the docs at `/demo/`). Its data comes from `tools/demo_snapshot.py`. README screenshots (light and dark) are taken from it.
- Admin page: the sidebar shows the billing module version (from `/healthz`) next to the title.
- Revenue tree on the Revenue page and an app's Revenue tab: paywall views, trials, purchases, new subscriptions, renewals and expirations, one-time and subscription revenue, gross, refunds and net revenue as linked cards with the change against the previous period and the ratios between them (conversion per view, trial → paid, average purchase, renewal rate, churn, shares of gross, refund rate). `admin_revenue_stats` with `{"summary": true}` also returns `by_product` (with the product kind), `subscriptions` from the daily snapshots and `paywall_views`.
- **Schema cleanup (needs a clean publish of existing databases, `spacetime publish --delete-data`):** the GA4 settings on `game_app` (`ga4_firebase_app_id`, `ga4_api_secret`, `ga4_send_sandbox`) and the old `analytics_schedule` queue are gone (GA4 is a regular integration); Google RTDN and App Store notification health moved from `app_health` to `store_notify_health`, like every other store (`app_health` keeps the `/verify` times); `purchase.analytics_sent` is now `purchase.was_granted` (also in `admin_import_purchases`); the one-off migrations for these are removed. `/verify` no longer lists the ignored `is_sub` field, and the setup check report has only `urls.notify` (no `rtdn` / `apple`).
- Admin page: the Apps list has a Cards / Table switch (remembered in the browser); the table sorts by name, setup check, revenue, products and integrations, with bundle ids and platforms as optional columns.
- Admin page: the app's Keys tab no longer offers the shared `default` scope for builds that have a developer account, so a key set from one app cannot silently replace the key of other apps; the default is set on the Server page.
- Admin page: the app's Integrations tab shows three cards per row; each build has a status (enabled, disabled, key missing, not connected), the card header sums them up, and builds an integration does not apply to (Steam / web for device-id integrations) are one line instead of a row each.
- Admin page: purchases, the player's purchases, revenue by product / country / Apple Ads campaign, monthly subscriptions, paywall variants and recent alerts are sortable tables with pages, resizable columns and a Columns menu (more purchase columns: created, price, country, transaction). Built on the ReUI data grid (MIT).
- Admin page reads less: the Overview takes its counters from one procedure (`admin_overview`, one pass over the ledger instead of a `COUNT(*)` per status) and its revenue from the summary report; the Purchases list (`admin_list_purchases`) applies the app and status filters on the server before the limit, so an app's purchase list is no longer incomplete when other apps had more recent purchases. Pages share one `game_app` load, tabs read their rows by indexed key, paywall results load on request, the revenue report is reused for 30 seconds, and setup checks of several builds run in parallel. "Check now" no longer asks Apple for a test notification: that is a separate button.
- Faster purchases: a Google consumable `/verify` takes 4 database transactions instead of 16 (3 writes instead of 6); `/restore` reads the build, products and store credentials once; notifications and the small client routes read in one transaction. Setup health and attribution are no longer rewritten when nothing changed. The App Store Server API is asked in a known purchase's own environment first.
- Fixed: a fresh `/verify` could answer `pending` when the worker picked the new row up first (rows are now written already taken by the request); a repeated `/verify` did not save the `app_instance_id` of a purchase recorded without one.
- Revenue rebuild in batches: `admin_rebuild_revenue` only starts it, a scheduled step counts 2,500 purchases per transaction once a second (about two minutes for 200k purchases, other calls wait at most one step; live purchases keep being counted once), and `admin_revenue_stats` returns `"rebuilding": true` until it is done. After `admin_import_purchases` the rebuild waits until imports have stopped for 5 minutes instead of running after every batch.
- `admin_revenue_stats` with `{"summary": true}`: totals, the daily series and per-app numbers from the daily aggregates only, without reading the ledger (for overview pages). The full report reads only the purchases its range needs (cohorts, Apple Ads campaigns, trials).
- Lighter worker: an idle run is two short transactions; the large revenue steps run last; a failed FX history download is retried hourly; the "notifications silent" rule is checked hourly; Steam refund reports of builds without sales are polled less often (up to hourly).
- The same delivery error repeated for a purchase is one history row with a repeat count (`purchase_log`); denied / failed Steam orders are deleted after 30 days.
- Fixed: "store notifications silent" alerts for Amazon, Stripe and Xsolla builds looked at Google RTDN; Steam builds (no notifications) are no longer alerted.
- Steam microtransactions: `POST /checkout/steam` (GetUserInfo + InitTxn with the server's publisher key) and `/verify/steam` (FinalizeTxn + QueryTxn); Steam-billed subscription agreements re-checked with GetUserAgreementInfo; refunds and chargebacks from GetReport polling; sandbox interface per build; per-currency item prices (`admin_set_steam_build`, `admin_upsert_steam_items`, `seed.py` `steam.json`); setup check. New secret `steam_publisher_key`.
- Stripe (web): `POST /checkout/stripe` (Checkout Session for a catalog Price), `POST /verify/stripe` (confirm a session after the redirect), signed webhooks at `/notify/stripe?app=` (payments, renewals, subscription ends, refunds, disputes; idempotent); secrets `stripe_secret_key` / `stripe_webhook_secret`; setup check for the key mode and the catalog Prices.
- Xsolla (web): `POST /checkout/xsolla` (Pay Station token for a catalog item), `POST /checkout/xsolla/status`, signed webhooks at `/notify/xsolla?app=` (user validation, payments once per transaction, refunds, subscription cancellations); secrets `xsolla_project_id`, `xsolla_api_key`, `xsolla_webhook_secret`; setup check for the API key and catalog SKUs.
- Stores registry (`purser_core::registry`): a build is one store (`game_app.store`, empty = the platform's default); routes `/verify/<store>` and `/notify/<store>`; the setup check, the admin page (any number of builds per app) and the integrations read the registry.
- Amazon Appstore: Receipt Verification Service (`/verify/amazon`, `amazon_shared_secret`), Real-Time Notifications over SNS with signature verification and the confirmation token in the setup check, subscription re-checks by the worker.
- Paywalls, remote config and A/B tests: placements serve an ordered product list and JSON remote config (`POST /paywall`); tests assign players deterministically by weight; views via `POST /paywall/event`; `/verify` accepts `placement` / `variant_id` / `test_id` / `paywall_id`; results with conversion, USD revenue, ARPU per view and probability to be best; app tab **Paywalls**. See docs/paywalls.md.
- App Store promotional offers: `POST /offers/apple/sign` signs offers (classic signature and the V2 JWS) with the build's In-App Purchase key, bound to the player's `appAccountToken`. See docs/apple-offers.md.
- Revenue: billing country of every purchase and a By country breakdown; estimated proceeds after the store fee (`store_commission_*` settings, Revenue → Store fee); free trials, trial → paid conversion, renewal rate, monthly churn; payer cohorts; revenue by Apple Ads campaign; CSV export of the new tables. Free-trial periods are recorded with price 0 and no longer counted as revenue. Existing databases rebuild the aggregates once.
- Alerts: Telegram, Slack, Discord or signed-webhook messages when deliveries keep failing, store keys are rejected, an integration event is dropped, store notifications go silent or are rejected, or exchange rates stop updating; throttled per rule and app, with "resolved" messages. Settings → Alerts.
- Player profile (`#player/<user_id>`): builds, spending, entitlements, purchase timeline, attribution and delivery problems of one player; found by user id or transaction id (Purchases, Ctrl+K). `admin_revoke_purchase` revokes a purchase from support (the game gets `revoke` with reason `admin`; not a refund).
- Docker Compose setup (`deploy/docker`): SpacetimeDB, module publishing, optional Caddy with automatic HTTPS. Documentation site (MkDocs Material, GitHub Pages) and `docs/openapi.yaml`.
- Integrations: Adjust (S2S events), AppMetrica (Post API revenue), Google Cloud Storage export (one JSON file per event, ready for BigQuery). Apple Ads attribution is collected by the Unity SDK and travels with the events.
- Admin page with many apps: a filter and "N more…" in the sidebar, search and sorting on All apps, a Ctrl+K palette to jump to any app, tab or page. Long values in selects are cut with an ellipsis instead of overlapping the next field.
- Developer account per build, picked from a list (with "New account…") on the Delivery tab and in the wizard, which can put the iOS build on another account; warnings when store keys sit in `default` while several accounts exist.
- The admin page is organized by app: an app page with Setup, Products, Delivery, Integrations, Keys, Purchases and Revenue tabs; shared keys under Settings → Developer accounts, hosts and raw secrets under Settings → Server.
- Integrations: Tenjin (S2S Purchase API) and a signed JSON webhook next to GA4 and AppsFlyer; GA4 is configured as an integration. The admin page shows an integrations catalog.
- New admin page built with React and shadcn/ui (`server/admin-ui`): sidebar navigation, light and dark themes, charts, the same features as before. It is still one self-contained `index.html` served by the module.
- SpacetimeDB 2.14.1.
- Admin panel: **Add a game** wizard, **Check setup** with fix hints (`admin_check_app`), Google Play product import (`admin_list_store_products`), copying products between apps, the public address setting, webhook ping.
- Revenue dashboard: daily aggregates kept with the ledger, active subscriptions and MRR, ECB exchange rates with manual overrides (`admin_revenue_stats`, `admin_rebuild_revenue`, `admin_refresh_fx`, `admin_set_fx_override`). Existing databases get their history on the first worker run.
- Google subscriptions report their price (`recurringPrice`), so renewals carry revenue.
- `seed.py --check` / `--check-only` / `--offline` / `--json`.
- `/healthz` returns the module version.
- Databases created in the dashboard before publishing: the admin page registers the owner and starts the worker (`admin_ensure_worker`).
- Unity: **Paste config from admin panel**, the default server URL is a placeholder that `Validate()` reports.
- Open source: MIT license, CI, release workflow with a prebuilt `purser.wasm`, docs.
