//! Files on cards. The files feature keeps the bytes, the name and the type.
//! This side knows which board a file belongs to, and so who may read it.
use super::{activity, cards, demand, see};
use crate::{
    Ctx, Error, Handle, Result,
    access::{self, Permission, Scope},
    stored_id,
};
use aulora_api::{
    Id,
    board::{AttachFile, DetachFile, MAX_FILES},
};
use sqlx::PgConnection;

/// Whether someone may upload a file for this board. Ask before taking bytes.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn may_upload(
    db: &mut PgConnection,
    user: &Id,
    board: &Id,
    now: i64,
) -> Result<()> {
    let (_, board) = see(db, user, board, now).await?;
    for permission in [Permission::EditKanban, Permission::AttachFiles] {
        access::allowed(db, user, permission, &Scope::Workspace, now).await?;
    }
    board.active()
}

/// Records a finished upload, in the transaction that finishes it. It checks
/// everything again, because access may have ended during the upload.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn file_uploaded(ctx: &mut Ctx, board: &Id, file: &Id) -> Result<()> {
    let (member, board) = super::enter(ctx, board, Permission::EditKanban).await?;
    demand(ctx, Permission::AttachFiles).await?;
    board.active()?;
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO board_files (file_id, board_id, uploader, added_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(file.as_str())
    .bind(board.id.as_str())
    .bind(member.user().as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Whether someone may read a file now. False if it isn't a file of a board.
/// Ask for every download, also with a link that was signed before.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn may_download(
    db: &mut PgConnection,
    user: &Id,
    file: &Id,
    now: i64,
) -> Result<bool> {
    let board: Option<String> =
        sqlx::query_scalar("SELECT board_id FROM board_files WHERE file_id = $1")
            .bind(file.as_str())
            .fetch_optional(&mut *db)
            .await?;
    let Some(board) = board else {
        return Ok(false);
    };
    see(db, user, &stored_id(board)?, now).await?;
    Ok(true)
}

/// Whether any card shows this file. The files feature asks before it deletes an
/// upload that was never used, in the transaction that deletes it. If the answer
/// is no, it stays true until that transaction ends: attaching the file waits.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn is_shown(db: &mut PgConnection, file: &Id) -> Result<bool> {
    // The lock first. The answer has to be read after the wait for it.
    sqlx::query("SELECT 1 FROM board_files WHERE file_id = $1 FOR UPDATE")
        .bind(file.as_str())
        .execute(&mut *db)
        .await?;
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM card_files WHERE file_id = $1)")
            .bind(file.as_str())
            .fetch_one(db)
            .await?,
    )
}

/// The upload is being deleted because nothing shows it. Call it in the same
/// transaction as [`is_shown`]. Nobody can attach or read the file afterwards.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn upload_deleted(db: &mut PgConnection, file: &Id) -> Result<()> {
    sqlx::query("DELETE FROM board_files WHERE file_id = $1")
        .bind(file.as_str())
        .execute(db)
        .await?;
    Ok(())
}

/// Files whose bytes can be deleted, longest waiting first.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn released_files(db: &mut PgConnection, max: i64) -> Result<Vec<Id>> {
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT file_id FROM board_files_released ORDER BY at, file_id LIMIT $1",
    )
    .bind(max)
    .fetch_all(db)
    .await?;
    files.into_iter().map(stored_id).collect()
}

/// Call it once the bytes are gone. Until then the file is offered again.
#[allow(dead_code)] // The files feature calls it.
pub(crate) async fn forget_released(db: &mut PgConnection, files: &[Id]) -> Result<()> {
    sqlx::query("DELETE FROM board_files_released WHERE file_id = ANY($1)")
        .bind(super::texts_of(files))
        .execute(db)
        .await?;
    Ok(())
}

/// Gives up those of these files that no card shows any more.
pub(super) async fn release_unused(ctx: &mut Ctx, files: Vec<String>) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "WITH gone AS (
            DELETE FROM board_files f WHERE f.file_id = ANY($1)
            AND NOT EXISTS (SELECT 1 FROM card_files c WHERE c.file_id = f.file_id)
            RETURNING f.file_id
         ) INSERT INTO board_files_released SELECT file_id, $2 FROM gone ON CONFLICT DO NOTHING",
    )
    .bind(files)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(())
}

impl Handle for AttachFile {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (member, board, card) = cards::edit(ctx, &self.card).await?;
        demand(ctx, Permission::AttachFiles).await?;
        sqlx::query(
            "SELECT 1 FROM board_files WHERE file_id = $1 AND board_id = $2 AND uploader = $3
             FOR KEY SHARE",
        )
        .bind(self.file.as_str())
        .bind(board.id.as_str())
        .bind(member.user().as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(Error::not_found)?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM card_files WHERE card_id = $1 AND file_id <> $2",
        )
        .bind(card.id.as_str())
        .bind(self.file.as_str())
        .fetch_one(ctx.db())
        .await?;
        if count >= MAX_FILES as i64 {
            return Err(Error::conflict(format!(
                "A card can have up to {MAX_FILES} files."
            )));
        }
        let now = ctx.now;
        let added = sqlx::query(
            "INSERT INTO card_files (card_id, file_id, added_at) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(card.id.as_str())
        .bind(self.file.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        if added.rows_affected() == 0 {
            return Ok(());
        }
        cards::touched(ctx, &card).await?;
        activity(ctx, &card.id, "Added an attachment").await
    }
}

impl Handle for DetachFile {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (_, _, card) = cards::edit(ctx, &self.card).await?;
        demand(ctx, Permission::AttachFiles).await?;
        let gone = sqlx::query("DELETE FROM card_files WHERE card_id = $1 AND file_id = $2")
            .bind(card.id.as_str())
            .bind(self.file.as_str())
            .execute(ctx.db())
            .await?;
        if gone.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        release_unused(ctx, vec![self.file.to_string()]).await?;
        cards::touched(ctx, &card).await?;
        activity(ctx, &card.id, "Removed an attachment").await
    }
}
