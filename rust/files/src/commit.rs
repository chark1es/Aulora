//! The one guarded commit. Lock order: receipt, gate, sessions, members,
//! files, grants, file heads by ID, objects by key, streams by ID.

use crate::{
    Actor, CHANNEL, Command, Create, Error, Files, Member, ObjectStore, Save, Staged, auth::Access,
    tx,
};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

/// What a command committed. A replay returns the same one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// The revision this command appended.
    pub revision: i64,
    /// The head after it. A different value means the save became a sibling.
    pub head: i64,
    /// The branch opened, extended or resolved.
    pub conflict: Option<i64>,
    /// The file and revision that "keep both" created.
    pub fork: Option<(String, i64)>,
}

impl Receipt {
    pub fn is_sibling(&self) -> bool {
        self.revision != self.head
    }
}

pub(crate) struct Prior {
    payload: Vec<u8>,
    done: Option<Receipt>,
}

type Stored = (
    Vec<u8>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<i64>,
);
const STORED: &str = "payload,revision_id,head_id,conflict_id,fork_file,fork_revision";

fn prior((payload, revision, head, conflict, fork_file, fork_revision): Stored) -> Prior {
    let done = revision.zip(head).map(|(revision, head)| Receipt {
        revision,
        head,
        conflict,
        fork: fork_file.zip(fork_revision),
    });
    Prior { payload, done }
}

/// A revision about to be appended.
pub(crate) struct Append<'a> {
    pub file: &'a str,
    pub key: &'a str,
    pub digest: &'a [u8],
    pub length: i64,
    pub parents: &'a [i64],
    pub forked_from: Option<i64>,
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

    /// Save over the opened revision: stage, upload and publish.
    pub async fn save(&self, actor: &Actor, command: Save, bytes: &[u8]) -> Result<Receipt, Error> {
        self.submit(actor, &Command::Save(command), Some(bytes))
            .await
    }

    pub(crate) async fn submit(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
    ) -> Result<Receipt, Error> {
        command.validate()?;
        // A lost acknowledgement costs no second upload.
        if let Some(done) = self.replay(actor, command, content).await? {
            return Ok(done);
        }
        if command.epoch() != actor.epoch {
            return Err(Error::Expired);
        }
        // One fresh key if the first stage expired under us.
        match self.attempt(actor, command, content).await {
            Err(Error::StageLost) => self.attempt(actor, command, content).await,
            result => result,
        }
    }

    async fn attempt(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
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
                self.upload(&staged, bytes).await?;
                Some(staged)
            }
            None => None,
        };
        self.publish(actor, command, staged.as_ref()).await
    }

    /// The stored result, for an authorized repeat of the same payload.
    pub async fn replay(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
    ) -> Result<Option<Receipt>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        let stored = sqlx::query_as::<_, Stored>(&format!(
            "SELECT {STORED} FROM save_receipts WHERE file_id=$1 AND save_id=$2"
        ))
        .bind(command.file())
        .bind(command.save())
        .fetch_optional(&mut *db)
        .await?;
        let Some(found) = stored.map(prior) else {
            return Ok(None);
        };
        actor.editor(&mut db, command.file(), false).await?;
        let content = content.map(|b| (Sha256::digest(b).to_vec(), b.len() as i64));
        let content = content
            .as_ref()
            .map(|(digest, length)| (&digest[..], *length));
        if found.payload != command.payload(actor, content)? {
            return Err(Error::Reused);
        }
        Ok(found.done)
    }

    /// Publish a verified stage, or a resolution that needs none.
    pub async fn publish(
        &self,
        actor: &Actor,
        command: &Command,
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        command.validate()?;
        // A fork's bytes are stored ones, so its save ID is not bound to them.
        let content = staged
            .filter(|_| command.carries_bytes())
            .map(|s| (&s.digest[..], s.length));
        let payload = command.payload(actor, content)?;
        let receipt = tx::retry(|| self.commit(actor, command, &payload, staged)).await?;
        self.probe("committed").await;
        Ok(receipt)
    }

    async fn commit(
        &self,
        actor: &Actor,
        command: &Command,
        payload: &[u8],
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        let mut db = tx::serializable(&self.pool).await?;
        let found = self.claim(&mut db, command, payload).await?;
        tx::gate(&mut db).await?;
        let access = self
            .policy_rows(&mut db, actor, command, found.done.is_none())
            .await?;
        if found.payload != payload {
            return Err(Error::Reused);
        }
        if let Some(done) = found.done {
            return Ok(done);
        }
        if command.epoch() != actor.epoch {
            return Err(Error::Expired);
        }
        let receipt = match command {
            Command::Create(_) => {
                self.apply_create(&mut db, actor, command, &access, staged)
                    .await
            }
            Command::Save(c) => self.apply_save(&mut db, actor, c, &access, staged).await,
            Command::Resolve(c) => self.apply_resolve(&mut db, actor, c, &access, staged).await,
        }?;
        record(&mut db, command, &receipt).await?;
        self.probe("before_commit").await;
        db.commit().await?;
        Ok(receipt)
    }

    async fn claim(
        &self,
        db: &mut PgConnection,
        command: &Command,
        payload: &[u8],
    ) -> Result<Prior, Error> {
        let stored = sqlx::query_as::<_, Stored>(&format!(
            "INSERT INTO save_receipts(file_id,save_id,payload,created_at) VALUES ($1,$2,$3,$4)
             ON CONFLICT (file_id,save_id) DO UPDATE SET save_id=excluded.save_id
             RETURNING {STORED}"
        ))
        .bind(command.file())
        .bind(command.save())
        .bind(payload)
        .bind(self.clock.now_ms())
        .fetch_one(db)
        .await?;
        Ok(prior(stored))
    }

    /// Authorize, locking policy rows, and add the rows of any new file.
    async fn policy_rows(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
        fresh: bool,
    ) -> Result<Access, Error> {
        if let (Command::Create(c), true) = (command, fresh) {
            let workspace = actor.live(db, true).await?;
            add_file(db, actor, &workspace, &c.file, &c.name, c.format, &c.access).await?;
            return Ok(Access {
                workspace,
                format: c.format,
                editor: true,
            });
        }
        let access = actor.editor(db, command.file(), true).await?;
        if let (Some(fork), true) = (command.fork(), fresh) {
            let (workspace, format) = (&access.workspace, access.format);
            add_file(
                db,
                actor,
                workspace,
                &fork.file,
                &fork.name,
                format,
                &fork.access,
            )
            .await?;
        }
        Ok(access)
    }

    async fn apply_create(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
        access: &Access,
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        let staged = staged.ok_or(Error::StageLost)?;
        self.consume(db, actor, command, command.file(), staged)
            .await?;
        let new = Append {
            file: command.file(),
            key: &staged.key,
            digest: &staged.digest,
            length: staged.length,
            parents: &[],
            forked_from: None,
        };
        let revision = self.append(db, actor, command.save(), &new).await?;
        set_head(db, command.file(), revision).await?;
        event(
            db,
            &access.workspace,
            command.file(),
            "created",
            revision,
            None,
        )
        .await?;
        Ok(Receipt {
            revision,
            head: revision,
            conflict: None,
            fork: None,
        })
    }

    async fn apply_save(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        save: &Save,
        access: &Access,
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        let staged = staged.ok_or(Error::StageLost)?;
        let head = lock_head(db, &save.file).await?;
        sqlx::query("SELECT 1 FROM revisions WHERE id=$1 AND file_id=$2")
            .bind(save.base)
            .bind(&save.file)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(Error::Invalid("unknown base revision"))?;
        let command = Command::Save(save.clone());
        self.consume(db, actor, &command, &save.file, staged)
            .await?;
        let new = Append {
            file: &save.file,
            key: &staged.key,
            digest: &staged.digest,
            length: staged.length,
            parents: &[save.base],
            forked_from: None,
        };
        let revision = self.append(db, actor, &save.save, &new).await?;
        let (head, conflict) = if save.base == head {
            set_head(db, &save.file, revision).await?;
            (revision, None)
        } else {
            let conflict = self
                .branch(db, actor, &save.file, save.base, revision)
                .await?;
            (head, Some(conflict))
        };
        let kind = if conflict.is_some() {
            "conflict"
        } else {
            "head"
        };
        event(db, &access.workspace, &save.file, kind, revision, conflict).await?;
        Ok(Receipt {
            revision,
            head,
            conflict,
            fork: None,
        })
    }

    /// Extend the branch ending at `base`, or open one, and alert the editor.
    async fn branch(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        file: &str,
        base: i64,
        tip: i64,
    ) -> Result<i64, Error> {
        let extended = sqlx::query_scalar::<_, i64>(
            "UPDATE conflicts SET tip=$1 WHERE file_id=$2 AND tip=$3 AND resolved_by IS NULL
             RETURNING id",
        )
        .bind(tip)
        .bind(file)
        .bind(base)
        .fetch_optional(&mut *db)
        .await?;
        let conflict = match extended {
            Some(id) => id,
            None => {
                sqlx::query_scalar(
                    "INSERT INTO conflicts(file_id,base,tip) VALUES ($1,$2,$3) RETURNING id",
                )
                .bind(file)
                .bind(base)
                .bind(tip)
                .fetch_one(&mut *db)
                .await?
            }
        };
        sqlx::query(
            "INSERT INTO file_jobs(kind,file_id,member,revision_id,conflict_id,created_at)
             VALUES ('stale_editor_alert',$1,$2,$3,$4,$5)",
        )
        .bind(file)
        .bind(&actor.member)
        .bind(tip)
        .bind(conflict)
        .bind(self.clock.now_ms())
        .execute(db)
        .await?;
        Ok(conflict)
    }

    /// Turn a live, unclaimed, verified stage for this save into a live object.
    pub(crate) async fn consume(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
        file: &str,
        staged: &Staged,
    ) -> Result<(), Error> {
        let taken = sqlx::query(
            "UPDATE objects SET state='live' WHERE key=$1 AND file_id=$2 AND member=$3
             AND save_id=$4 AND digest=$5 AND state='verified' AND lease_until>$6",
        )
        .bind(&staged.key)
        .bind(file)
        .bind(&actor.member)
        .bind(command.save())
        .bind(&staged.digest)
        .bind(self.clock.now_ms())
        .execute(db)
        .await?;
        if taken.rows_affected() == 1 {
            Ok(())
        } else {
            Err(Error::StageLost)
        }
    }

    pub(crate) async fn append(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        save: &str,
        new: &Append<'_>,
    ) -> Result<i64, Error> {
        let revision = sqlx::query_scalar::<_, i64>(
            "INSERT INTO revisions(file_id,author,save_id,object_key,digest,length,created_at,
             forked_from) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
        )
        .bind(new.file)
        .bind(&actor.member)
        .bind(save)
        .bind(new.key)
        .bind(new.digest)
        .bind(new.length)
        .bind(self.clock.now_ms())
        .bind(new.forked_from)
        .fetch_one(&mut *db)
        .await?;
        for parent in new.parents {
            sqlx::query("INSERT INTO revision_parents VALUES ($1,$2,$3)")
                .bind(revision)
                .bind(parent)
                .bind(new.file)
                .execute(&mut *db)
                .await?;
        }
        sqlx::query("INSERT INTO object_refs VALUES ($1,$2,$3)")
            .bind(revision)
            .bind(new.file)
            .bind(new.key)
            .execute(db)
            .await?;
        Ok(revision)
    }
}

async fn add_file(
    db: &mut PgConnection,
    actor: &Actor,
    workspace: &str,
    file: &str,
    name: &str,
    format: crate::Format,
    access: &[Member],
) -> Result<(), Error> {
    if !access.iter().any(|m| m.editor && m.member == actor.member) {
        return Err(Error::Invalid("access must keep you as an editor"));
    }
    let added = sqlx::query("INSERT INTO files VALUES ($1,$2,$3,$4) ON CONFLICT (id) DO NOTHING")
        .bind(file)
        .bind(workspace)
        .bind(name)
        .bind(format.as_str())
        .execute(&mut *db)
        .await?;
    // Someone else's ID is not confirmed to exist.
    if added.rows_affected() == 0 {
        return Err(Error::Denied);
    }
    for member in access {
        let granted = sqlx::query(
            "INSERT INTO file_grants(file_id,member,editor)
             SELECT $1,name,$4 FROM members WHERE name=$2 AND workspace=$3 AND revoked_at IS NULL
             ON CONFLICT DO NOTHING",
        )
        .bind(file)
        .bind(&member.member)
        .bind(workspace)
        .bind(member.editor)
        .execute(&mut *db)
        .await?;
        if granted.rows_affected() == 0 {
            return Err(Error::Invalid("unknown or repeated member"));
        }
    }
    Ok(())
}

pub(crate) async fn lock_head(db: &mut PgConnection, file: &str) -> Result<i64, Error> {
    sqlx::query_scalar("SELECT revision_id FROM file_heads WHERE file_id=$1 FOR UPDATE")
        .bind(file)
        .fetch_optional(db)
        .await?
        .ok_or(Error::Denied)
}

pub(crate) async fn set_head(
    db: &mut PgConnection,
    file: &str,
    revision: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO file_heads VALUES ($1,$2)
         ON CONFLICT (file_id) DO UPDATE SET revision_id=excluded.revision_id",
    )
    .bind(file)
    .bind(revision)
    .execute(db)
    .await?;
    Ok(())
}

/// Append to a file's stream. Its head row orders commits, so sequence numbers
/// are gapless in commit order.
pub(crate) async fn event(
    db: &mut PgConnection,
    workspace: &str,
    file: &str,
    kind: &str,
    revision: i64,
    conflict: Option<i64>,
) -> Result<(), Error> {
    let seq = sqlx::query_scalar::<_, i64>(
        "INSERT INTO file_streams VALUES ($1,$2,1)
         ON CONFLICT (workspace,stream_id) DO UPDATE SET head=file_streams.head+1
         RETURNING head",
    )
    .bind(workspace)
    .bind(file)
    .fetch_one(&mut *db)
    .await?;
    sqlx::query("INSERT INTO file_events VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(workspace)
        .bind(file)
        .bind(seq)
        .bind(kind)
        .bind(revision)
        .bind(conflict)
        .execute(&mut *db)
        .await?;
    sqlx::query("SELECT pg_notify($1,'')")
        .bind(CHANNEL)
        .execute(db)
        .await?;
    Ok(())
}

async fn record(db: &mut PgConnection, command: &Command, receipt: &Receipt) -> Result<(), Error> {
    let (fork_file, fork_revision) = receipt.fork.clone().unzip();
    sqlx::query(
        "UPDATE save_receipts SET revision_id=$3, head_id=$4, conflict_id=$5, fork_file=$6,
         fork_revision=$7 WHERE file_id=$1 AND save_id=$2",
    )
    .bind(command.file())
    .bind(command.save())
    .bind(receipt.revision)
    .bind(receipt.head)
    .bind(receipt.conflict)
    .bind(fork_file)
    .bind(fork_revision)
    .execute(db)
    .await?;
    Ok(())
}
