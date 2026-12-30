//! The databases that a restore replaced. The newest is the way back, and they
//! stay until the operator gives them up. All of them name objects in the same
//! bucket, so meanwhile nobody may delete an object that only an old one needs.
use super::store::hex;
use crate::{Result, State};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

/// What a restore replaced. The live database's name stands before it, and the
/// time follows, as in the name of a backup.
pub(super) const BEFORE: &str = "_before_";
/// What a failed update left. Nobody has written into it, so it holds up
/// nothing, and `restore forget` removes it too.
pub(super) const FAILED: &str = "_failed_";
/// What a restore works on until it takes the live database's place or goes away.
pub(super) const COPY: &str = "_restore_";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Postgres cuts longer names without a word, and then nobody finds them again.
const LONGEST: usize = 63;
/// As in the name of a backup.
const TIME: usize = 16;

/// How the databases beside the live one are called, before the time. A long name is cut here,
/// and a part of its digest keeps two that begin alike apart.
pub(super) fn beside(live: &str, what: &str) -> String {
    let room = LONGEST - TIME - what.len();
    if live.len() <= room {
        return format!("{live}{what}");
    }
    let digest = &hex(&Sha256::digest(live))[..8];
    let mut end = room - digest.len() - 1;
    while !live.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}_{digest}{what}", &live[..end])
}

/// What an exchange writes on the database that it keeps. A name and an owner say nothing about
/// who made a database, and somebody may keep one of their own under such a name.
pub(super) fn kept_mark(live: &str) -> String {
    format!("Aulora has replaced this database of {live}, and keeps it until somebody gives it up.")
}

pub(super) async fn comment_on(admin: &PgPool, database: &str) -> sqlx::Result<Option<String>> {
    let text: Option<Option<String>> = sqlx::query_scalar(
        "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
    )
    .bind(database)
    .fetch_optional(admin)
    .await?;
    Ok(text.flatten())
}

/// The same for the database of this connection.
async fn beside_this(db: &mut PgConnection, what: &str) -> sqlx::Result<String> {
    let live: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(db)
        .await?;
    Ok(beside(&live, what))
}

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

/// Everything beside this connection's database that has the name of one that was put aside,
/// whoever made it: each may need an older key.
pub(super) async fn put_aside(pool: &PgPool) -> sqlx::Result<Vec<String>> {
    let mut names = Vec::new();
    for what in [BEFORE, FAILED] {
        let prefix = beside_this(&mut *pool.acquire().await?, what).await?;
        names.extend(set_aside(pool, &prefix, None).await?);
    }
    Ok(names)
}

/// Since when the oldest of them is kept, if there is one.
pub(crate) async fn replaced_since(db: &mut PgConnection) -> sqlx::Result<Option<i64>> {
    let before = beside_this(db, BEFORE).await?;
    sqlx::query_scalar(
        "SELECT min((extract(epoch FROM to_timestamp(stamp, 'YYYYMMDD\"T\"HH24MISS')
            ::timestamp AT TIME ZONE 'UTC') * 1000)::bigint)
         FROM (SELECT substr(datname::text, length($1::text) + 1) AS stamp FROM pg_database
            WHERE starts_with(datname::text, $1::text)) kept
         WHERE stamp ~ '^[0-9]{8}t[0-9]{6}z$'",
    )
    .bind(before)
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
    let before = beside_this(db, BEFORE).await?;
    // Any such name counts, also one that somebody made by hand.
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_database WHERE starts_with(datname::text, $1::text))
            OR EXISTS (SELECT FROM installation WHERE held_since IS NOT NULL)",
    )
    .bind(before)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_is_longer_than_postgres_keeps_it() {
        let time = "20261228t030000z";
        assert_eq!(beside("aulora", BEFORE), "aulora_before_");
        for what in [BEFORE, FAILED, COPY] {
            for live in 1..=LONGEST {
                for letter in ["a", "é", "語"] {
                    let live = letter.repeat(live.div_ceil(letter.len()));
                    let name = beside(&live, what) + time;
                    assert!(name.len() <= LONGEST, "{name}");
                    assert!(name.ends_with(&format!("{what}{time}")), "{name}");
                }
            }
        }
        // As it was called before, for as long as that fits.
        let fits = "a".repeat(LONGEST - TIME - COPY.len());
        assert_eq!(beside(&fits, COPY), format!("{fits}{COPY}"));
        // Two that begin alike never meet.
        let (one, two) = (format!("{fits}one"), format!("{fits}two"));
        assert_ne!(beside(&one, COPY), beside(&two, COPY));
    }
}
