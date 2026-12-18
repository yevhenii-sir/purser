//! Archive of old ledger rows in S3-compatible storage (docs/archive.md). Closed rows older than
//! the archive's age leave the database once a file holding them is stored; a shadow of each
//! keeps the transaction processed, so a replayed receipt grants nothing again.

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
