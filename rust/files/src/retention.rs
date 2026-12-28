//! Expiring references, and the holds that stop it.

use crate::{Error, Files, ObjectStore, log::lock_head, restore::why_gone, tx};
use sqlx::PgConnection;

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

/// Take the file's head lock, for a caller that must have it before rows of its
/// own (position 4 of the lock order) and holds something only then.
pub async fn lock_file(db: &mut PgConnection, file: &str) -> Result<(), Error> {
    lock_head(db, file).await.map(drop)
}

/// Hold a revision's bytes inside a transaction that already shares the gate.
/// Takes the file's head lock, as every change to holds does.
pub async fn hold_in(
    db: &mut PgConnection,
    file: &str,
    revision: i64,
    reason: Hold,
    holder: &str,
) -> Result<(), Error> {
    lock_head(db, file).await?;
    let kept = sqlx::query("SELECT 1 FROM file_object_refs WHERE revision_id=$1 AND file_id=$2")
        .bind(revision)
        .bind(file)
        .fetch_optional(&mut *db)
        .await?;
    if kept.is_none() {
        return Err(why_gone(db, revision).await?);
    }
    sqlx::query("INSERT INTO file_holds VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(revision)
        .bind(reason.as_str())
        .bind(holder)
        .execute(db)
        .await?;
    Ok(())
}

/// Release every hold `holder` has on the file for `reason`, inside a
/// transaction that already shares the gate.
pub async fn release_in(
    db: &mut PgConnection,
    file: &str,
    reason: Hold,
    holder: &str,
) -> Result<(), Error> {
    lock_head(db, file).await?;
    sqlx::query(
        "DELETE FROM file_holds h USING file_revisions v WHERE v.id=h.revision_id AND v.file_id=$1
         AND h.reason=$2 AND h.holder=$3",
    )
    .bind(file)
    .bind(reason.as_str())
    .bind(holder)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expired {
    pub revisions: Vec<i64>,
    /// Files skipped because their retries ran out. The next run tries again.
    pub busy: Vec<String>,
}

// `$1` is the file and `$2` the newest time a revision may still date from.
// Retention counts from when a revision stopped being a tip, which is when its
// first child appeared, so a long-lived head is not lost the moment it moves.
const ELIGIBLE: &str = "WITH RECURSIVE open(id, base) AS (
    SELECT tip, base FROM file_conflicts WHERE file_id=$1 AND resolved_by IS NULL
    UNION
    SELECT p.parent_id, o.base FROM open o
    JOIN file_parents p ON p.revision_id=o.id WHERE o.id<>o.base
)
SELECT r.revision_id, r.object_key FROM file_object_refs r
JOIN file_revisions v ON v.id=r.revision_id
WHERE r.file_id=$1
AND r.revision_id<>(SELECT revision_id FROM file_heads WHERE file_id=$1)
AND r.revision_id NOT IN (SELECT id FROM open)
AND NOT EXISTS (SELECT FROM file_holds h WHERE h.revision_id=r.revision_id)
AND COALESCE((SELECT min(c.created_at) FROM file_parents p
    JOIN file_revisions c ON c.id=p.revision_id WHERE p.parent_id=v.id), v.created_at)<=$2
ORDER BY r.object_key";

impl<S: ObjectStore> Files<S> {
    /// Remove the references retention allows, and log each.
    pub async fn expire(&self) -> Result<Expired, Error> {
        let Some(retention) = self.policy.retention_ms else {
            return Ok(Expired::default());
        };
        // Refuse when closed, even with nothing to expire.
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        db.commit().await?;
        let before = self.clock.now_ms() - retention;
        let files = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT r.file_id FROM file_object_refs r JOIN file_revisions v ON v.id=r.revision_id
             WHERE v.created_at<=$1 ORDER BY r.file_id",
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        let mut expired = Expired::default();
        for file in files {
            match tx::retry(|| self.expire_file(&file, before)).await {
                Ok(revisions) => expired.revisions.extend(revisions),
                // Still conflicting after every retry: a serialization failure
                // or deadlock. Anything else ends the run.
                Err(error) if error.retryable() => expired.busy.push(file),
                Err(error) => return Err(error),
            }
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
        self.probe("before_expiry_commit").await;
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
        sqlx::query("SELECT 1 FROM file_objects WHERE key=ANY($1) ORDER BY key FOR UPDATE")
            .bind(keys)
            .execute(&mut *db)
            .await?;
        sqlx::query("INSERT INTO file_expiries SELECT unnest($1::bigint[]), $2")
            .bind(revisions)
            .bind(now)
            .execute(&mut *db)
            .await?;
        sqlx::query("DELETE FROM file_object_refs WHERE revision_id=ANY($1)")
            .bind(revisions)
            .execute(&mut *db)
            .await?;
        sqlx::query(
            "UPDATE file_objects SET unreferenced_at=$2 WHERE key=ANY($1)
             AND NOT EXISTS (SELECT FROM file_object_refs r WHERE r.object_key=file_objects.key)",
        )
        .bind(keys)
        .bind(now)
        .execute(db)
        .await?;
        Ok(())
    }

    /// Let go of every byte of a file that people have deleted, whatever holds it.
    /// The history stays without its bytes, which go once no backup needs them.
    /// The host has already hidden the file from everybody.
    pub async fn purge(&self, file: &str) -> Result<usize, Error> {
        tx::retry(|| self.purge_file(file)).await
    }

    async fn purge_file(&self, file: &str) -> Result<usize, Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        lock_head(&mut db, file).await?;
        sqlx::query(
            "DELETE FROM file_holds h USING file_revisions v WHERE v.id=h.revision_id
             AND v.file_id=$1",
        )
        .bind(file)
        .execute(&mut *db)
        .await?;
        let kept = sqlx::query_as::<_, (i64, String)>(
            "SELECT revision_id,object_key FROM file_object_refs WHERE file_id=$1
             ORDER BY object_key",
        )
        .bind(file)
        .fetch_all(&mut *db)
        .await?;
        let (revisions, keys): (Vec<i64>, Vec<String>) = kept.into_iter().unzip();
        self.unreference(&mut db, &revisions, &keys).await?;
        db.commit().await?;
        Ok(revisions.len())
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
        hold_in(&mut db, file, revision, reason, holder).await?;
        self.probe("before_hold_commit").await;
        db.commit().await?;
        Ok(())
    }

    pub async fn release(&self, revision: i64, reason: Hold, holder: &str) -> Result<(), Error> {
        tx::retry(|| self.release_once(revision, reason, holder)).await
    }

    async fn release_once(&self, revision: i64, reason: Hold, holder: &str) -> Result<(), Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        let file =
            sqlx::query_scalar::<_, String>("SELECT file_id FROM file_revisions WHERE id=$1")
                .bind(revision)
                .fetch_optional(&mut *db)
                .await?;
        let Some(file) = file else {
            return Ok(());
        };
        lock_head(&mut db, &file).await?;
        sqlx::query("DELETE FROM file_holds WHERE revision_id=$1 AND reason=$2 AND holder=$3")
            .bind(revision)
            .bind(reason.as_str())
            .bind(holder)
            .execute(&mut *db)
            .await?;
        self.probe("before_hold_commit").await;
        db.commit().await?;
        Ok(())
    }
}
