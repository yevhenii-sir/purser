# Archive of old purchases

A Purser database keeps every purchase it ever recorded. Over the years of a large game that is most of what the database holds, and on a hosted SpacetimeDB the space is what you pay for. The archive moves purchases nothing can happen to any more into S3-compatible storage (AWS S3, Cloudflare R2, Backblaze B2, MinIO, ...) and takes them out of the database.

It is off until you turn it on. The database does the work itself, in the background: nothing has to run on your machine.

## Turning it on

1. Create a bucket. Keep it private.
2. Create an access key that may only put objects into that bucket (`s3:PutObject` on `arn:aws:s3:::<bucket>/*` in AWS; an R2 API token with "Object Read & Write" on the bucket). The archive never reads, lists or deletes objects.
3. Admin page → **Server** → **Archive**: the endpoint (`https://s3.<region>.amazonaws.com`, `https://<account id>.r2.cloudflarestorage.com`, your MinIO's address), the region (`auto` for R2), the bucket, a folder in it, and after how many days a purchase is archived (180 to 3650, default 400). Paste the key as `ACCESS_KEY_ID:SECRET_ACCESS_KEY` and save it.
4. **Test** stores a small object (`<folder>/test/<time>.jsonl`) and shows the storage's answer.
5. Turn **Archive old purchases** on and save.

From then on the worker writes one file a minute while there are purchases old enough. Turned on for a database with years of history, it works through the backlog at up to 250 purchases a minute (about 360,000 a day). Each step takes the database's time for only one batch, so purchases are not held up meanwhile.

The key is the secret `archive_s3_access_key` in the `default` scope (also settable with `seed.py` or `admin_set_credential`). The settings are saved by `admin_set_archive` (a JSON document with the fields above: `enabled`, `endpoint`, `region`, `bucket`, `prefix`, `after_days`).

## What is archived

A purchase is archived when it has not changed for `after_days` and nothing can happen to it any more, apart from a late refund:

- consumables that were completed, refunded or rejected;
- earlier periods of a subscription (renewals) whose access ended before the cutoff, apart from the rows below.

Never archived:

- non-consumables (a restore has to find them);
- the newest row of every subscription, and its first row and first paid row (the trial and the commission after the first paid year are counted from them);
- anything a player owns, the worker still has work for, or that waits for a fix of the setup.

With a purchase go its history (`purchase_log`) and its finished store order (Steam, Telegram Stars, Yandex Pay). Players' data, the wallet and promo codes are not archived; player data has its own retention (Server → Worker → Keep player data).

Why 400 days by default: stores report refunds long after a purchase (Google voided purchases, App Store refund notifications). A purchase archived before its refund arrives keeps its revenue, see [Late refunds](#late-refunds).

## What stays in the database

- **Revenue.** The daily totals are not touched, so the Revenue page and the Overview show the same numbers as before. The archive's boundary (Server → Archive: "archived before ...") is the first day whose purchases are all still in the database. A revenue rebuild recounts only the days from the boundary on and keeps the days before it as they are; while one runs, the archive waits.
- **The counters** of the Overview (purchases by status) keep counting archived purchases.
- **A shadow of every archived transaction** (`archived_purchase`: the id, the hashed owner, the final status; about 100 bytes instead of 1-1.5 KB). A receipt sent again is answered as it was before: the same player gets the purchase's final status and nothing is granted again, another player gets `[ERR_TX_CLAIMED]`. Manual grants and imports treat it as an existing transaction.

What reads purchases themselves says how far back that goes: the Purchases list, the ledger part of the full revenue report (payers, cohorts, LTV) and paywall test results leave archived purchases out, and say so with the boundary.

History older than the boundary cannot be imported any more (`[ERR_BEFORE_ARCHIVE]`): import from RevenueCat or another server before you turn the archive on.

## Late refunds

A store event about an archived purchase (a refund, an expiration), or about an archived period of a subscription, is counted (Server → Archive: "store events about archived purchases") and logged, but not applied: the revenue of those days stays as it was, the game is not told, and the subscription's other periods are not touched. With the default 400 days this is rare.

## The files

`<folder>/dt=<day archived>/<time>-<number>.jsonl`, one line per purchase:

```json
{
  "archived_at_ms": 1833200000000,
  "purchase": { "id": "google:GPA.1111-2222-3333-44444", "store": "google", "app_id": "google:com.example.mygame",
                "product_id": "gems", "kind": "consumable", "status": "completed", "user_id": "erased:151e56acf6e975470b5a370a1ebbc6f7",
                "price_micros": 990000, "currency": "USD", "country": "DE", "created_at_micros": 1790000000000000, "...": "..." },
  "log": [ { "event": "verified", "at_micros": 1790000000000000 }, { "event": "counted_refund", "at_micros": 1790400000000000, "details": "990000 1" } ],
  "orders": [ { "table": "steam_order", "...": "..." } ]
}
```

- **No player ids.** `user_id` and `previous_user_id` are written as `erased:<hash>`, the same id erasing a player's data gives them (`sha256(user_id)`, its first 32 hex digits). Store account ids (Amazon, Meta and Telegram user ids, Steam ids) are hashed the same way, and device ids are left out. Erasing a player later needs no change to the archive. The player page shows a player's **archive id**: search the archive for it.
- **Logs** keep their details only for money events (`counted_refund`, `counted_expiration`, `counted_reinstate`, `partial_refund`, `price_change`, `refund_requested`, `renewal_info`). The others keep their name and time.
- **Duplicates.** A file is written before its purchases leave the database. If the database could not finish after the upload (or the upload timed out but was stored), the next file holds the same purchases again. Keep the newest line per `purchase.id` by `purchase.updated_at_micros`.

## Reading the archive

DuckDB reads it straight from the bucket:

```sql
INSTALL httpfs; LOAD httpfs;
CREATE SECRET (TYPE s3, KEY_ID '<key>', SECRET '<secret>', REGION 'us-east-1');

-- One row per purchase, duplicates removed.
CREATE VIEW archived AS
SELECT purchase.*, log
FROM read_json_auto('s3://<bucket>/<folder>/dt=*/*.jsonl')
QUALIFY row_number() OVER (PARTITION BY purchase.id ORDER BY purchase.updated_at_micros DESC) = 1;

-- Revenue by month and currency.
SELECT strftime(to_timestamp(created_at_micros / 1e6), '%Y-%m') AS month, currency, sum(price_micros) / 1e6 AS gross
FROM archived WHERE was_granted AND environment = 'production' GROUP BY ALL ORDER BY month;

-- A player's archived purchases (the archive id from the player page).
SELECT id, product_id, status, created_at_micros FROM archived WHERE user_id = 'erased:151e56acf6e975470b5a370a1ebbc6f7';
```

Athena and BigQuery read the same files as an external table over `<folder>/dt=*/` (JSON lines, partitioned by `dt`).

## When something goes wrong

- A failed upload deletes nothing. It is tried again after a minute, then waiting longer each time (up to 6 hours).
- An upload the storage refuses (HTTP 400, 401, 403, 404, or no key) stops the archive and raises the **Archive uploads fail** alert. Fix the settings or the key: saving either starts it again.
- `/metrics` reports `purser_archived_purchases_total` and `purser_archive_last_ok_timestamp_seconds`.
- While the database is [moving to another server](moving-servers.md), the archive waits.
