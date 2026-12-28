//! The databases that a restore replaced. The newest is the way back, and they
//! stay until the operator gives them up. All of them name objects in the same
//! bucket, so meanwhile nobody may delete an object that only an old one needs.
use crate::{Result, State};
use sqlx::PgExecutor;

/// What a restore replaced. The time follows, as in the name of a backup.
pub(super) const BEFORE: &str = "aulora_before_";
/// What a failed update left. Nobody has written into it, so it holds up
/// nothing, and `restore forget` removes it too.
pub(super) const FAILED: &str = "aulora_failed_";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Since when the oldest of them is kept, if there is one.
pub(crate) async fn replaced_since(db: impl PgExecutor<'_>) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT min((extract(epoch FROM to_timestamp(substr(datname, 15), 'YYYYMMDD\"T\"HH24MISS')
            ::timestamp AT TIME ZONE 'UTC') * 1000)::bigint)
         FROM pg_database WHERE datname ~ '^aulora_before_[0-9]{8}t[0-9]{6}z$'",
    )
    .fetch_one(db)
    .await
}

/// What that means, for operators and owners.
pub(crate) fn why_it_matters(since: i64, now: i64) -> String {
    let age = match (now - since).max(0) / DAY_MS {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        days => format!("{days} days ago"),
    };
    format!(
        "A restore replaced the database {age}, and the old one is still kept as the way back. \
         Until it is removed, files that people delete stay in the storage, also after 30 days. \
         On the server's machine, `auloractl restore --undo` goes back to it, and `auloractl \
         restore --forget` gives it up."
    )
}

/// Whether objects may be deleted from the bucket. Every cleanup has to ask,
/// whoever stored them. A held copy may even share the real server's bucket.
#[allow(dead_code)] // For `NoBackup::hold` of the attachments.
pub(crate) async fn may_delete_objects(state: &State) -> Result<bool> {
    if state.held().is_some() {
        return Ok(false);
    }
    // Any such name counts, also one that somebody made by hand.
    let sql = "SELECT NOT EXISTS (
        SELECT 1 FROM pg_database WHERE datname LIKE 'aulora\\_before\\_%')";
    Ok(sqlx::query_scalar(sql).fetch_one(state.pool()).await?)
}
