//! Claiming and deleting the objects nothing needs, and backups, which stop it.

use crate::{Error, Files, ObjectStore, tx};
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Transaction};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Collected {
    pub claimed: usize,
    pub deleted: usize,
    /// Claims whose deletion failed. The next run retries them.
    pub failed: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// Late uploads deleted again.
    pub deleted: usize,
    /// Keys that are not ours, left as they are.
    pub foreign: Vec<String>,
    /// Keys of our shape that no row knows, such as an upload that reached the
    /// bucket after a restore had listed it. Reported and left: a restored
    /// database that nobody marked would make needed objects look like this.
    pub unknown: Vec<String>,
}

/// Ended and unclaimed stages, and live objects unreferenced for the whole
/// backup period. `$1` is now, `$2` now less that period.
const CLAIMABLE: &str = "(state='void'
    OR (state IN ('staged','verified') AND lease_until<=$1)
    OR (state='live' AND unreferenced_at<=$2))
    AND NOT EXISTS (SELECT FROM file_object_refs r WHERE r.object_key=file_objects.key)";

const BATCH: i64 = 100;

/// Whether this key has the shape of one we made.
pub(crate) fn ours(key: &str) -> bool {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    key.strip_prefix("o/")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(hex))
}

/// Claims, deletions and starting backups take turns. Read committed
/// statements after this see whatever the other side committed.
async fn exclude_backups(db: &mut PgConnection) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('aulora-files-claim'))")
        .execute(db)
        .await?;
    Ok(())
}

async fn backing_up(db: &mut PgConnection) -> Result<bool, Error> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM file_backups WHERE finished_at IS NULL)")
            .fetch_one(db)
            .await?,
    )
}

enum Deletion {
    Done,
    Failed,
    /// Another collector got there, or a backup has started.
    Skipped,
}

impl<S: ObjectStore> Files<S> {
    /// The gate, then the backup lock: the order every taker uses.
    async fn exclusive(&self) -> Result<Transaction<'static, Postgres>, Error> {
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        exclude_backups(&mut db).await?;
        Ok(db)
    }

    /// Claim what nothing can need, commit, then delete. Also retries claims
    /// left by a failed or interrupted run.
    pub async fn collect(&self) -> Result<Collected, Error> {
        let mut report = Collected {
            claimed: self.claim_objects().await?,
            ..Collected::default()
        };
        self.probe("claimed").await;
        let claims = sqlx::query_scalar::<_, String>(
            "SELECT key FROM file_objects WHERE state='claimed' ORDER BY key",
        )
        .fetch_all(&self.pool)
        .await?;
        for key in claims {
            match self.delete_one(&key, "claimed").await? {
                Deletion::Done => report.deleted += 1,
                Deletion::Failed => report.failed += 1,
                Deletion::Skipped => {}
            }
        }
        Ok(report)
    }

    // Read committed: the second statement rechecks under the row locks, with
    // a snapshot no older than them.
    async fn claim_objects(&self) -> Result<usize, Error> {
        let mut db = self.exclusive().await?;
        if backing_up(&mut db).await? {
            return Ok(0);
        }
        let now = self.clock.now_ms();
        let keys = sqlx::query_scalar::<_, String>(AssertSqlSafe(format!(
            "SELECT key FROM file_objects WHERE {CLAIMABLE} ORDER BY key
             FOR UPDATE SKIP LOCKED LIMIT $3"
        )))
        .bind(now)
        .bind(now - self.policy.backup_ms)
        .bind(BATCH)
        .fetch_all(&mut *db)
        .await?;
        let claimed = sqlx::query(AssertSqlSafe(format!(
            "UPDATE file_objects SET state='claimed' WHERE key=ANY($3) AND {CLAIMABLE}"
        )))
        .bind(now)
        .bind(now - self.policy.backup_ms)
        .bind(keys)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(claimed.rows_affected() as usize)
    }

    /// Delete one object in `state`, holding the lock a backup needs to start.
    async fn delete_one(&self, key: &str, state: &str) -> Result<Deletion, Error> {
        let mut db = self.exclusive().await?;
        if backing_up(&mut db).await? {
            return Ok(Deletion::Skipped);
        }
        let due = sqlx::query("SELECT 1 FROM file_objects WHERE key=$1 AND state=$2 FOR UPDATE")
            .bind(key)
            .bind(state)
            .fetch_optional(&mut *db)
            .await?;
        if due.is_none() {
            return Ok(Deletion::Skipped);
        }
        if self.store.delete(key).await.is_err() {
            return Ok(Deletion::Failed);
        }
        self.probe("deleting").await;
        sqlx::query("UPDATE file_objects SET state='deleted' WHERE key=$1")
            .bind(key)
            .execute(&mut *db)
            .await?;
        db.commit().await?;
        Ok(Deletion::Done)
    }

    /// Delete uploads that landed after their key was claimed, and report keys
    /// that are not ours.
    pub async fn sweep(&self) -> Result<Swept, Error> {
        let stored = self.store.list("o/").await?;
        let (mut listed, foreign): (Vec<_>, Vec<_>) = stored.into_iter().partition(|k| ours(k));
        // An upload in progress is never unknown: its row is committed before
        // its PUT, rows are never deleted, and they are read after the listing.
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT key,state FROM file_objects WHERE key=ANY($1) ORDER BY key",
        )
        .bind(&listed)
        .fetch_all(&mut *db)
        .await?;
        db.commit().await?;
        self.probe("sweeping").await;
        let known: HashSet<&str> = rows.iter().map(|row| row.0.as_str()).collect();
        listed.retain(|key| !known.contains(key.as_str()));
        let mut swept = Swept {
            deleted: 0,
            foreign,
            unknown: listed,
        };
        let late = rows
            .iter()
            .filter(|row| row.1 == "deleted")
            .map(|row| &row.0);
        for key in late {
            match self.delete_one(key, "deleted").await? {
                Deletion::Done => swept.deleted += 1,
                Deletion::Failed => {
                    return Err(crate::StoreError::Failed("delete failed".into()).into());
                }
                Deletion::Skipped => {}
            }
        }
        Ok(swept)
    }

    /// Call before the database snapshot. Waits out a claim or a deletion in
    /// progress; nothing is deleted until every backup has finished.
    pub async fn begin_backup(&self) -> Result<i64, Error> {
        let mut db = self.exclusive().await?;
        let id =
            sqlx::query_scalar("INSERT INTO file_backups(started_at) VALUES ($1) RETURNING id")
                .bind(self.clock.now_ms())
                .fetch_one(&mut *db)
                .await?;
        self.probe("before_backup_commit").await;
        db.commit().await?;
        Ok(id)
    }

    pub async fn finish_backup(&self, backup: i64) -> Result<(), Error> {
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        sqlx::query("UPDATE file_backups SET finished_at=$2 WHERE id=$1 AND finished_at IS NULL")
            .bind(backup)
            .bind(self.clock.now_ms())
            .execute(&mut *db)
            .await?;
        db.commit().await?;
        Ok(())
    }
}
