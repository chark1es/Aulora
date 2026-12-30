//! Boards with columns, cards, comments and a work timer.
//!
//! **Order of locks.** Policy first, then the board's row, then its cards. A
//! command that changes anything on a board holds that board, so limits and
//! positions are always counted on the current state.
mod boards;
mod cards;
mod comments;
mod files;
mod import;
mod notices;
mod purge;
mod search;
mod stream;
#[cfg(test)]
mod tests;
mod timer;

pub(crate) use boards::{bot_leaves, closed_to};
pub(crate) use cards::{cards_seen, may_see_card};
pub(crate) use files::{
    file_uploaded, forget_released, is_shown, may_download, may_upload, released_files,
    upload_deleted,
};

use crate::{
    Ctx, Error, Module, Result,
    access::{self, Member, Permission, Scope},
    content, stored_id,
};
use aulora_api::{Code, Id, access::Addon, board as api};
use aulora_crypto::scope;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;

pub fn module() -> Module {
    Module::new()
        .migration(
            900,
            "board",
            include_str!("../../migrations/0900_board.sql"),
        )
        .migration(
            901,
            "comment revisions",
            include_str!("../../migrations/0901_comment_revisions.sql"),
        )
        .migration(
            902,
            "card changes",
            include_str!("../../migrations/0902_card_changes.sql"),
        )
        .sealed("boards", "content", scope::BOARD, "id")
        .sealed("cards", "content", scope::BOARD_CARD, "id")
        .sealed("card_comments", "body", scope::BOARD_COMMENT, "id")
        .sealed("card_activity", "body", scope::BOARD_ACTIVITY, "id")
        .stream::<stream::Boards>()
        .stream::<stream::Board>()
        .stream::<stream::Card>()
        .job::<purge::PurgeCard>()
        .job::<purge::PurgeBoard>()
        .cleanup::<timer::Standing>()
        .import::<import::Boards>()
        .import::<import::Files>()
        .import::<import::Cards>()
        .import::<import::Comments>()
        .import::<import::ActivityLines>()
        .import_check::<import::Visible>()
        .command::<api::CreateBoard>()
        .command::<api::UpdateBoard>()
        .command::<api::ShareBoard>()
        .command::<api::ArchiveBoard>()
        .command::<api::DeleteBoard>()
        .command::<api::CreateCard>()
        .command::<api::UpdateCard>()
        .command::<api::MoveCard>()
        .command::<api::ArchiveCard>()
        .command::<api::DeleteCard>()
        .command::<api::StartTimer>()
        .command::<api::StopTimer>()
        .command::<api::AttachFile>()
        .command::<api::DetachFile>()
        .command::<api::AddComment>()
        .command::<api::EditComment>()
        .command::<api::DeleteComment>()
        .query::<api::GetCard>()
        .query::<api::CardTitles>()
        .query::<api::Comments>()
        .query::<api::SearchCards>()
}

/// The sealed part of a board, in the form of 1.x.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Texts {
    name: String,
    description: String,
    columns: Vec<api::Column>,
    labels: Vec<api::Label>,
}

struct Board {
    id: Id,
    content: String,
    private: bool,
    creator: Id,
    archived: bool,
    created_at: i64,
    updated_at: i64,
    revision: i64,
    members: Vec<Id>,
}

impl Board {
    /// The members of a private board and whoever manages boards, as in 1.x.
    fn shows(&self, member: &Member) -> bool {
        !self.private
            || self.members.contains(member.user())
            || member.has(Permission::ManageKanban)
    }

    fn texts(&self, state: &crate::State) -> Option<Texts> {
        content::open_json(state, scope::BOARD, &self.id, &self.content)
    }

    /// Refuses to change an archived board.
    fn active(&self) -> Result<()> {
        if self.archived {
            return Err(Error::new(
                Code::Denied,
                "This board is archived. Restore it first.",
            ));
        }
        Ok(())
    }
}

type Row = (
    String,
    String,
    bool,
    String,
    bool,
    i64,
    i64,
    i64,
    Vec<String>,
);

/// Those of `wanted` that exist, or all boards without it, oldest first.
async fn load_boards(db: &mut PgConnection, wanted: Option<&[String]>) -> Result<Vec<Board>> {
    sqlx::query_as::<_, Row>(
        "SELECT b.id, b.content, b.private, b.creator, b.archived, b.created_at, b.updated_at,
            b.revision, ARRAY(SELECT user_id FROM board_members m WHERE m.board_id = b.id
                ORDER BY user_id)
         FROM boards b WHERE b.deleted_at IS NULL AND ($1::text[] IS NULL OR b.id = ANY($1))
         ORDER BY b.created_at, b.id",
    )
    .bind(wanted)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(id, content, private, creator, archived, created_at, updated_at, revision, members)| {
            Ok(Board {
                id: stored_id(id)?,
                content,
                private,
                creator: stored_id(creator)?,
                archived,
                created_at,
                updated_at,
                revision,
                members: members.into_iter().map(stored_id).collect::<Result<_>>()?,
            })
        },
    )
    .collect()
}

async fn load_board(db: &mut PgConnection, board: &Id) -> Result<Option<Board>> {
    let wanted = [board.to_string()];
    Ok(load_boards(db, Some(&wanted)).await?.pop())
}

/// Who asks, if they may use boards at all.
async fn viewer(db: &mut PgConnection, user: &Id, now: i64) -> Result<Member> {
    let scope = Scope::Workspace;
    let member = access::allowed(db, user, Permission::ViewKanban, &scope, now).await?;
    access::require_addon(db, Addon::Kanban).await?;
    Ok(member)
}

/// A board that this person may see.
async fn see(db: &mut PgConnection, user: &Id, board: &Id, now: i64) -> Result<(Member, Board)> {
    let member = viewer(db, user, now).await?;
    let board = load_board(db, board)
        .await?
        .filter(|board| board.shows(&member))
        .ok_or_else(Error::not_found)?;
    Ok((member, board))
}

/// Opens a command that needs no board yet.
async fn start(ctx: &mut Ctx, permission: Permission) -> Result<Member> {
    let (user, now) = (ctx.user()?, ctx.now);
    let (db, scope) = (ctx.db(), Scope::Workspace);
    let member = access::require(db, &user, permission, &scope, now).await?;
    if !member.has(Permission::ViewKanban) {
        return Err(Error::denied());
    }
    access::require_addon(db, Addon::Kanban).await?;
    Ok(member)
}

/// Opens a command on one board and holds it until the commit. A board that the
/// caller can't see is missing, whatever else they may do.
async fn enter(ctx: &mut Ctx, board: &Id, permission: Permission) -> Result<(Member, Board)> {
    let (user, now) = (ctx.user()?, ctx.now);
    start(ctx, Permission::ViewKanban).await?;
    // Read it only after the wait, because its members aren't in the locked row.
    sqlx::query("SELECT 1 FROM boards WHERE id = $1 FOR UPDATE")
        .bind(board.as_str())
        .execute(ctx.db())
        .await?;
    let (member, board) = see(ctx.db(), &user, board, now).await?;
    demand(ctx, permission).await?;
    Ok((member, board))
}

/// One more permission in a command that has already entered.
async fn demand(ctx: &mut Ctx, permission: Permission) -> Result<()> {
    let (user, now) = (ctx.user()?, ctx.now);
    access::allowed(ctx.db(), &user, permission, &Scope::Workspace, now).await?;
    Ok(())
}

const BOARDS: &str = "boards";

fn board_stream(board: &Id) -> String {
    format!("board:{board}")
}
fn card_stream(card: &Id) -> String {
    format!("card:{card}")
}

fn board_changed(ctx: &mut Ctx, board: &Id) {
    ctx.emit(BOARDS, "board", json!({"id": board}));
    ctx.emit(board_stream(board), "board", json!({}));
}

fn card_changed(ctx: &mut Ctx, board: &Id, card: &Id) {
    ctx.emit(board_stream(board), "card", json!({"id": card}));
    ctx.emit(card_stream(card), "card", json!({}));
}

fn column_changed(ctx: &mut Ctx, board: &Id, column: &str) {
    ctx.emit(board_stream(board), "column", json!({"id": column}));
}

/// Adds a line to what happened to a card. The words are those of 1.x, so old
/// and new lines read alike.
async fn activity(ctx: &mut Ctx, card: &Id, body: &str) -> Result<()> {
    let (id, actor, now) = (ctx.new_id(), ctx.user()?, ctx.now);
    let sealed = content::seal(&ctx.state, scope::BOARD_ACTIVITY, &id, body)?;
    sqlx::query(
        "INSERT INTO card_activity (id, card_id, actor, body, at) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.as_str())
    .bind(card.as_str())
    .bind(actor.as_str())
    .bind(sealed)
    .bind(now)
    .execute(ctx.db())
    .await?;
    ctx.emit(card_stream(card), "activity", json!({"id": id}));
    Ok(())
}

fn texts_of(ids: &[Id]) -> Vec<String> {
    ids.iter().map(Id::to_string).collect()
}

/// Refuses repeated IDs and too many of them.
fn distinct<'a>(ids: impl Iterator<Item = &'a str>, max: usize, what: &str) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(Error::invalid(format!("{what} are listed twice.")));
        }
    }
    if seen.len() > max {
        return Err(Error::invalid(format!("{what}: at most {max}.")));
    }
    Ok(())
}

/// Refuses anyone who isn't a member of the workspace now.
async fn check_people(ctx: &mut Ctx, people: &[Id]) -> Result<()> {
    let now = ctx.now;
    let found = access::members_among(ctx.db(), &texts_of(people), now).await?;
    if found.len() == people.len() {
        Ok(())
    } else {
        Err(Error::invalid("Someone there isn't a member any more."))
    }
}
