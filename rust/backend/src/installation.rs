//! Which installation a database belongs to, and whether it may act outside.
use crate::Settings;
use sqlx::{PgConnection, PgPool, migrate::Migration};
use std::collections::BTreeMap;

/// The database's migrations next to the server's.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Schema {
    Current,
    /// This many are still to run.
    Behind(usize),
    /// A newer server ran this one.
    Ahead(i64),
    /// The same number with other contents.
    Changed(i64),
}

pub(crate) fn compare(known: &[(i64, &[u8])], ran: &BTreeMap<i64, Vec<u8>>) -> Schema {
    if let Some(version) = ran
        .keys()
        .rev()
        .find(|version| !known.iter().any(|(ours, _)| ours == *version))
    {
        return Schema::Ahead(*version);
    }
    let changed = known.iter().find(|(version, checksum)| {
        ran.get(version)
            .is_some_and(|ran| ran.as_slice() != *checksum)
    });
    if let Some((version, _)) = changed {
        return Schema::Changed(*version);
    }
    match known.len() - ran.len() {
        0 => Schema::Current,
        missing => Schema::Behind(missing),
    }
}

pub(crate) async fn schema(pool: &PgPool, known: &[Migration]) -> anyhow::Result<Schema> {
    let exists: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(pool)
        .await?;
    let ran: Vec<(i64, Vec<u8>)> = if exists {
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations WHERE success")
            .fetch_all(pool)
            .await?
    } else {
        Vec::new()
    };
    let known: Vec<(i64, &[u8])> = known
        .iter()
        .map(|step| (step.version, step.checksum.as_ref()))
        .collect();
    Ok(compare(&known, &ran.into_iter().collect()))
}

/// Tells databases of different versions apart. Each migration that ran is in it with its contents,
/// because the highest number stays the same if a version brings one with a lower number.
pub(crate) async fn fingerprint(db: &mut PgConnection) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "SELECT encode(sha256(convert_to(coalesce(string_agg(
                version || ':' || encode(checksum, 'hex'), ',' ORDER BY version), ''), 'UTF8')), 'hex')
         FROM _sqlx_migrations WHERE success",
    )
    .fetch_one(db)
    .await
}

/// Why this server must not send anything, if it is a copy. A database that
/// moved to another address counts as one, however it got there.
pub(crate) async fn held(pool: &PgPool, settings: &Settings) -> anyhow::Result<Option<String>> {
    let now = settings.clock.now();
    sqlx::query("UPDATE installation SET origin = $1 WHERE origin IS NULL")
        .bind(&settings.origin)
        .execute(pool)
        .await?;
    sqlx::query(
        "UPDATE installation SET held_since = $2, held_reason = 'it belongs to ' || origin
         WHERE held_since IS NULL AND origin <> $1",
    )
    .bind(&settings.origin)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(
        sqlx::query_scalar::<_, Option<String>>("SELECT held_reason FROM installation")
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

/// The operator checked the copy and wants it to act as the real server. It
/// takes effect with the next start.
pub(crate) async fn go_live(pool: &PgPool, origin: &str) -> anyhow::Result<bool> {
    let done = sqlx::query(
        "UPDATE installation SET origin = $1, held_since = NULL, held_reason = NULL
         WHERE held_since IS NOT NULL",
    )
    .bind(origin)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Since when this version has to prove itself after an update, if it does.
pub(crate) async fn trial_since(pool: &PgPool) -> anyhow::Result<Option<i64>> {
    let since = sqlx::query_scalar("SELECT trial_since FROM installation");
    Ok(since.fetch_one(pool).await?)
}

/// Begins a trial, or with `None` accepts the version. A server on trial notices
/// it within a second.
pub(crate) async fn set_trial(pool: &PgPool, since: Option<i64>) -> anyhow::Result<()> {
    sqlx::query("UPDATE installation SET trial_since = $1")
        .bind(since)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Schema, compare};

    #[test]
    fn only_the_same_migrations_are_current() {
        let known: [(i64, &[u8]); 2] = [(1, b"a"), (5, b"b")];
        let ran = |list: &[(i64, &[u8])]| {
            compare(
                &known,
                &list.iter().map(|(v, c)| (*v, c.to_vec())).collect(),
            )
        };
        assert_eq!(ran(&[(1, b"a"), (5, b"b")]), Schema::Current);
        assert_eq!(ran(&[(1, b"a")]), Schema::Behind(1));
        assert_eq!(ran(&[]), Schema::Behind(2));
        assert_eq!(ran(&[(1, b"a"), (5, b"b"), (7, b"c")]), Schema::Ahead(7));
        // A gap below is behind, and a foreign number between ours is ahead.
        assert_eq!(ran(&[(5, b"b")]), Schema::Behind(1));
        assert_eq!(ran(&[(1, b"a"), (3, b"x")]), Schema::Ahead(3));
        assert_eq!(ran(&[(1, b"a"), (5, b"x")]), Schema::Changed(5));
    }
}
