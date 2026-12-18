# Versions and upgrades

What a release promises, how often releases come out, and how far each store has been tried. Read it before you depend on Purser, and before each upgrade.

## Status

Purser is **before 1.0** and has **not run a live game yet**.

- Every store is covered by the module's tests against recorded store answers.
- CI runs an end-to-end check of the built module on a real SpacetimeDB server.
- But no store has handled real purchases through Purser so far.

!!! warning
    Try it with test purchases before your players depend on it. Keep a backup (`server/backup.py`) of anything you cannot lose.

| Store | Automated tests | Sandbox purchases | Live purchases |
|---|---|---|---|
| Google Play | yes | not yet | not yet |
| App Store | yes | not yet | not yet |
| Amazon Appstore | yes | not yet | not yet |
| Huawei AppGallery | yes | not yet | not yet |
| Samsung Galaxy Store | yes | not yet | not yet |
| Meta Quest (Horizon Store) | yes | not yet | not yet |
| Steam | yes | not yet | not yet |
| Stripe | yes | not yet | not yet |
| Xsolla | yes | not yet | not yet |
| Telegram Stars | yes | not yet | not yet |

- **Sandbox purchases**: test purchases of a real build in the store's test environment (license testers, the App Store sandbox, test cards). They go from the client to the reward in the game, refunds and renewals included.
- **Live purchases**: a released game's players paying real money.

A store moves on once that has worked end to end. The changelog says when.

## Before 1.0

- **A minor release** (`0.x.0`) may change tables in a way SpacetimeDB cannot migrate by itself. It then carries a **migration from the release before it**, which SpacetimeDB runs in the same transaction as the publish, so it still publishes in place. Its notes say **Upgrade: in place, with a migration from 0.x**.
- **A database several releases behind** upgrades through every release in between, in order, with one command: `upgrade.py` (or `publish.sh` with Docker). A release's migration matches the release before it only, so no release is skipped.
- **`--delete-data`** is only for databases on releases older than 0.15.0, where in-place upgrades start: back up, publish, restore with `backup.py`.
- **A patch release** (`0.x.y`) always publishes in place.
- **The Unity package and the SDKs of other engines** ship with the server: update them together. A client of another minor version may send fields the server no longer reads.
- **1.0** comes when Google Play and the App Store have handled the live purchases of a released game for at least a month without a lost purchase.

## From 1.0

- **Every release publishes in place: never `--delete-data`.** Schema changes add tables and columns (with defaults). Something removed is first deprecated in a release of its own.
- **The server accepts the requests of the previous minor version's Unity package and SDKs.** So the server can be upgraded first, and the game's next build can follow.
- **Breaking changes** wait for a major version (`2.0`), with a migration guide.

## How often

- **Minor releases** come at most **once a week**, the week's work together.
- **Fixes** come as patch releases when needed, security fixes right away.
- **Every release** has a section in [CHANGELOG.md](https://github.com/yevhenii-sir/purser/blob/main/CHANGELOG.md). It starts with:
    - **In short**: two or three lines on what changed;
    - **Upgrade**: in place, in place with a migration from the previous release, or (for databases before 0.15.0) `--delete-data` and how to keep the data;
    - then the details.

    That section, with the Unity package's, is the GitHub release's notes.

## Upgrading

1. Read the **Upgrade** lines of the releases since yours ([releases](https://github.com/yevhenii-sir/purser/releases)).
2. See the steps without changing anything: `python upgrade.py --database <your-billing-db> --dry-run` from `server/` ([self-hosting](self-hosting.md#upgrading)).
3. Upgrade: `python upgrade.py --database <your-billing-db>`. It backs the database up, then publishes every release after yours, in order, each checked before it is published. With Docker, `./publish.sh` does the same.
4. Update the Unity package (or the SDK) to the same version in the game's next build.

A database on a release older than 0.15.0: back up, publish with `--delete-data`, restore (`backup.py backup` / `restore`, the same section).
