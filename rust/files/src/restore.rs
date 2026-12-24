//! Checking a restored database against its bucket. Run it before any server
//! uses them: it closes the gate first and opens it only on success.

use crate::{Error, Files, ObjectStore};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Restored {
    pub verified: usize,
    /// Objects the database did not know, adopted as unreferenced stages.
    pub surplus: usize,
}

impl<S: ObjectStore> Files<S> {
    pub async fn verify_restore(&self) -> Result<Restored, Error> {
        sqlx::query("UPDATE gate SET writes_open=false")
            .execute(&self.pool)
            .await?;
        let verified = self.verify_referenced().await?;
        let surplus = self.reconcile().await?;
        Ok(Restored { verified, surplus })
    }

    async fn verify_referenced(&self) -> Result<usize, Error> {
        let referenced = sqlx::query_as::<_, (String, String, Vec<u8>, i64)>(
            "SELECT DISTINCT o.key, o.file_id, v.digest, v.length FROM object_refs r
             JOIN revisions v ON v.id=r.revision_id JOIN objects o ON o.key=r.object_key
             ORDER BY o.key",
        )
        .fetch_all(&self.pool)
        .await?;
        for (key, file, digest, length) in &referenced {
            self.load(key, file, digest, *length).await?;
        }
        Ok(referenced.len())
    }

    /// Adopt surplus objects, end the snapshot's stages and backups, and
    /// reopen the gate, all at once.
    async fn reconcile(&self) -> Result<usize, Error> {
        let stored = self.store.list("o/").await?;
        let now = self.clock.now_ms();
        let mut db = self.pool.begin().await?;
        sqlx::query("UPDATE objects SET lease_until=$1 WHERE state IN ('staged','verified')")
            .bind(now)
            .execute(&mut *db)
            .await?;
        let adopted = sqlx::query(
            "INSERT INTO objects(key,file_id,state,lease_until)
             SELECT key,'','staged',$2 FROM unnest($1::text[]) AS key
             ON CONFLICT (key) DO NOTHING",
        )
        .bind(stored)
        .bind(now)
        .execute(&mut *db)
        .await?;
        sqlx::query("UPDATE backups SET finished_at=$1 WHERE finished_at IS NULL")
            .bind(now)
            .execute(&mut *db)
            .await?;
        sqlx::query("UPDATE gate SET writes_open=true")
            .execute(&mut *db)
            .await?;
        db.commit().await?;
        Ok(adopted.rows_affected() as usize)
    }
}
