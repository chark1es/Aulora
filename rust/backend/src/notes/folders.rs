//! Nested folders.
use super::{changed, enter, full, hold};
use crate::{
    Ctx, Error, Handle, Result, State,
    access::{Permission, audit, text},
    content, stored_id,
};
use aulora_api::{
    Id,
    notes::{
        CreateFolder, DeleteFolder, Folder, MAX_FOLDER_NAME, MAX_FOLDERS, MoveFolder, RenameFolder,
    },
};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::PgConnection;

/// By position, or only the `wanted` ones.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    wanted: Option<Vec<String>>,
) -> Result<Vec<Folder>> {
    sqlx::query_as::<_, (String, Option<String>, String, i32, i64)>(
        "SELECT id, parent_id, name, position, revision FROM note_folders
         WHERE $1::text[] IS NULL OR id = ANY($1) ORDER BY position, created_at, id",
    )
    .bind(wanted)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, parent, name, position, revision)| {
        let id = stored_id(id)?;
        let name = content::open(state, scope::NOTE_FOLDER, &id, &name);
        Ok(Folder {
            id,
            parent: parent.map(stored_id).transpose()?,
            name: name.unwrap_or_default(),
            position,
            revision,
        })
    })
    .collect()
}

pub(super) async fn exists(ctx: &mut Ctx, folder: &Id) -> Result<()> {
    sqlx::query("SELECT 1 FROM note_folders WHERE id = $1")
        .bind(folder.as_str())
        .fetch_optional(ctx.db())
        .await?
        .map(|_| ())
        .ok_or_else(Error::not_found)
}

/// Refuses to change a folder that isn't any more as the caller saw it. Hold the lock.
async fn unchanged(ctx: &mut Ctx, folder: &Id, seen: i64) -> Result<()> {
    let find = "SELECT revision FROM note_folders WHERE id = $1";
    let revision: i64 = sqlx::query_scalar(find)
        .bind(folder.as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(Error::not_found)?;
    if revision != seen {
        return Err(Error::conflict(
            "This folder was renamed or moved meanwhile. Look at it before you change it.",
        ));
    }
    Ok(())
}

/// The place after the last folder with this parent.
async fn next_position(ctx: &mut Ctx, parent: Option<&Id>, but: &Id) -> Result<i32> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(max(position), -1) + 1 FROM note_folders
         WHERE parent_id IS NOT DISTINCT FROM $1 AND id <> $2",
    )
    .bind(parent.map(Id::as_str))
    .bind(but.as_str())
    .fetch_one(ctx.db())
    .await?)
}

impl Handle for CreateFolder {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let member = enter(ctx, Permission::CreateNotes).await?;
        let name = text(&self.name, "The name", MAX_FOLDER_NAME, false)?;
        hold(ctx, true).await?;
        if let Some(parent) = &self.parent {
            exists(ctx, parent).await?;
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM note_folders")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_FOLDERS as i64 {
            return Err(full("folders", MAX_FOLDERS));
        }
        let (id, now) = (ctx.new_id(), ctx.now);
        let position = next_position(ctx, self.parent.as_ref(), &id).await?;
        let sealed = content::seal(&ctx.state, scope::NOTE_FOLDER, &id, &name)?;
        sqlx::query(
            "INSERT INTO note_folders (id, parent_id, name, position, creator, created_at,
                updated_at) VALUES ($1, $2, $3, $4, $5, $6, $6)",
        )
        .bind(id.as_str())
        .bind(self.parent.as_ref().map(Id::as_str))
        .bind(sealed)
        .bind(position)
        .bind(member.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        changed(ctx, "folder", &id);
        Ok(id)
    }
}

impl Handle for RenameFolder {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        enter(ctx, Permission::EditNotes).await?;
        let name = text(&self.name, "The name", MAX_FOLDER_NAME, false)?;
        hold(ctx, true).await?;
        unchanged(ctx, &self.folder, self.revision).await?;
        let now = ctx.now;
        let sealed = content::seal(&ctx.state, scope::NOTE_FOLDER, &self.folder, &name)?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE note_folders SET name = $2, updated_at = $3, revision = revision + 1
             WHERE id = $1 RETURNING revision",
        )
        .bind(self.folder.as_str())
        .bind(sealed)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        changed(ctx, "folder", &self.folder);
        Ok(revision)
    }
}

impl Handle for MoveFolder {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        enter(ctx, Permission::EditNotes).await?;
        hold(ctx, true).await?;
        unchanged(ctx, &self.folder, self.revision).await?;
        if let Some(parent) = &self.parent {
            exists(ctx, parent).await?;
            // UNION drops repeats, so this ends even if a circle was imported.
            let inside: bool = sqlx::query_scalar(
                "WITH RECURSIVE up AS (
                    SELECT id, parent_id FROM note_folders WHERE id = $1
                    UNION SELECT f.id, f.parent_id FROM note_folders f JOIN up ON f.id = up.parent_id
                 ) SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)",
            )
            .bind(parent.as_str())
            .bind(self.folder.as_str())
            .fetch_one(ctx.db())
            .await?;
            if inside {
                return Err(Error::invalid("A folder can't be moved into itself."));
            }
        }
        let position = next_position(ctx, self.parent.as_ref(), &self.folder).await?;
        let now = ctx.now;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE note_folders SET parent_id = $2, position = $3, updated_at = $4,
                revision = revision + 1 WHERE id = $1 RETURNING revision",
        )
        .bind(self.folder.as_str())
        .bind(self.parent.as_ref().map(Id::as_str))
        .bind(position)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        changed(ctx, "folder", &self.folder);
        Ok(revision)
    }
}

impl Handle for DeleteFolder {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        enter(ctx, Permission::DeleteNotes).await?;
        hold(ctx, true).await?;
        match self.revision {
            Some(seen) => unchanged(ctx, &self.folder, seen).await?,
            None => exists(ctx, &self.folder).await?,
        }
        let (folders, notes): (bool, bool) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM note_folders WHERE parent_id = $1),
                EXISTS (SELECT 1 FROM notes WHERE folder_id = $1)",
        )
        .bind(self.folder.as_str())
        .fetch_one(ctx.db())
        .await?;
        if folders || notes {
            return Err(Error::conflict(
                "This folder isn't empty. Move or delete what is in it, also archived notes.",
            ));
        }
        sqlx::query("DELETE FROM note_folders WHERE id = $1")
            .bind(self.folder.as_str())
            .execute(ctx.db())
            .await?;
        changed(ctx, "folder", &self.folder);
        audit(
            ctx,
            "workspaceNotes.deleteFolder",
            Some(&self.folder),
            json!({}),
        )
        .await
    }
}
