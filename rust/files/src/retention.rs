//! Expiring references, then claiming and deleting the objects nothing needs.

use crate::{Error, Files, ObjectStore, commit::lock_head, tx};
use sqlx::{PgConnection, PgPool};

/// Why a later slice keeps a revision's bytes past retention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The base of an open sync gap.
    OpenGap,
    /// A link's common base.
    CommonBase,
    PendingDelivery,
}

impl Hold {
    fn as_str(self) -> &'static str {
        match self {
            Self::OpenGap => "open_gap",
            Self::CommonBase => "common_base",
            Self::PendingDelivery => "pending_delivery",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Collected {
    pub claimed: usize,
    pub deleted: usize,
    /// Claims whose deletion failed. The next run retries them.
    pub failed: usize,
}

// `$1` is the file and `$2` the newest time a revision may still date from.
// Retention counts from when a revision stopped being a tip, which is when its
// first child appeared, so a long-lived head is not lost the moment it moves.
const ELIGIBLE: &str = "WITH RECURSIVE open(id, base) AS (
    SELECT tip, base FROM conflicts WHERE file_id=$1 AND resolved_by IS NULL
    UNION
    SELECT p.parent_id, o.base FROM open o
    JOIN revision_parents p ON p.revision_id=o.id WHERE o.id<>o.base
)
SELECT r.revision_id, r.object_key FROM object_refs r
JOIN revisions v ON v.id=r.revision_id
WHERE r.file_id=$1
AND r.revision_id<>(SELECT revision_id FROM file_heads WHERE file_id=$1)
AND r.revision_id NOT IN (SELECT id FROM open)
AND NOT EXISTS (SELECT FROM holds h WHERE h.revision_id=r.revision_id)
AND COALESCE((SELECT min(c.created_at) FROM revision_parents p
    JOIN revisions c ON c.id=p.revision_id WHERE p.parent_id=v.id), v.created_at)<=$2
ORDER BY r.object_key";

/// Unclaimed stages past their lease, and live objects unreferenced for the
/// whole backup period. `$1` is now, `$2` now less that period.
const CLAIMABLE: &str = "((state IN ('staged','verified') AND lease_until<=$1)
    OR (state='live' AND unreferenced_at<=$2))
    AND NOT EXISTS (SELECT FROM object_refs r WHERE r.object_key=objects.key)";

const BATCH: i64 = 100;

async fn backing_up(db: &mut PgConnection) -> Result<bool, Error> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM backups WHERE finished_at IS NULL)")
            .fetch_one(db)
            .await?,
    )
}

impl<S: ObjectStore> Files<S> {
    /// Remove the references retention allows, and log each. Returns the
    /// revisions expired.
    pub async fn expire(&self) -> Result<Vec<i64>, Error> {
        let Some(retention) = self.policy.retention_ms else {
            return Ok(Vec::new());
        };
        let before = self.clock.now_ms() - retention;
        let files = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT r.file_id FROM object_refs r JOIN revisions v ON v.id=r.revision_id
             WHERE v.created_at<=$1 ORDER BY r.file_id",
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        let mut expired = Vec::new();
        for file in files {
            expired.extend(tx::retry(|| self.expire_file(&file, before)).await?);
        }
        Ok(expired)
    }

    async fn expire_file(&self, file: &str, before: i64) -> Result<Vec<i64>, Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        lock_head(&mut db, file).await?;
        let eligible = sqlx::query_as::<_, (i64, String)>(ELIGIBLE)
            .bind(file)
            .bind(before)
            .fetch_all(&mut *db)
            .await?;
        let (revisions, keys): (Vec<i64>, Vec<String>) = eligible.into_iter().unzip();
        self.unreference(&mut db, &revisions, &keys).await?;
        db.commit().await?;
        Ok(revisions)
    }

    async fn unreference(
        &self,
        db: &mut PgConnection,
        revisions: &[i64],
        keys: &[String],
    ) -> Result<(), Error> {
        let now = self.clock.now_ms();
        sqlx::query("SELECT 1 FROM objects WHERE key=ANY($1) ORDER BY key FOR UPDATE")
            .bind(keys)
            .execute(&mut *db)
            .await?;
        sqlx::query("INSERT INTO expiries SELECT unnest($1::bigint[]), $2")
            .bind(revisions)
            .bind(now)
            .execute(&mut *db)
            .await?;
        sqlx::query("DELETE FROM object_refs WHERE revision_id=ANY($1)")
            .bind(revisions)
            .execute(&mut *db)
            .await?;
        sqlx::query(
            "UPDATE objects SET unreferenced_at=$2 WHERE key=ANY($1)
             AND NOT EXISTS (SELECT FROM object_refs r WHERE r.object_key=objects.key)",
        )
        .bind(keys)
        .bind(now)
        .execute(db)
        .await?;
        Ok(())
    }

    /// Claim what nothing can need, commit, then delete. Also retries claims
    /// left by a failed or interrupted run.
    pub async fn collect(&self) -> Result<Collected, Error> {
        let mut report = Collected {
            claimed: self.claim_objects().await?,
            ..Collected::default()
        };
        self.probe("claimed").await;
        let mut db = self.pool.begin().await?;
        tx::gate(&mut db).await?;
        if backing_up(&mut db).await? {
            return Ok(report);
        }
        db.commit().await?;
        let claims = sqlx::query_scalar::<_, String>(
            "SELECT key FROM objects WHERE state='claimed' ORDER BY key",
        )
        .fetch_all(&self.pool)
        .await?;
        for key in claims {
            if self.store.delete(&key).await.is_err() {
                report.failed += 1;
                continue;
            }
            self.probe("deleting").await;
            sqlx::query("UPDATE objects SET state='deleted' WHERE key=$1 AND state='claimed'")
                .bind(&key)
                .execute(&self.pool)
                .await?;
            report.deleted += 1;
        }
        Ok(report)
    }

    // Read committed: the second statement rechecks under the row locks, with
    // a snapshot no older than them.
    async fn claim_objects(&self) -> Result<usize, Error> {
        let mut db = self.pool.begin().await?;
        tx::gate(&mut db).await?;
        exclude_backups(&mut db).await?;
        if backing_up(&mut db).await? {
            return Ok(0);
        }
        let now = self.clock.now_ms();
        let keys = sqlx::query_scalar::<_, String>(&format!(
            "SELECT key FROM objects WHERE {CLAIMABLE} ORDER BY key
             FOR UPDATE SKIP LOCKED LIMIT $3"
        ))
        .bind(now)
        .bind(now - self.policy.backup_ms)
        .bind(BATCH)
        .fetch_all(&mut *db)
        .await?;
        let claimed = sqlx::query(&format!(
            "UPDATE objects SET state='claimed' WHERE key=ANY($3) AND {CLAIMABLE}"
        ))
        .bind(now)
        .bind(now - self.policy.backup_ms)
        .bind(keys)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(claimed.rows_affected() as usize)
    }

    /// Delete uploads that landed after their key was claimed.
    pub async fn sweep(&self) -> Result<usize, Error> {
        let stored = self.store.list("o/").await?;
        let mut db = self.pool.begin().await?;
        tx::gate(&mut db).await?;
        if backing_up(&mut db).await? {
            return Ok(0);
        }
        let late = sqlx::query_scalar::<_, String>(
            "SELECT key FROM objects WHERE key=ANY($1) AND state='deleted'",
        )
        .bind(stored)
        .fetch_all(&mut *db)
        .await?;
        db.commit().await?;
        for key in &late {
            self.store.delete(key).await?;
        }
        Ok(late.len())
    }

    /// Keep a revision's bytes until released. Fails if they are already gone.
    pub async fn hold(
        &self,
        file: &str,
        revision: i64,
        reason: Hold,
        holder: &str,
    ) -> Result<(), Error> {
        tx::retry(|| self.hold_once(file, revision, reason, holder)).await
    }

    async fn hold_once(
        &self,
        file: &str,
        revision: i64,
        reason: Hold,
        holder: &str,
    ) -> Result<(), Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        lock_head(&mut db, file).await?;
        sqlx::query("SELECT 1 FROM object_refs WHERE revision_id=$1 AND file_id=$2")
            .bind(revision)
            .bind(file)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(Error::Gone)?;
        sqlx::query("INSERT INTO holds VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(revision)
            .bind(reason.as_str())
            .bind(holder)
            .execute(&mut *db)
            .await?;
        db.commit().await?;
        Ok(())
    }

    pub async fn release(&self, revision: i64, reason: Hold, holder: &str) -> Result<(), Error> {
        sqlx::query("DELETE FROM holds WHERE revision_id=$1 AND reason=$2 AND holder=$3")
            .bind(revision)
            .bind(reason.as_str())
            .bind(holder)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Call before the database snapshot. No object is deleted until every
    /// backup has finished.
    pub async fn begin_backup(&self) -> Result<i64, Error> {
        begin(&self.pool, self.clock.now_ms()).await
    }

    pub async fn finish_backup(&self, backup: i64) -> Result<(), Error> {
        sqlx::query("UPDATE backups SET finished_at=$2 WHERE id=$1 AND finished_at IS NULL")
            .bind(backup)
            .bind(self.clock.now_ms())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// Claims and starting backups take turns. Read committed statements after
/// this see whatever the other side committed.
async fn exclude_backups(db: &mut PgConnection) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('aulora-files-claim'))")
        .execute(db)
        .await?;
    Ok(())
}

// Waits out a claim already in progress.
async fn begin(pool: &PgPool, now: i64) -> Result<i64, Error> {
    let mut db = pool.begin().await?;
    exclude_backups(&mut db).await?;
    let id = sqlx::query_scalar("INSERT INTO backups(started_at) VALUES ($1) RETURNING id")
        .bind(now)
        .fetch_one(&mut *db)
        .await?;
    db.commit().await?;
    Ok(id)
}
