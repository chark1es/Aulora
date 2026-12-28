//! Uploading a stage, renewing it, and reading objects back.

use crate::{Actor, Error, Files, ObjectStore, Staged, StoreError, crypto, tx};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

/// An object as it was read back.
pub(crate) struct Loaded {
    pub bytes: Vec<u8>,
    /// Which key sealed it.
    pub version: u32,
    /// Of the sealed bytes.
    pub sha256: Vec<u8>,
    pub length: i64,
}

impl<S: ObjectStore> Files<S> {
    /// The current access a stage needs: editor on `file`, or just membership for a
    /// new file. A fork's is its source.
    pub(crate) async fn authorize(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        file: Option<&str>,
    ) -> Result<(), Error> {
        match file {
            Some(file) => self.editor(db, actor, file, true).await.map(drop),
            None => self.host.live(db, actor, true).await.map(drop),
        }
    }

    /// Check that `actor` still holds this stage and the access that made it,
    /// then lock its row. Returns its state.
    async fn held(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        staged: &Staged,
    ) -> Result<String, Error> {
        let access = sqlx::query_scalar::<_, Option<String>>(
            "SELECT access_file FROM file_objects WHERE key=$1 AND member=$2",
        )
        .bind(&staged.key)
        .bind(&actor.member)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error::StageLost)?;
        self.authorize(db, actor, access.as_deref()).await?;
        let (state, lease_until) = sqlx::query_as::<_, (String, i64)>(
            "SELECT state,lease_until FROM file_objects WHERE key=$1 AND digest=$2 AND length=$3
             AND state IN ('staged','verified') FOR UPDATE",
        )
        .bind(&staged.key)
        .bind(&staged.digest)
        .bind(staged.length)
        .fetch_optional(db)
        .await?
        .ok_or(Error::StageLost)?;
        // Read the clock now: the wait for the row may have outlasted the lease.
        if lease_until <= self.clock.now_ms() {
            return Err(Error::StageLost);
        }
        Ok(state)
    }

    /// Extend a live lease. An expired or claimed one stays lost.
    pub async fn renew(&self, actor: &Actor, staged: &Staged) -> Result<(), Error> {
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        self.held(&mut db, actor, staged).await?;
        sqlx::query("UPDATE file_objects SET lease_until=$1 WHERE key=$2")
            .bind(self.clock.now_ms() + self.policy.lease_ms)
            .bind(&staged.key)
            .execute(&mut *db)
            .await?;
        db.commit().await?;
        Ok(())
    }

    /// Encrypt and upload the staged bytes, read back what the store holds, and
    /// mark the stage verified only if it is them.
    pub async fn upload(&self, actor: &Actor, staged: &Staged, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() as i64 != staged.length || self.digests.content(bytes) != staged.digest {
            return Err(Error::Invalid("bytes do not match the stage"));
        }
        self.may_upload(actor, staged).await?;
        let sent = self.send(staged, bytes).await;
        self.probe("uploaded").await;
        // A failure or a taken key leaves open what is there: look.
        let stored = match (self.fetch(staged).await, sent) {
            (Ok(stored), _) => stored,
            (Err(Error::Missing), Err(error)) => return Err(error),
            (Err(error), _) => return Err(error),
        };
        self.mark_verified(actor, staged, &stored).await?;
        self.probe("verified").await;
        Ok(())
    }

    async fn may_upload(&self, actor: &Actor, staged: &Staged) -> Result<(), Error> {
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        if self.held(&mut db, actor, staged).await? != "staged" {
            return Err(Error::StageLost);
        }
        db.commit().await?;
        Ok(())
    }

    async fn send(&self, staged: &Staged, bytes: &[u8]) -> Result<(), Error> {
        let binding = crypto::Binding {
            key: &staged.key,
            file: &staged.file,
            digest: &staged.digest,
        };
        let (envelope, _) = crypto::seal(&*self.keys, &binding, bytes)?;
        Ok(self.store.put(&staged.key, envelope).await?)
    }

    async fn fetch(&self, staged: &Staged) -> Result<Loaded, Error> {
        self.load(&staged.key, &staged.file, &staged.digest, staged.length)
            .await
    }

    /// Access may have been revoked while the bytes were on their way.
    async fn mark_verified(
        &self,
        actor: &Actor,
        staged: &Staged,
        stored: &Loaded,
    ) -> Result<(), Error> {
        let mut db = tx::read_committed(&self.pool).await?;
        tx::gate(&mut db).await?;
        self.held(&mut db, actor, staged).await?;
        sqlx::query(
            "UPDATE file_objects SET state='verified', key_version=$1, stored_sha256=$3,
             stored_length=$4 WHERE key=$2",
        )
        .bind(i64::from(stored.version))
        .bind(&staged.key)
        .bind(&stored.sha256)
        .bind(stored.length)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(())
    }

    /// Fetch and authenticate an object, and check its length and digest.
    pub(crate) async fn load(
        &self,
        key: &str,
        file: &str,
        digest: &[u8],
        length: i64,
    ) -> Result<Loaded, Error> {
        let max = usize::try_from(length).map_err(|_| Error::Altered)?;
        let envelope = match self.store.get(key, crypto::largest(max)).await {
            Err(StoreError::TooLarge) => return Err(Error::Altered),
            found => found?.ok_or(Error::Missing)?,
        };
        let binding = crypto::Binding { key, file, digest };
        let (sha256, stored) = (Sha256::digest(&envelope).to_vec(), envelope.len() as i64);
        let (plaintext, version) = crypto::open_all(&*self.keys, &binding, envelope)?;
        if plaintext.len() as i64 != length || self.digests.content(&plaintext) != digest {
            return Err(Error::Altered);
        }
        Ok(Loaded {
            bytes: plaintext,
            version,
            sha256,
            length: stored,
        })
    }
}
