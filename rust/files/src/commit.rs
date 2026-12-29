//! The one guarded commit. Lock order: receipt, gate, the host's policy rows,
//! files, file heads by ID, objects by key, streams by ID.

use crate::{
    Actor, Attach, Capture, Command, Create, Error, Files, Holder, Import, ObjectStore, Receipt,
    Save, Staged,
    payload::Content,
    receipt::{claim, record},
    tx,
};
use sqlx::AssertSqlSafe;
use std::time::Duration;

/// How long to wait for an unanswered COMMIT's transaction to end.
const SETTLE_LOCK: Duration = Duration::from_secs(5);
/// The bound on settling as a whole, getting a connection included.
const SETTLE: Duration = Duration::from_secs(10);

/// One attempt to publish a command.
pub(crate) struct Publication<'a> {
    pub actor: &'a Actor,
    pub command: &'a Command,
    pub payload: Vec<u8>,
    pub staged: Option<&'a Staged>,
    pub attach: Option<&'a dyn Attach>,
}

impl Publication<'_> {
    fn content(&self) -> Content<'_> {
        self.command.content(self.staged)
    }

    pub(crate) async fn lock_attached(&self, db: &mut sqlx::PgConnection) -> Result<(), Error> {
        match self.attach {
            Some(attach) => attach.lock(db).await,
            None => Ok(()),
        }
    }
}

impl Command {
    /// What the payload binds of a stage. A fork's bytes are stored ones, so
    /// its save ID is not bound to them.
    pub(crate) fn content<'a>(&self, staged: Option<&'a Staged>) -> Content<'a> {
        staged
            .filter(|_| self.carries_bytes())
            .map(|s| (&s.digest[..], s.length))
    }
}

impl<S: ObjectStore> Files<S> {
    /// Create a file: stage, upload and publish.
    pub async fn create(
        &self,
        actor: &Actor,
        command: Create,
        bytes: &[u8],
    ) -> Result<Receipt, Error> {
        self.submit(actor, &Command::Create(command), Some(bytes))
            .await
    }

    /// Create a file and write the caller's own rows in the same transaction.
    pub async fn create_with(
        &self,
        actor: &Actor,
        command: Create,
        bytes: &[u8],
        attach: &dyn Attach,
    ) -> Result<Receipt, Error> {
        let command = Command::Create(command);
        self.submit_with(actor, &command, Some(bytes), Some(attach))
            .await
    }

    /// Append a remote revision off the common base, as a sibling if the head
    /// has moved past it.
    pub async fn import(
        &self,
        holder: &Holder,
        command: Import,
        bytes: &[u8],
        attach: &dyn Attach,
    ) -> Result<Receipt, Error> {
        let command = Command::Import(command);
        self.submit_with(&holder.0, &command, Some(bytes), Some(attach))
            .await
    }

    /// Append an older remote revision on its push's branch, and leave the head
    /// where it is.
    pub async fn capture(
        &self,
        holder: &Holder,
        command: Capture,
        bytes: &[u8],
        attach: &dyn Attach,
    ) -> Result<Receipt, Error> {
        let command = Command::Capture(command);
        self.submit_with(&holder.0, &command, Some(bytes), Some(attach))
            .await
    }

    /// Save over the opened revision: stage, upload and publish.
    pub async fn save(&self, actor: &Actor, command: Save, bytes: &[u8]) -> Result<Receipt, Error> {
        self.submit(actor, &Command::Save(command), Some(bytes))
            .await
    }

    /// Save, and write the caller's own rows in the same transaction.
    pub async fn save_with(
        &self,
        actor: &Actor,
        command: Save,
        bytes: &[u8],
        attach: &dyn Attach,
    ) -> Result<Receipt, Error> {
        let command = Command::Save(command);
        self.submit_with(actor, &command, Some(bytes), Some(attach))
            .await
    }

    pub(crate) async fn submit(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
    ) -> Result<Receipt, Error> {
        self.submit_with(actor, command, content, None).await
    }

    pub(crate) async fn submit_with(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
        attach: Option<&dyn Attach>,
    ) -> Result<Receipt, Error> {
        // A lost acknowledgement costs no second upload.
        if let Some(done) = self.replay(actor, command, content).await? {
            return Ok(done);
        }
        if command.epoch() != actor.epoch {
            return Err(Error::Expired);
        }
        // One fresh key if the first stage expired under us.
        let result = match self.attempt(actor, command, content, attach).await {
            Err(Error::StageLost) => self.attempt(actor, command, content, attach).await,
            result => result,
        };
        match result {
            Err(error) if error.may_hide_success() => {
                self.look_again(actor, command, content, error).await
            }
            result => result,
        }
    }

    /// This attempt failed, but a twin with the same save ID may have committed.
    async fn look_again(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
        error: Error,
    ) -> Result<Receipt, Error> {
        match self.replay(actor, command, content).await {
            Ok(Some(done)) => Ok(done),
            Ok(None) => Err(error),
            Err(Error::Db(_)) => Err(Error::Unknown),
            Err(refused) => Err(refused),
        }
    }

    async fn attempt(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
        attach: Option<&dyn Attach>,
    ) -> Result<Receipt, Error> {
        let copy;
        let bytes = match content {
            Some(bytes) => Some(bytes),
            None => {
                copy = self.fork_copy(actor, command).await?;
                copy.as_deref()
            }
        };
        let staged = match bytes {
            Some(bytes) => {
                let staged = self.stage(actor, command, bytes).await?;
                self.upload(actor, &staged, bytes).await?;
                Some(staged)
            }
            None => None,
        };
        self.publish_with(actor, command, staged.as_ref(), attach)
            .await
    }

    /// Publish a verified stage, or a resolution that needs none.
    pub async fn publish(
        &self,
        actor: &Actor,
        command: &Command,
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        self.publish_with(actor, command, staged, None).await
    }

    async fn publish_with(
        &self,
        actor: &Actor,
        command: &Command,
        staged: Option<&Staged>,
        attach: Option<&dyn Attach>,
    ) -> Result<Receipt, Error> {
        command.validate()?;
        let publication = Publication {
            actor,
            command,
            payload: command.payload(&self.digests, actor, command.content(staged)),
            staged,
            attach,
        };
        let receipt = tx::retry(|| self.commit(&publication)).await?;
        self.probe("committed").await;
        Ok(receipt)
    }

    async fn commit(&self, publication: &Publication<'_>) -> Result<Receipt, Error> {
        let Publication {
            actor,
            command,
            payload,
            ..
        } = publication;
        let mut db = tx::serializable(&self.pool).await?;
        let found = claim(&mut db, command, payload, self.clock.now_ms()).await?;
        tx::gate(&mut db).await?;
        let access = self
            .policy_rows(&mut db, actor, command, found.done.is_none())
            .await?;
        if !command.is_payload(&self.digests, &found.payload, actor, publication.content()) {
            return Err(Error::Reused);
        }
        if let Some(done) = found.done {
            return Ok(done);
        }
        if command.epoch() != actor.epoch {
            return Err(Error::Expired);
        }
        let receipt = self.apply(&mut db, publication, &access).await?;
        record(&mut db, command, &receipt).await?;
        if let Some(attach) = publication.attach {
            attach.record(&mut db, &receipt).await?;
        }
        self.probe("before_commit").await;
        match db.commit().await {
            Ok(()) => Ok(receipt),
            Err(error) => {
                let error = Error::from(error);
                // Only these say for certain that nothing committed.
                if error.retryable() {
                    Err(error)
                } else {
                    self.settle(publication, error).await
                }
            }
        }
    }

    /// COMMIT failed, perhaps with the connection. Claiming the receipt again waits
    /// for that transaction to end, and then says what it did.
    async fn settle(
        &self,
        publication: &Publication<'_>,
        failure: Error,
    ) -> Result<Receipt, Error> {
        self.probe("settling").await;
        match tokio::time::timeout(SETTLE, self.ask(publication)).await {
            Ok(Ok(Some(done))) => Ok(done),
            Ok(Ok(None)) => Err(failure),
            // The save ID holds someone else's payload: ours did not commit.
            Ok(Err(Error::Reused)) => Err(Error::Reused),
            Ok(Err(_)) | Err(_) => Err(Error::Unknown),
        }
    }

    async fn ask(&self, publication: &Publication<'_>) -> Result<Option<Receipt>, Error> {
        let Publication {
            actor,
            command,
            payload,
            ..
        } = publication;
        let mut db = tx::read_committed(&self.pool).await?;
        sqlx::query(AssertSqlSafe(format!(
            "SET LOCAL lock_timeout = {}",
            SETTLE_LOCK.as_millis()
        )))
        .execute(&mut *db)
        .await?;
        let found = claim(&mut db, command, payload, self.clock.now_ms()).await?;
        // Dropping the transaction takes back a receipt this call inserted.
        let Some(done) = found.done else {
            return Ok(None);
        };
        // Authorize first, so that a refused actor learns nothing.
        self.editor(&mut db, actor, command.file(), false).await?;
        if !command.is_payload(&self.digests, &found.payload, actor, publication.content()) {
            return Err(Error::Reused);
        }
        Ok(Some(done))
    }
}
