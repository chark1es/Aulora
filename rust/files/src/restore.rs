//! Checking a restored database against its bucket. Run it before any server
//! uses them.

use crate::{Error, Files, ObjectStore, collect::ours, tx};
use sqlx::{PgConnection, PgPool};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub verified: usize,
    /// Objects the database did not know, adopted as ended stages.
    pub surplus: usize,
    /// Keys that are not ours, left as they are.
    pub foreign: Vec<String>,
    /// Versions that were given up.
    pub lost: usize,
}

/// A referenced object that is not in the bucket as it was stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    pub key: String,
    pub file: String,
    /// The versions that had these bytes.
    pub revisions: Vec<i64>,
    /// One of them is the file's current version.
    pub current: bool,
    /// There is something, but not what was stored.
    pub altered: bool,
}

/// The operator's statement that this database is a restored one. It closes the
/// gate, which only a successful [`Files::verify_restore`] opens again.
pub async fn mark_restored(pool: &PgPool) -> Result<(), Error> {
    sqlx::query(
        "UPDATE file_gate SET writes_open=false, restored=true,
         restore_generation=restore_generation+1",
    )
    .execute(pool)
    .await?;
    Ok(())
}

type Referenced = (String, String, Option<i64>, Vec<u8>, i64, Vec<i64>, bool);

impl<S: ObjectStore> Files<S> {
    pub async fn mark_restored(&self) -> Result<(), Error> {
        mark_restored(&self.pool).await
    }

    /// Verify every referenced object, then end what the snapshot left in
    /// flight and reopen. Refused unless `mark_restored` came first: on a live
    /// system it would end running backups. It looks at everything, so that
    /// [`Error::Losses`] names all that is missing or altered.
    pub async fn verify_restore(&self) -> Result<Restored, Error> {
        self.accept_losses(&[]).await
    }

    /// The same, giving up the objects with these keys if they are still missing or
    /// altered. Their versions stay in the history as lost, for good. One loss that
    /// is not among them refuses all.
    pub async fn accept_losses(&self, accepted: &[String]) -> Result<Restored, Error> {
        let (marked, generation) =
            sqlx::query_as::<_, (bool, i64)>("SELECT restored,restore_generation FROM file_gate")
                .fetch_one(&self.pool)
                .await?;
        if !marked {
            return Err(Error::Invalid("not marked as a restored database"));
        }
        self.probe("restore_started").await;
        let (verified, losses) = self.verify_referenced().await?;
        self.probe("restore_verified").await;
        if losses.iter().any(|loss| !accepted.contains(&loss.key)) {
            return Err(Error::Losses(losses));
        }
        self.reconcile(verified, &losses, generation).await
    }

    async fn verify_referenced(&self) -> Result<(usize, Vec<Loss>), Error> {
        let referenced = sqlx::query_as::<_, Referenced>(
            "SELECT o.key, o.file_id, o.key_version, v.digest, v.length, array_agg(v.id ORDER BY v.id),
                bool_or(h.revision_id IS NOT NULL)
             FROM file_object_refs r JOIN file_revisions v ON v.id=r.revision_id
             JOIN file_objects o ON o.key=r.object_key
             LEFT JOIN file_heads h ON h.revision_id=v.id
             GROUP BY o.key, o.file_id, o.key_version, v.digest, v.length ORDER BY o.key",
        )
        .fetch_all(&self.pool)
        .await?;
        let (mut verified, mut losses) = (0, Vec::new());
        for (key, file, sealed_by, digest, length, revisions, current) in referenced {
            let altered = match self.load(&key, &file, &digest, length).await {
                Ok(_) => {
                    verified += 1;
                    continue;
                }
                Err(Error::Missing) => false,
                Err(Error::Altered) => true,
                // Damage where the key's version is written, and not a missing key.
                Err(Error::NoKey(version)) if sealed_by != Some(i64::from(version)) => true,
                // The store or a key failed, which says nothing about the object.
                Err(error) => return Err(error),
            };
            losses.push(Loss {
                key,
                file,
                revisions,
                current,
                altered,
            });
        }
        Ok((verified, losses))
    }

    /// Adopt surplus objects, end the snapshot's stages and backups, and
    /// reopen the gate, all at once. An ended stage is `void` for good: no
    /// clock can bring it back.
    async fn reconcile(
        &self,
        verified: usize,
        losses: &[Loss],
        generation: i64,
    ) -> Result<Restored, Error> {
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
        let lost = give_up(&mut db, losses, self.clock.now_ms()).await?;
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
            lost,
        })
    }
}

/// Drops the references to lost bytes, as expiry does, and says in the history why.
/// Whatever is left under an altered key goes with the usual collection.
async fn give_up(db: &mut PgConnection, losses: &[Loss], now: i64) -> Result<usize, Error> {
    let keys: Vec<&str> = losses.iter().map(|loss| loss.key.as_str()).collect();
    let altered: Vec<bool> = losses.iter().map(|loss| loss.altered).collect();
    let lost = sqlx::query(
        "INSERT INTO file_losses SELECT r.revision_id, l.altered, $3
         FROM unnest($1::text[], $2::boolean[]) AS l(key, altered)
         JOIN file_object_refs r ON r.object_key=l.key",
    )
    .bind(&keys)
    .bind(&altered)
    .bind(now)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM file_object_refs WHERE object_key=ANY($1)")
        .bind(&keys)
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE file_objects SET unreferenced_at=$2 WHERE key=ANY($1)")
        .bind(&keys)
        .bind(now)
        .execute(db)
        .await?;
    Ok(lost.rows_affected() as usize)
}

/// Why a revision has no bytes: retention, or a loss.
pub(crate) async fn why_gone(db: &mut PgConnection, revision: i64) -> Result<Error, Error> {
    let lost = sqlx::query("SELECT 1 FROM file_losses WHERE revision_id=$1")
        .bind(revision)
        .fetch_optional(db)
        .await?;
    Ok(match lost {
        Some(_) => Error::Lost,
        None => Error::Gone,
    })
}
