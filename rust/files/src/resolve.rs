//! Explicit resolution. It is guarded against both tips and always appends a
//! revision with both as parents; nothing promotes a sibling on its own.

use crate::{
    Actor, Choice, Command, Error, Files, ObjectStore, Receipt, Resolve, Side, Staged,
    auth::Access,
    commit::{Append, event, lock_head, set_head},
    tx,
};
use sqlx::PgConnection;

/// The retained bytes of a revision.
struct Kept {
    object_key: String,
    digest: Vec<u8>,
    length: i64,
}

const KEPT: &str = "SELECT r.object_key, v.digest, v.length FROM object_refs r
    JOIN revisions v ON v.id=r.revision_id WHERE r.revision_id=$1 AND r.file_id=$2";

async fn kept(db: &mut PgConnection, file: &str, revision: i64) -> Result<Kept, Error> {
    sqlx::query_as::<_, (String, Vec<u8>, i64)>(KEPT)
        .bind(revision)
        .bind(file)
        .fetch_optional(db)
        .await?
        .map(|(object_key, digest, length)| Kept {
            object_key,
            digest,
            length,
        })
        .ok_or(Error::Gone)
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
        let command = Command::Resolve(command);
        if merged.is_some() != command.carries_bytes() {
            return Err(Error::Invalid("merged bytes go with a merge"));
        }
        self.submit(actor, &command, merged).await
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
        actor.editor(&mut db, &resolve.file, false).await?;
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
            .await?;
        Ok(Some(bytes))
    }

    pub(crate) async fn apply_resolve(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Resolve,
        access: &Access,
        staged: Option<&Staged>,
    ) -> Result<Receipt, Error> {
        let head = lock_head(db, &command.file).await?;
        let tip = sqlx::query_scalar::<_, i64>(
            "SELECT tip FROM conflicts WHERE id=$1 AND file_id=$2 AND resolved_by IS NULL
             FOR UPDATE",
        )
        .bind(command.conflict)
        .bind(&command.file)
        .fetch_optional(&mut *db)
        .await?;
        if head != command.head || tip != Some(command.tip) {
            return Err(Error::Moved);
        }
        let chosen = self.chosen(db, actor, command, staged).await?;
        let new = Append {
            file: &command.file,
            key: &chosen.object_key,
            digest: &chosen.digest,
            length: chosen.length,
            parents: &[command.head, command.tip],
            forked_from: None,
        };
        let revision = self.append(db, actor, &command.save, &new).await?;
        set_head(db, &command.file, revision).await?;
        sqlx::query("UPDATE conflicts SET resolved_by=$1 WHERE id=$2")
            .bind(revision)
            .bind(command.conflict)
            .execute(&mut *db)
            .await?;
        let fork = self.fork(db, actor, command, staged).await?;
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
        actor: &Actor,
        command: &Resolve,
        staged: Option<&Staged>,
    ) -> Result<Kept, Error> {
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
        sqlx::query("SELECT 1 FROM objects WHERE key=ANY($1) ORDER BY key FOR UPDATE")
            .bind(keys)
            .execute(&mut *db)
            .await?;
        if let (None, Some(staged)) = (side, staged) {
            let whole = Command::Resolve(command.clone());
            self.consume(db, actor, &whole, &command.file, staged)
                .await?;
        }
        Ok(chosen)
    }

    /// Append the other side as revision one of the new file, which carries no
    /// sync link.
    async fn fork(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Resolve,
        staged: Option<&Staged>,
    ) -> Result<Option<(String, i64)>, Error> {
        let Choice::KeepBoth(fork) = &command.choice else {
            return Ok(None);
        };
        let staged = staged.ok_or(Error::StageLost)?;
        let other = sides(command, fork.keep).1;
        let source = kept(db, &command.file, other).await?;
        if source.digest != staged.digest {
            return Err(Error::Moved);
        }
        let whole = Command::Resolve(command.clone());
        self.consume(db, actor, &whole, &fork.file, staged).await?;
        let new = Append {
            file: &fork.file,
            key: &staged.key,
            digest: &staged.digest,
            length: staged.length,
            parents: &[],
            forked_from: Some(other),
        };
        let revision = self.append(db, actor, &command.save, &new).await?;
        set_head(db, &fork.file, revision).await?;
        Ok(Some((fork.file.clone(), revision)))
    }

    // Stream heads are locked in ascending ID order.
    async fn resolved_events(
        &self,
        db: &mut PgConnection,
        access: &Access,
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
            event(db, workspace, file, kind, revision, conflict).await?;
        }
        Ok(())
    }
}
