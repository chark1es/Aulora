//! What nothing needs any more goes away: uploads that were given up, files that
//! nothing holds, and then their bytes, once no backup can need them.
use super::{
    places,
    storage::Storage,
    store,
    upload::{doom, remove},
};
use crate::{Cleanup, Ctx, Error, Job, Result, Run, State, operations, stored_id};
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use sqlx::{Connection, PgConnection};
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long an upload may pause, and a finished file may wait to be used.
const IDLE_MS: i64 = DAY_MS;
/// Longer than any request that stores a part.
const STAGED_MS: i64 = 60 * 60 * 1000;
const BATCH: i64 = 200;
/// After so many objects in a row that couldn't be deleted, the storage is away.
const GIVE_UP: usize = 5;

/// How long deleted bytes stay in the bucket. A backup of this server has its own copy
/// of every object, and the lock below keeps deletions away while it is made. So this is
/// only for operators who copy the database and the bucket by other means.
pub(crate) const GRACE_MS: i64 = 7 * DAY_MS;

/// Whoever deletes objects shares this lock, and a backup takes it alone. `None`
/// while one runs, and while a database that a restore replaced may still need the
/// objects. Dropping the connection lets go of it.
pub(crate) struct NoBackup(sqlx::postgres::PgConnection);

impl NoBackup {
    pub(crate) async fn hold(state: &State) -> Result<Option<Self>> {
        // A connection of its own, so that the lock can't stay with one of the pool.
        let options = state.pool().connect_options();
        let mut db = PgConnection::connect_with(&options).await?;
        let free: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_lock_shared(hashtextextended('aulora.backup', 0))",
        )
        .fetch_one(&mut db)
        .await?;
        let may = free && operations::may_delete_objects(state).await?;
        Ok(may.then_some(Self(db)))
    }

    pub(crate) async fn release(self) {
        // The server ends the session, and with it the lock, if this fails.
        let _ = self.0.close().await;
    }
}

/// After a restore, before any server runs: takes over the objects that this database
/// doesn't know, such as uploads from after the backup. Otherwise they would stay in the
/// bucket for good, and no quota would count them. Says how many there were.
pub(crate) async fn adopt(
    pool: &sqlx::PgPool,
    bucket: &[(String, i64)],
    now: i64,
) -> sqlx::Result<u64> {
    let ours = bucket.iter().filter(|(key, _)| {
        let name = key.strip_prefix("a/").unwrap_or_default();
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric())
    });
    let (keys, sizes): (Vec<&str>, Vec<i64>) =
        ours.map(|(key, size)| (key.as_str(), *size)).unzip();
    // Their size before sealing isn't known. It is a few bytes less.
    let adopted = sqlx::query(
        "INSERT INTO attachment_objects (key, record, size, state, changed_at)
         SELECT key, '', size, 'doomed', $3 FROM unnest($1::text[], $2::bigint[]) AS b(key, size)
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(&keys)
    .bind(&sizes)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(adopted.rows_affected())
}

#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "attachments.sweep";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(15 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        while forget(run).await? {}
        while give_up(run).await? {}
        let Some(lock) = NoBackup::hold(&run.state).await? else {
            return Ok(());
        };
        let done = delete(&run.state).await;
        lock.release().await;
        done
    }
}

/// Deletes attachments that nothing holds. Says whether there may be more.
async fn forget(run: &Run) -> Result<bool> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let released = places::released(ctx.db(), BATCH).await?;
    let released: Vec<&str> = released.iter().map(Id::as_str).collect();
    sqlx::query("UPDATE attachments SET idle_since = 0 WHERE id = ANY($1)")
        .bind(&released)
        .execute(ctx.db())
        .await?;
    // Somebody may be attaching one right now: that one is skipped, and used later.
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM attachments a WHERE idle_since <= $1
            AND NOT EXISTS (SELECT FROM attachment_uses u WHERE u.attachment_id = a.id)
         ORDER BY idle_since LIMIT $2 FOR UPDATE SKIP LOCKED",
    )
    .bind(now - IDLE_MS)
    .bind(BATCH)
    .fetch_all(ctx.db())
    .await?;
    let found = ids.into_iter().map(stored_id);
    let found = found.collect::<Result<Vec<Id>>>()?;
    let (mut unused, mut shown) = (Vec::new(), Vec::new());
    for row in store::find(ctx.db(), &found).await? {
        if places::shown(ctx.db(), &row.place, &row.id).await? {
            shown.push(row.id.to_string());
        } else {
            places::deleted(ctx.db(), &row.place, &row.id).await?;
            unused.push(row.id.to_string());
        }
    }
    // Asked again tomorrow, because nobody says when a card or profile lets go of it.
    sqlx::query("UPDATE attachments SET idle_since = $2 WHERE id = ANY($1)")
        .bind(&shown)
        .bind(now)
        .execute(ctx.db())
        .await?;
    remove(ctx.db(), &unused, now).await?;
    ctx.commit().await?;
    Ok(found.len() as i64 == BATCH)
}

/// Dooms objects whose request never came back to say that they are stored.
async fn give_up(run: &Run) -> Result<bool> {
    let mut ctx = run.begin().await?;
    let now = ctx.now;
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM attachment_objects WHERE state = 'staged' AND changed_at <= $1
         ORDER BY changed_at LIMIT $2 FOR UPDATE SKIP LOCKED",
    )
    .bind(now - STAGED_MS)
    .bind(BATCH)
    .fetch_all(ctx.db())
    .await?;
    doom(ctx.db(), &keys, now).await?;
    ctx.commit().await?;
    Ok(keys.len() as i64 == BATCH)
}

/// Deletes doomed objects from the bucket, and then their rows. The key is gone with
/// the row, and is never made again.
async fn delete(state: &State) -> Result<()> {
    let Ok(storage) = Storage::of(state) else {
        return Ok(());
    };
    let before = state.now() - GRACE_MS;
    let mut after = String::new();
    let mut in_a_row = 0;
    loop {
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT key FROM attachment_objects WHERE state = 'doomed' AND changed_at <= $1
                AND key > $2 ORDER BY key LIMIT $3",
        )
        .bind(before)
        .bind(&after)
        .bind(BATCH)
        .fetch_all(state.pool())
        .await?;
        let Some(last) = keys.last() else {
            return Ok(());
        };
        after.clone_from(last);
        for key in keys {
            // One that fails stays doomed for the next time, and the others still go. If
            // nothing works, the storage is away.
            if let Err(e) = storage.delete(&key).await {
                in_a_row += 1;
                if in_a_row == GIVE_UP {
                    return Err(Error::from(e));
                }
                continue;
            }
            in_a_row = 0;
            sqlx::query("DELETE FROM attachment_objects WHERE key = $1 AND state = 'doomed'")
                .bind(&key)
                .execute(state.pool())
                .await?;
        }
    }
}

/// With an account go its uploads that nothing holds. What it shared stays, as in 1.x.
pub(super) struct Uploads;

impl Cleanup for Uploads {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        sqlx::query(
            "UPDATE attachments a SET idle_since = 0 WHERE uploader = $1
                AND NOT EXISTS (SELECT FROM attachment_uses u WHERE u.attachment_id = a.id)",
        )
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        Ok(())
    }
}
