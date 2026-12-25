//! What each command changes, inside the guarded commit.

use crate::{
    Command, Error, Files, ObjectStore, Receipt, Save,
    auth::Access,
    commit::Publication,
    log::{Append, event, lock_head, set_head},
};
use sqlx::PgConnection;

impl<S: ObjectStore> Files<S> {
    pub(crate) async fn apply(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        access: &Access,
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
        }
    }

    async fn apply_create(
        &self,
        db: &mut PgConnection,
        publication: &Publication<'_>,
        access: &Access,
    ) -> Result<Receipt, Error> {
        let file = publication.command.file();
        let staged = publication.staged.ok_or(Error::StageLost)?;
        self.consume(db, publication, file, staged).await?;
        let new = Append::staged(file, staged, &[]);
        let revision = self.append(db, publication, &new).await?;
        set_head(db, file, revision).await?;
        event(db, &access.workspace, file, "created", revision, None).await?;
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
        access: &Access,
    ) -> Result<Receipt, Error> {
        let staged = publication.staged.ok_or(Error::StageLost)?;
        let head = lock_head(db, &save.file).await?;
        publication.lock_attached(db).await?;
        sqlx::query("SELECT 1 FROM revisions WHERE id=$1 AND file_id=$2")
            .bind(save.base)
            .bind(&save.file)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(Error::Invalid("unknown base revision"))?;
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
        publication: &Publication<'_>,
        base: i64,
        tip: i64,
    ) -> Result<i64, Error> {
        let file = publication.command.file();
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
            None => open_branch(db, file, base, tip).await?,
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

async fn open_branch(db: &mut PgConnection, file: &str, base: i64, tip: i64) -> Result<i64, Error> {
    Ok(
        sqlx::query_scalar(
            "INSERT INTO conflicts(file_id,base,tip) VALUES ($1,$2,$3) RETURNING id",
        )
        .bind(file)
        .bind(base)
        .bind(tip)
        .fetch_one(db)
        .await?,
    )
}
