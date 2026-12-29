//! The databases that a restore replaced. The newest is the way back, and they
//! stay until the operator gives them up. All of them name objects in the same
//! bucket, so meanwhile nobody may delete an object that only an old one needs.
use crate::{Result, State};
use sqlx::{PgConnection, PgExecutor, PgPool};

/// What a restore replaced. The live database's name stands before it, and the
/// time follows, as in the name of a backup.
pub(super) const BEFORE: &str = "_before_";
/// What a failed update left. Nobody has written into it, so it holds up
/// nothing, and `restore forget` removes it too.
pub(super) const FAILED: &str = "_failed_";
/// What a restore works on until it takes the live database's place or goes away.
pub(super) const COPY: &str = "_restore_";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The databases with this at the start of their names and then a time as in the name of a
/// backup, the oldest first. With a role, only what belongs to it.
pub(super) async fn set_aside(
    admin: &PgPool,
    prefix: &str,
    owner: Option<&str>,
) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT datname::text FROM pg_database
         WHERE starts_with(datname::text, $1::text)
            AND substr(datname::text, length($1::text) + 1) ~ '^[0-9]{8}t[0-9]{6}z$'
            AND ($2::text IS NULL OR pg_get_userbyid(datdba)::text = $2::text)
         ORDER BY datname::text COLLATE \"C\"",
    )
    .bind(prefix)
    .bind(owner)
    .fetch_all(admin)
    .await
}

/// Since when the oldest of them is kept, if there is one.
pub(crate) async fn replaced_since(db: impl PgExecutor<'_>) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT min((extract(epoch FROM to_timestamp(stamp, 'YYYYMMDD\"T\"HH24MISS')
            ::timestamp AT TIME ZONE 'UTC') * 1000)::bigint)
         FROM (SELECT substr(datname::text, length(current_database()::text || '_before_') + 1)
                AS stamp FROM pg_database
            WHERE starts_with(datname::text, current_database()::text || '_before_')) kept
         WHERE stamp ~ '^[0-9]{8}t[0-9]{6}z$'",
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

/// Whether deleted objects stay in the bucket for now: a replaced database may
/// need them, or this one is a held copy.
pub(crate) async fn objects_stay(db: &mut PgConnection) -> sqlx::Result<bool> {
    // Any such name counts, also one that somebody made by hand.
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_database
                WHERE starts_with(datname::text, current_database()::text || '_before_'))
            OR EXISTS (SELECT FROM installation WHERE held_since IS NOT NULL)",
    )
    .fetch_one(db)
    .await
}

/// Whether objects may be deleted from the bucket. Every cleanup has to ask,
/// whoever stored them. A held copy may even share the real server's bucket.
pub(crate) async fn may_delete_objects(state: &State) -> Result<bool> {
    if state.held().is_some() {
        return Ok(false);
    }
    let mut db = state.pool().acquire().await?;
    Ok(!objects_stay(&mut db).await?)
}
