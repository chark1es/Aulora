//! Explicit resolution. It is guarded against both tips and always appends a
//! revision with both as parents; nothing promotes a sibling on its own.

use crate::{
    Actor, Attach, Choice, Command, Error, Files, ObjectStore, Receipt, Resolve, Side,
    auth::Allowed,
    commit::Publication,
    log::{Append, lock_head, set_head},
    restore::why_gone,
    tx,
};
use sqlx::PgConnection;

/// The retained bytes of a revision.
struct Kept {
    object_key: String,
    digest: Vec<u8>,
    length: i64,
}

const KEPT: &str = "SELECT r.object_key, v.digest, v.length FROM file_object_refs r
    JOIN file_revisions v ON v.id=r.revision_id WHERE r.revision_id=$1 AND r.file_id=$2";

async fn kept(db: &mut PgConnection, file: &str, revision: i64) -> Result<Kept, Error> {
    let found = sqlx::query_as::<_, (String, Vec<u8>, i64)>(KEPT)
        .bind(revision)
        .bind(file)
        .fetch_optional(&mut *db)
        .await?;
    match found {
        Some((object_key, digest, length)) => Ok(Kept {
            object_key,
            digest,
            length,
        }),
        None => Err(why_gone(db, revision).await?),
    }
}

fn sides(command: &Resolve, keep: Side) -> (i64, i64) {
    match keep {
        Side::Head => (command.head, command.tip),
        Side::Branch => (command.tip, command.head),
    }
}

impl<S: ObjectStore> Files<S> {
    /// Resolve a conflict. `merged` accompanies `Choice::Merged` only.
    pub async fn resolve(
        &self,
        actor: &Actor,
        command: Resolve,
        merged: Option<&[u8]>,
    ) -> Result<Receipt, Error> {
        self.resolve_with(actor, command, merged, None).await
    }

    /// The same, with the caller's own rows in the same transaction.
    pub async fn resolve_with(
        &self,
        actor: &Actor,
        command: Resolve,
        merged: Option<&[u8]>,
        attach: Option<&dyn Attach>,
    ) -> Result<Receipt, Error> {
        let command = Command::Resolve(command);
        if merged.is_some() != command.carries_bytes() {
            return Err(Error::Invalid("merged bytes go with a merge"));
        }
        self.submit_with(actor, &command, merged, attach).await
    }

    /// The bytes "keep both" moves into the new file. They are encrypted to
    /// their file, so the fork needs its own object.
    pub(crate) async fn fork_copy(
        &self,
        actor: &Actor,
        command: &Command,
    ) -> Result<Option<Vec<u8>>, Error> {
        let (Command::Resolve(resolve), Some(fork)) = (command, command.fork()) else {
            return Ok(None);
        };
        let mut db = tx::snapshot(&self.pool).await?;
        self.editor(&mut db, actor, &resolve.file, false).await?;
        let other = sides(resolve, fork.keep).1;
        let source = kept(&mut db, &resolve.file, other).await?;
        drop(db);
        let bytes = self
            .load(
                &source.object_key,
                &resolve.file,
                &source.digest,
                source.length,
            )
            .await?
            .bytes;
        Ok(Some(bytes))
    }

    pub(crate) async fn apply_resolve(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        command: &Resolve,
        access: &Allowed,
    ) -> Result<Receipt, Error> {
        let head = lock_head(db, &command.file).await?;
        let tip = sqlx::query_scalar::<_, i64>(
            "SELECT tip FROM file_conflicts WHERE id=$1 AND file_id=$2 AND resolved_by IS NULL
             FOR UPDATE",
        )
        .bind(command.conflict)
        .bind(&command.file)
        .fetch_optional(&mut *db)
        .await?;
        if head != command.head || tip != Some(command.tip) {
            return Err(Error::Moved);
        }
        let chosen = self.chosen(db, publication, command).await?;
        let new = Append {
            file: &command.file,
            key: &chosen.object_key,
            digest: &chosen.digest,
            length: chosen.length,
            parents: &[command.head, command.tip],
            forked_from: None,
        };
        let revision = self.append(db, publication, &new).await?;
        set_head(db, &command.file, revision).await?;
        sqlx::query("UPDATE file_conflicts SET resolved_by=$1 WHERE id=$2")
            .bind(revision)
            .bind(command.conflict)
            .execute(&mut *db)
            .await?;
        let fork = self.fork(db, publication, command).await?;
        self.resolved_events(db, access, command, revision, &fork)
            .await?;
        Ok(Receipt {
            revision,
            head: revision,
            conflict: Some(command.conflict),
            fork,
        })
    }

    /// The object the resolution will name, with it and any new stage locked
    /// by ascending key.
    async fn chosen(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        command: &Resolve,
    ) -> Result<Kept, Error> {
        let staged = publication.staged;
        let side = match &command.choice {
            Choice::Head => Some(Side::Head),
            Choice::Branch => Some(Side::Branch),
            Choice::KeepBoth(fork) => Some(fork.keep),
            Choice::Merged => None,
        };
        let chosen = match (side, staged) {
            (Some(side), _) => kept(db, &command.file, sides(command, side).0).await?,
            (None, Some(staged)) => Kept {
                object_key: staged.key.clone(),
                digest: staged.digest.clone(),
                length: staged.length,
            },
            (None, None) => return Err(Error::StageLost),
        };
        let mut keys = vec![chosen.object_key.clone()];
        keys.extend(staged.map(|s| s.key.clone()));
        sqlx::query("SELECT 1 FROM file_objects WHERE key=ANY($1) ORDER BY key FOR UPDATE")
            .bind(keys)
            .execute(&mut *db)
            .await?;
        if let (None, Some(staged)) = (side, staged) {
            self.consume(db, publication, &command.file, staged).await?;
        }
        Ok(chosen)
    }

    /// Append the other side as revision one of the new file, which carries no
    /// sync link.
    async fn fork(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        command: &Resolve,
    ) -> Result<Option<(String, i64)>, Error> {
        let Choice::KeepBoth(fork) = &command.choice else {
            return Ok(None);
        };
        let staged = publication.staged.ok_or(Error::StageLost)?;
        let other = sides(command, fork.keep).1;
        let source = kept(db, &command.file, other).await?;
        if source.digest != staged.digest {
            return Err(Error::Moved);
        }
        self.consume(db, publication, &fork.file, staged).await?;
        let new = Append {
            forked_from: Some(other),
            ..Append::staged(&fork.file, staged, &[])
        };
        let revision = self.append(db, publication, &new).await?;
        set_head(db, &fork.file, revision).await?;
        Ok(Some((fork.file.clone(), revision)))
    }

    // Stream heads are locked in ascending ID order.
    async fn resolved_events(
        &self,
        db: &mut PgConnection,
        access: &Allowed,
        command: &Resolve,
        revision: i64,
        fork: &Option<(String, i64)>,
    ) -> Result<(), Error> {
        let workspace = &access.workspace;
        let mut events = vec![(
            command.file.as_str(),
            "resolved",
            revision,
            Some(command.conflict),
        )];
        if let Some((file, first)) = fork {
            events.push((file, "created", *first, None));
        }
        events.sort_unstable_by_key(|e| e.0);
        for (file, kind, revision, conflict) in events {
            self.event(db, workspace, file, kind, revision, conflict)
                .await?;
        }
        Ok(())
    }
}
