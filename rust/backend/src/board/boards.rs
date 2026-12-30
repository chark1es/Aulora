//! Boards themselves: their columns, labels and who sees them.
use super::{
    BOARDS, Board, Texts, activity, board_changed, board_stream, card_changed, check_people,
    distinct, enter, purge::PurgeBoard, start, texts_of, timer,
};
use crate::{
    Ctx, Error, Handle, Result, State,
    access::{Permission, audit, text},
    bots, content, stored_id,
};
use aulora_api::{
    Id,
    board::{
        ArchiveBoard, Board as Whole, BoardSummary, Column, CreateBoard, DeleteBoard, Label,
        MAX_BOARDS, MAX_COLUMNS, MAX_LABELS, MAX_PEOPLE, ShareBoard, UpdateBoard,
    },
};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeMap, HashSet};

const MAX_DESCRIPTION: usize = 5000;

pub(super) fn summary(state: &State, board: &Board) -> BoardSummary {
    BoardSummary {
        id: board.id.clone(),
        name: board.texts(state).unwrap_or_default().name,
        private: board.private,
        archived: board.archived,
        updated_at: board.updated_at,
    }
}

pub(super) fn whole(state: &State, board: Board) -> Whole {
    let texts = board.texts(state);
    let damaged = texts.is_none();
    let texts = texts.unwrap_or_default();
    Whole {
        id: board.id,
        name: texts.name,
        description: texts.description,
        columns: texts.columns,
        labels: texts.labels,
        private: board.private,
        members: board.members,
        creator: board.creator,
        archived: board.archived,
        created_at: board.created_at,
        updated_at: board.updated_at,
        revision: board.revision,
        damaged,
    }
}

fn usual_columns() -> Vec<Column> {
    [
        ("backlog", "Backlog"),
        ("todo", "To do"),
        ("progress", "In progress"),
        ("done", "Done"),
    ]
    .map(|(id, name)| Column {
        id: id.into(),
        name: name.into(),
        wip_limit: None,
    })
    .into()
}

async fn save_members(ctx: &mut Ctx, board: &Id, members: &[Id]) -> Result<()> {
    sqlx::query("DELETE FROM board_members WHERE board_id = $1 AND user_id <> ALL($2)")
        .bind(board.as_str())
        .bind(texts_of(members))
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "INSERT INTO board_members SELECT $1, u FROM unnest($2::text[]) u ON CONFLICT DO NOTHING",
    )
    .bind(board.as_str())
    .bind(texts_of(members))
    .execute(ctx.db())
    .await?;
    Ok(())
}

impl Handle for CreateBoard {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let creator = start(ctx, Permission::ManageKanban).await?;
        let name = text(&self.name, "The name", 120, false)?;
        distinct(self.members.iter().map(Id::as_str), MAX_PEOPLE, "Members")?;
        check_people(ctx, &self.members).await?;
        // Two at once must not both take the last place.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('boards', 0))")
            .execute(ctx.db())
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM boards WHERE deleted_at IS NULL")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_BOARDS as i64 {
            return Err(Error::conflict(format!(
                "The workspace already has {MAX_BOARDS} boards."
            )));
        }
        let (id, now) = (ctx.new_id(), ctx.now);
        let texts = Texts {
            name,
            description: String::new(),
            columns: usual_columns(),
            labels: Vec::new(),
        };
        let sealed = content::seal_json(&ctx.state, scope::BOARD, &id, &texts)?;
        sqlx::query(
            "INSERT INTO boards (id, content, private, creator, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $5)",
        )
        .bind(id.as_str())
        .bind(sealed)
        .bind(self.private)
        .bind(creator.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        let mut members = self.members;
        if !members.contains(creator.user()) {
            members.push(creator.user().clone());
        }
        save_members(ctx, &id, &members).await?;
        bots::shared(ctx, &[], &members).await?;
        board_changed(ctx, &id);
        let metadata = json!({"private": self.private});
        audit(ctx, "kanban.createBoard", Some(&id), metadata).await?;
        Ok(id)
    }
}

fn check_revision(board: &Board, revision: i64) -> Result<()> {
    if board.revision == revision {
        return Ok(());
    }
    Err(Error::conflict(
        "Someone else changed this board. Look at its settings again.",
    ))
}

/// The rule for new IDs of columns and labels. An older one may look different.
fn check_new_id(id: &str) -> Result<()> {
    let valid = (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(Error::invalid("That isn't an ID for a column or a label."))
    }
}

fn check_columns(before: &[Column], after: Vec<Column>) -> Result<Vec<Column>> {
    if after.is_empty() {
        return Err(Error::invalid("A board needs at least one column."));
    }
    distinct(after.iter().map(|c| c.id.as_str()), MAX_COLUMNS, "Columns")?;
    after
        .into_iter()
        .map(|column| {
            if before.contains(&column) {
                return Ok(column);
            }
            if !before.iter().any(|old| old.id == column.id) {
                check_new_id(&column.id)?;
            }
            if column
                .wip_limit
                .is_some_and(|max| !(1..=500).contains(&max))
            {
                return Err(Error::invalid("A limit is a number from 1 to 500."));
            }
            Ok(Column {
                name: text(&column.name, "The name of a column", 80, false)?,
                ..column
            })
        })
        .collect()
}

fn check_labels(before: &[Label], after: Vec<Label>) -> Result<Vec<Label>> {
    distinct(after.iter().map(|l| l.id.as_str()), MAX_LABELS, "Labels")?;
    after
        .into_iter()
        .map(|label| {
            if before.contains(&label) {
                return Ok(label);
            }
            if !before.iter().any(|old| old.id == label.id) {
                check_new_id(&label.id)?;
            }
            Ok(Label {
                name: text(&label.name, "The name of a label", 50, false)?,
                color: content::color(&label.color)?,
                id: label.id,
            })
        })
        .collect()
}

/// Cards must not point at a column or a label that is gone. Archived ones count.
async fn check_unused(ctx: &mut Ctx, board: &Id, texts: &Texts) -> Result<()> {
    let columns: Vec<&str> = texts.columns.iter().map(|c| c.id.as_str()).collect();
    let labels: Vec<&str> = texts.labels.iter().map(|l| l.id.as_str()).collect();
    let (column, label): (bool, bool) = sqlx::query_as(
        "SELECT coalesce(bool_or(column_id <> ALL($2)), false),
            coalesce(bool_or(NOT label_ids <@ $3), false) FROM cards WHERE board_id = $1",
    )
    .bind(board.as_str())
    .bind(columns)
    .bind(labels)
    .fetch_one(ctx.db())
    .await?;
    if column {
        return Err(Error::conflict(
            "That column still has cards, or archived ones. Move them first.",
        ));
    }
    if label {
        return Err(Error::conflict(
            "Cards still use that label. Take it off them first.",
        ));
    }
    Ok(())
}

impl Handle for UpdateBoard {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let (_, board) = enter(ctx, &self.board, Permission::ManageKanban).await?;
        board.active()?;
        check_revision(&board, self.revision)?;
        let mut texts = board.texts(&ctx.state).ok_or_else(content::unreadable)?;
        if let Some(name) = &self.name {
            texts.name = text(name, "The name", 120, false)?;
        }
        if let Some(description) = self.description {
            content::limit(&description, "The description", MAX_DESCRIPTION)?;
            texts.description = description;
        }
        if let Some(columns) = self.columns {
            texts.columns = check_columns(&texts.columns, columns)?;
        }
        if let Some(labels) = self.labels {
            texts.labels = check_labels(&texts.labels, labels)?;
        }
        check_unused(ctx, &board.id, &texts).await?;
        let now = ctx.now;
        let sealed = content::seal_json(&ctx.state, scope::BOARD, &board.id, &texts)?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE boards SET content = $2, updated_at = greatest(updated_at, $3),
                revision = revision + 1 WHERE id = $1 RETURNING revision",
        )
        .bind(board.id.as_str())
        .bind(sealed)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        board_changed(ctx, &board.id);
        audit(ctx, "kanban.updateBoard", Some(&board.id), json!({})).await?;
        Ok(revision)
    }
}

/// Takes everyone off the cards who isn't on the private board, as in 1.x.
async fn drop_assignees(ctx: &mut Ctx, board: &Id, members: &[Id]) -> Result<()> {
    let now = ctx.now;
    let cards: Vec<String> = sqlx::query_scalar(
        "UPDATE cards SET revision = revision + 1, updated_at = greatest(updated_at, $3),
            assignees = ARRAY(SELECT a FROM unnest(assignees) WITH ORDINALITY AS u(a, place)
                WHERE a = ANY($2) ORDER BY place)
         WHERE board_id = $1 AND NOT assignees <@ $2 RETURNING id",
    )
    .bind(board.as_str())
    .bind(texts_of(members))
    .bind(now)
    .fetch_all(ctx.db())
    .await?;
    for card in cards {
        let card = stored_id(card)?;
        card_changed(ctx, board, &card);
        let line = "Removed assignees after board membership changed";
        activity(ctx, &card, line).await?;
    }
    Ok(())
}

/// Private boards that name the bot and not the other one.
pub(crate) async fn closed_to(db: &mut PgConnection, bot: &Id, other: &Id) -> Result<HashSet<Id>> {
    sqlx::query_scalar::<_, String>(
        "SELECT m.board_id FROM board_members m JOIN boards b ON b.id = m.board_id
         WHERE m.user_id = $1 AND b.private AND b.deleted_at IS NULL AND NOT EXISTS (
            SELECT 1 FROM board_members o WHERE o.board_id = m.board_id AND o.user_id = $2)",
    )
    .bind(bot.as_str())
    .bind(other.as_str())
    .fetch_all(db)
    .await?
    .into_iter()
    .map(stored_id)
    .collect()
}

/// A bot leaves these private boards, because it serves somebody from now on who isn't on them.
/// The caller holds policy alone.
pub(crate) async fn bot_leaves(ctx: &mut Ctx, bot: &Id, boards: &[Id]) -> Result<()> {
    let now = ctx.now;
    for board in boards {
        sqlx::query(
            "UPDATE boards SET updated_at = greatest(updated_at, $2), revision = revision + 1
             WHERE id = $1",
        )
        .bind(board.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        sqlx::query("DELETE FROM board_members WHERE board_id = $1 AND user_id = $2")
            .bind(board.as_str())
            .bind(bot.as_str())
            .execute(ctx.db())
            .await?;
        let left: Vec<String> =
            sqlx::query_scalar("SELECT user_id FROM board_members WHERE board_id = $1")
                .bind(board.as_str())
                .fetch_all(ctx.db())
                .await?;
        let left = left
            .into_iter()
            .map(stored_id)
            .collect::<Result<Vec<_>>>()?;
        drop_assignees(ctx, board, &left).await?;
        ctx.emit(BOARDS, "board", json!({"id": board, "gone": [bot]}));
        ctx.emit(board_stream(board), "board", json!({}));
        let metadata = json!({"private": true, "added": [], "removed": [bot]});
        audit(ctx, "kanban.updateBoard", Some(board), metadata).await?;
    }
    // Its streams there close, and its timers stop.
    ctx.access_changed(Some(bot));
    Ok(())
}

impl Handle for ShareBoard {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let (_, board) = enter(ctx, &self.board, Permission::ManageKanban).await?;
        board.active()?;
        check_revision(&board, self.revision)?;
        distinct(self.members.iter().map(Id::as_str), MAX_PEOPLE, "Members")?;
        // Someone who has left the workspace may stay on the list.
        let before: HashSet<&Id> = board.members.iter().collect();
        let after: HashSet<&Id> = self.members.iter().collect();
        let added: Vec<Id> = after.difference(&before).map(|id| (*id).clone()).collect();
        let removed: Vec<Id> = before.difference(&after).map(|id| (*id).clone()).collect();
        check_people(ctx, &added).await?;
        save_members(ctx, &board.id, &self.members).await?;
        let now = ctx.now;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE boards SET private = $2, updated_at = greatest(updated_at, $3),
                revision = revision + 1 WHERE id = $1 RETURNING revision",
        )
        .bind(board.id.as_str())
        .bind(self.private)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        if self.private {
            drop_assignees(ctx, &board.id, &self.members).await?;
        }
        // An open board was there for all of them.
        let named = if board.private {
            &board.members
        } else {
            &self.members
        };
        bots::shared(ctx, named, &self.members).await?;
        // Who learns from the event that the board is gone for them.
        let gone = match (self.private, board.private) {
            (true, false) => json!(true),
            (true, true) => json!(removed),
            (false, _) => json!([]),
        };
        ctx.emit(BOARDS, "board", json!({"id": board.id, "gone": gone}));
        ctx.emit(board_stream(&board.id), "board", json!({}));
        if self.private {
            if board.private {
                for user in &removed {
                    ctx.access_changed(Some(user));
                }
            } else {
                ctx.access_changed(None);
            }
        }
        let metadata = json!({"private": self.private, "added": added, "removed": removed});
        audit(ctx, "kanban.updateBoard", Some(&board.id), metadata).await?;
        Ok(revision)
    }
}

impl Handle for ArchiveBoard {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (_, board) = enter(ctx, &self.board, Permission::ManageKanban).await?;
        if board.archived == self.archived {
            return Ok(());
        }
        if self.archived {
            timer::stop_board(ctx, &board.id).await?;
        }
        let now = ctx.now;
        sqlx::query(
            "UPDATE boards SET archived = $2, updated_at = greatest(updated_at, $3) WHERE id = $1",
        )
        .bind(board.id.as_str())
        .bind(self.archived)
        .bind(now)
        .execute(ctx.db())
        .await?;
        board_changed(ctx, &board.id);
        let action = if self.archived {
            "kanban.archiveBoard"
        } else {
            "kanban.restoreBoard"
        };
        audit(ctx, action, Some(&board.id), json!({})).await
    }
}

/// Refuses to delete a card that the person didn't see, or something in one that came since. The
/// board is held, so nothing more comes.
async fn check_seen(ctx: &mut Ctx, board: &Id, seen: BTreeMap<Id, i64>) -> Result<()> {
    let (cards, changes): (Vec<String>, Vec<i64>) = seen
        .into_iter()
        .map(|(card, changes)| (card.to_string(), changes))
        .unzip();
    let is_more: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM cards c
            LEFT JOIN unnest($2::text[], $3::bigint[]) AS s(id, changes) ON s.id = c.id
            WHERE c.board_id = $1 AND s.changes IS DISTINCT FROM c.changes)",
    )
    .bind(board.as_str())
    .bind(cards)
    .bind(changes)
    .fetch_one(ctx.db())
    .await?;
    if is_more {
        return Err(content::unseen());
    }
    Ok(())
}

impl Handle for DeleteBoard {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (_, board) = enter(ctx, &self.board, Permission::ManageKanban).await?;
        content::as_seen(self.revision, board.revision)?;
        if let Some(seen) = self.cards {
            check_seen(ctx, &board.id, seen).await?;
        }
        timer::stop_board(ctx, &board.id).await?;
        let now = ctx.now;
        // From here on nobody can see it. The rest goes in batches.
        sqlx::query("UPDATE boards SET deleted_at = $2, archived = true WHERE id = $1")
            .bind(board.id.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        let purge = PurgeBoard {
            board: board.id.clone(),
        };
        ctx.enqueue(&purge, Some(board.id.as_str()), now).await?;
        let gone = if board.private {
            json!(board.members)
        } else {
            json!(true)
        };
        ctx.emit(BOARDS, "board", json!({"id": board.id, "gone": gone}));
        // Closes the streams of the board and of every card on it.
        ctx.access_changed(None);
        audit(ctx, "kanban.deleteBoard", Some(&board.id), json!({})).await
    }
}
