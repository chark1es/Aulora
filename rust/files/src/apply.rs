//! What each command changes, inside the guarded commit.

use crate::{
    Capture, Command, Error, Files, ObjectStore, Receipt, Save,
    auth::Allowed,
    commit::Publication,
    log::{Append, lock_head, set_head},
};
use sqlx::PgConnection;

impl<S: ObjectStore> Files<S> {
    pub(crate) async fn apply(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        access: &Allowed,
    ) -> Result<Receipt, Error> {
        match publication.command {
            Command::Create(_) => self.apply_create(db, publication, access).await,
            Command::Save(c) => self.apply_save(db, publication, c, access).await,
            Command::Resolve(c) => self.apply_resolve(db, publication, c, access).await,
            Command::Import(c) => {
                let save = Save {
                    file: c.file.clone(),
                    save: c.save.clone(),
                    epoch: 0,
                    base: c.base,
                };
                self.apply_save(db, publication, &save, access).await
            }
            Command::Capture(c) => self.apply_capture(db, publication, c, access).await,
        }
    }

    async fn apply_create(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        access: &Allowed,
    ) -> Result<Receipt, Error> {
        let file = publication.command.file();
        let staged = publication.staged.ok_or(Error::StageLost)?;
        self.consume(db, publication, file, staged).await?;
        let new = Append::staged(file, staged, &[]);
        let revision = self.append(db, publication, &new).await?;
        set_head(db, file, revision).await?;
        self.event(db, &access.workspace, file, "created", revision, None)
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
        publication: &Publication<'_>,
        save: &Save,
        access: &Allowed,
    ) -> Result<Receipt, Error> {
        let staged = publication.staged.ok_or(Error::StageLost)?;
        let head = lock_head(db, &save.file).await?;
        publication.lock_attached(db).await?;
        known(db, &save.file, save.base).await?;
        self.consume(db, publication, &save.file, staged).await?;
        let parents = [save.base];
        let new = Append::staged(&save.file, staged, &parents);
        let revision = self.append(db, publication, &new).await?;
        let (head, conflict) = if save.base == head {
            set_head(db, &save.file, revision).await?;
            (revision, None)
        } else {
            let conflict = self.branch(db, publication, save.base, revision).await?;
            (head, Some(conflict))
        };
        let kind = if conflict.is_some() {
            "conflict"
        } else {
            "head"
        };
        self.event(db, &access.workspace, &save.file, kind, revision, conflict)
            .await?;
        Ok(Receipt {
            revision,
            head,
            conflict,
            fork: None,
        })
    }

    /// Append beside the head. Only the capture named by `after` is built upon,
    /// and only if it is of the same branch off the same base.
    async fn apply_capture(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        capture: &Capture,
        access: &Allowed,
    ) -> Result<Receipt, Error> {
        let staged = publication.staged.ok_or(Error::StageLost)?;
        let file = &capture.file;
        let head = lock_head(db, file).await?;
        publication.lock_attached(db).await?;
        known(db, file, capture.base).await?;
        if let Some(after) = capture.after {
            follows(db, capture, after).await?;
        }
        self.consume(db, publication, file, staged).await?;
        let parents = [capture.after.unwrap_or(capture.base)];
        let new = Append::staged(file, staged, &parents);
        let revision = self.append(db, publication, &new).await?;
        // A tip that was resolved, or that an editor has built on, stays as it is.
        let extended = sqlx::query_scalar::<_, i64>(
            "UPDATE file_conflicts SET tip=$1 WHERE file_id=$2 AND tip=$3 AND branch=$4 AND base=$5
             AND resolved_by IS NULL RETURNING id",
        )
        .bind(revision)
        .bind(file)
        .bind(capture.after)
        .bind(&capture.branch)
        .bind(capture.base)
        .fetch_optional(&mut *db)
        .await?;
        let conflict = match extended {
            Some(id) => id,
            None => open_branch(db, file, capture.base, revision, Some(&capture.branch)).await?,
        };
        let conflict = Some(conflict);
        self.event(db, &access.workspace, file, "conflict", revision, conflict)
            .await?;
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
        publication: &Publication<'_>,
        base: i64,
        tip: i64,
    ) -> Result<i64, Error> {
        let file = publication.command.file();
        let extended = sqlx::query_scalar::<_, i64>(
            "UPDATE file_conflicts SET tip=$1 WHERE file_id=$2 AND tip=$3 AND resolved_by IS NULL
             RETURNING id",
        )
        .bind(tip)
        .bind(file)
        .bind(base)
        .fetch_optional(&mut *db)
        .await?;
        let conflict = match extended {
            Some(id) => id,
            None => open_branch(db, file, base, tip, None).await?,
        };
        sqlx::query(
            "INSERT INTO file_jobs(kind,file_id,member,revision_id,conflict_id,created_at)
             VALUES ('stale_editor_alert',$1,$2,$3,$4,$5)",
        )
        .bind(file)
        .bind(&publication.actor.member)
        .bind(tip)
        .bind(conflict)
        .bind(self.clock.now_ms())
        .execute(db)
        .await?;
        Ok(conflict)
    }
}

async fn open_branch(
    db: &mut PgConnection,
    file: &str,
    base: i64,
    tip: i64,
    branch: Option<&str>,
) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "INSERT INTO file_conflicts(file_id,base,tip,branch) VALUES ($1,$2,$3,$4) RETURNING id",
    )
    .bind(file)
    .bind(base)
    .bind(tip)
    .bind(branch)
    .fetch_one(db)
    .await?)
}

async fn known(db: &mut PgConnection, file: &str, base: i64) -> Result<(), Error> {
    sqlx::query("SELECT 1 FROM file_revisions WHERE id=$1 AND file_id=$2")
        .bind(base)
        .bind(file)
        .fetch_optional(db)
        .await?
        .map(drop)
        .ok_or(Error::Invalid("unknown base revision"))
}

/// Whether `after` is a capture that hangs, through captures alone, off this
/// branch's base. Any conflict ever opened for the branch will do: its tip may
/// have moved on since.
async fn follows(db: &mut PgConnection, capture: &Capture, after: i64) -> Result<(), Error> {
    let holds: bool = sqlx::query_scalar(
        "WITH RECURSIVE up(id) AS (SELECT $1::bigint UNION SELECT p.parent_id FROM up
           JOIN file_parents p ON p.revision_id=up.id JOIN file_revisions v ON v.id=up.id
           WHERE v.save_id LIKE 'capture:%')
         SELECT EXISTS (SELECT FROM up WHERE id=$2) AND EXISTS (SELECT FROM file_revisions
             WHERE id=$1 AND file_id=$3 AND save_id LIKE 'capture:%')
           AND EXISTS (SELECT FROM file_events e JOIN file_conflicts c ON c.id=e.conflict_id
             WHERE e.stream_id=$3 AND e.revision_id=$1 AND c.branch=$4 AND c.base=$2)",
    )
    .bind(after)
    .bind(capture.base)
    .bind(&capture.file)
    .bind(&capture.branch)
    .fetch_one(db)
    .await?;
    if holds {
        Ok(())
    } else {
        Err(Error::Invalid("a capture follows one of its own branch"))
    }
}
