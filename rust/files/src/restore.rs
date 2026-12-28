//! Checking a restored database against its bucket. Run it before any server
//! uses them.

use crate::{Error, Files, ObjectStore, collect::ours, tx};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub verified: usize,
    /// Objects the database did not know, adopted as ended stages.
    pub surplus: usize,
    /// Keys that are not ours, left as they are.
    pub foreign: Vec<String>,
}

impl<S: ObjectStore> Files<S> {
    /// The operator's statement that this database is a restored one. It closes
    /// the gate, which only a successful `verify_restore` opens again.
    pub async fn mark_restored(&self) -> Result<(), Error> {
        sqlx::query(
            "UPDATE file_gate SET writes_open=false, restored=true,
             restore_generation=restore_generation+1",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Verify every referenced object, then end what the snapshot left in
    /// flight and reopen. Refused unless `mark_restored` came first: on a live
    /// system it would end running backups.
    pub async fn verify_restore(&self) -> Result<Restored, Error> {
        let (marked, generation) =
            sqlx::query_as::<_, (bool, i64)>("SELECT restored,restore_generation FROM file_gate")
                .fetch_one(&self.pool)
                .await?;
        if !marked {
            return Err(Error::Invalid("not marked as a restored database"));
        }
        self.probe("restore_started").await;
        let verified = self.verify_referenced().await?;
        self.probe("restore_verified").await;
        self.reconcile(verified, generation).await
    }

    async fn verify_referenced(&self) -> Result<usize, Error> {
        let referenced = sqlx::query_as::<_, (String, String, Vec<u8>, i64)>(
            "SELECT DISTINCT o.key, o.file_id, v.digest, v.length FROM file_object_refs r
             JOIN file_revisions v ON v.id=r.revision_id JOIN file_objects o ON o.key=r.object_key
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
    /// reopen the gate, all at once. An ended stage is `void` for good: no
    /// clock can bring it back.
    async fn reconcile(&self, verified: usize, generation: i64) -> Result<Restored, Error> {
        let stored = self.store.list("o/").await?;
        let (known, foreign): (Vec<_>, Vec<_>) = stored.into_iter().partition(|k| ours(k));
        let mut db = tx::read_committed(&self.pool).await?;
        // Before changing anything: another run may have finished and reopened,
        // or the database may have been marked again.
        let ours_still = sqlx::query_scalar::<_, bool>(
            "SELECT restored AND restore_generation=$1 FROM file_gate FOR UPDATE",
        )
        .bind(generation)
        .fetch_one(&mut *db)
        .await?;
        if !ours_still {
            return Err(Error::Invalid("this restore run was superseded"));
        }
        sqlx::query("UPDATE file_objects SET state='void' WHERE state IN ('staged','verified')")
            .execute(&mut *db)
            .await?;
        let adopted = sqlx::query(
            "INSERT INTO file_objects(key,file_id,state,lease_until)
             SELECT key,'','void',0 FROM unnest($1::text[]) AS key
             ON CONFLICT (key) DO NOTHING",
        )
        .bind(known)
        .execute(&mut *db)
        .await?;
        sqlx::query("UPDATE file_backups SET finished_at=$1 WHERE finished_at IS NULL")
            .bind(self.clock.now_ms())
            .execute(&mut *db)
            .await?;
        sqlx::query("UPDATE file_gate SET writes_open=true, restored=false")
            .execute(&mut *db)
            .await?;
        self.probe("restore_reconciling").await;
        db.commit().await?;
        Ok(Restored {
            verified,
            surplus: adopted.rows_affected() as usize,
            foreign,
        })
    }
}
