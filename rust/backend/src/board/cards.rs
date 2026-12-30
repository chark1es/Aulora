//! Cards: their fields, their places and their end.
use super::{
    Board, activity, board_stream, card_changed, check_people, column_changed, distinct, files,
    load_boards,
    notices::{self, Kind},
    purge::PurgeCard,
    see, texts_of, timer, viewer,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View,
    access::{Member, Permission, audit, text},
    content, notifications, stored_id,
};
use aulora_api::{
    Code, Id,
    board::{
        ArchiveCard, Card as Whole, CardSummary, CardTitle, CardTitles, ChecklistItem, CreateCard,
        DeleteCard, GetCard, Link, LinkKind, MAX_CARDS, MAX_CHECKLIST, MAX_LABELS, MAX_LINKS,
        MAX_NOTES, MAX_PEOPLE, MAX_TITLES, MoveCard, Priority, Running, Timer, UpdateCard,
        github_link,
    },
};
use aulora_crypto::scope;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{AssertSqlSafe, FromRow, PgConnection, Row as _, postgres::PgRow};
use std::collections::HashSet;

/// The latest time that a date in a browser can hold.
const MAX_DATE: i64 = 8_640_000_000_000_000;
/// A year.
const MAX_ESTIMATE: f64 = 525_600.0;

/// The sealed part of a card, in the form of 1.x. `links` is new.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Texts {
    pub title: String,
    pub notes: String,
    pub checklist: Vec<ChecklistItem>,
    pub github_links: Vec<String>,
    #[serde(default)]
    pub links: Vec<Link>,
}

pub(super) struct Card {
    pub id: Id,
    pub board: Id,
    content: String,
    column: String,
    position: i32,
    labels: Vec<String>,
    assignees: Vec<Id>,
    priority: Priority,
    start_at: Option<i64>,
    due_at: Option<i64>,
    estimate_minutes: Option<f64>,
    creator: Id,
    archived: bool,
    tracked_ms: i64,
    pub timer_user: Option<Id>,
    timer_since: Option<i64>,
    created_at: i64,
    updated_at: i64,
    revision: i64,
    changes: i64,
    files: Vec<Id>,
}

/// Follow it with a condition on `c` and, if it matters, an order.
pub(super) const SELECT: &str = "SELECT c.id, c.board_id, c.content, c.column_id, c.position,
    c.label_ids, c.assignees, c.priority, c.start_at, c.due_at, c.estimate_minutes, c.creator,
    c.archived, c.tracked_ms, c.timer_user, c.timer_since, c.created_at, c.updated_at, c.revision,
    c.changes,
    ARRAY(SELECT f.file_id FROM card_files f WHERE f.card_id = c.id ORDER BY f.place) AS files
    FROM cards c";

fn id(row: &PgRow, column: &str) -> sqlx::Result<Id> {
    known(row.try_get(column)?)
}

fn known(value: String) -> sqlx::Result<Id> {
    Id::new(value).ok_or_else(|| sqlx::Error::Decode("a stored ID is malformed".into()))
}

impl FromRow<'_, PgRow> for Card {
    fn from_row(row: &PgRow) -> sqlx::Result<Self> {
        let list = |column: &str| -> sqlx::Result<Vec<Id>> {
            let ids: Vec<String> = row.try_get(column)?;
            ids.into_iter().map(known).collect()
        };
        let timer_user: Option<String> = row.try_get("timer_user")?;
        Ok(Self {
            id: id(row, "id")?,
            board: id(row, "board_id")?,
            content: row.try_get("content")?,
            column: row.try_get("column_id")?,
            position: row.try_get("position")?,
            labels: row.try_get("label_ids")?,
            assignees: list("assignees")?,
            priority: priority(row.try_get("priority")?),
            start_at: row.try_get("start_at")?,
            due_at: row.try_get("due_at")?,
            estimate_minutes: row.try_get("estimate_minutes")?,
            creator: id(row, "creator")?,
            archived: row.try_get("archived")?,
            tracked_ms: row.try_get("tracked_ms")?,
            timer_user: timer_user.map(known).transpose()?,
            timer_since: row.try_get("timer_since")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            revision: row.try_get("revision")?,
            changes: row.try_get("changes")?,
            files: list("files")?,
        })
    }
}

/// The table allows no other names.
fn priority(name: &str) -> Priority {
    match name {
        "low" => Priority::Low,
        "medium" => Priority::Medium,
        "high" => Priority::High,
        "urgent" => Priority::Urgent,
        _ => Priority::None,
    }
}

pub(super) fn priority_name(priority: Priority) -> &'static str {
    match priority {
        Priority::None => "none",
        Priority::Low => "low",
        Priority::Medium => "medium",
        Priority::High => "high",
        Priority::Urgent => "urgent",
    }
}

impl Card {
    pub fn texts(&self, state: &State) -> Option<Texts> {
        content::open_json(state, scope::BOARD_CARD, &self.id, &self.content)
    }

    /// Refuses to change an archived card.
    pub fn active(&self) -> Result<()> {
        if self.archived {
            return Err(Error::new(
                Code::Denied,
                "This card is archived. Restore it first.",
            ));
        }
        Ok(())
    }

    /// The last change and the ID, which is the order of a search.
    pub fn place(&self) -> (i64, String) {
        (self.updated_at, self.id.to_string())
    }

    /// Whoever should hear of a comment: the people on the card and its author.
    pub fn followers(&self) -> Vec<Id> {
        let mut people = self.assignees.clone();
        people.push(self.creator.clone());
        people
    }
}

pub(super) fn summary(card: Card, texts: Option<&Texts>) -> CardSummary {
    let damaged = texts.is_none();
    let empty = Texts::default();
    let texts = texts.unwrap_or(&empty);
    CardSummary {
        id: card.id,
        column: card.column,
        title: texts.title.clone(),
        priority: card.priority,
        labels: card.labels,
        assignees: card.assignees,
        start_at: card.start_at,
        due_at: card.due_at,
        estimate_minutes: card.estimate_minutes,
        has_notes: !texts.notes.trim().is_empty(),
        checklist_done: texts.checklist.iter().filter(|item| item.done).count(),
        checklist_total: texts.checklist.len(),
        links: texts.links.len() + texts.github_links.len(),
        files: card.files.len(),
        timer: Timer {
            tracked_ms: card.tracked_ms,
            running: card
                .timer_user
                .zip(card.timer_since)
                .map(|(user, since)| Running { user, since }),
        },
        archived: card.archived,
        creator: card.creator,
        created_at: card.created_at,
        updated_at: card.updated_at,
        revision: card.revision,
        changes: card.changes,
        damaged,
    }
}

pub(super) fn whole(state: &State, card: Card) -> Whole {
    let texts = card.texts(state);
    let (board, files) = (card.board.clone(), card.files.clone());
    let summary = summary(card, texts.as_ref());
    let texts = texts.unwrap_or_default();
    Whole {
        board,
        summary,
        notes: texts.notes,
        checklist: texts.checklist,
        github_links: texts.github_links,
        links: texts.links,
        files,
    }
}

pub(super) async fn load(db: &mut PgConnection, wanted: &[Id]) -> Result<Vec<Card>> {
    let sql = format!("{SELECT} WHERE c.id = ANY($1)");
    Ok(sqlx::query_as(AssertSqlSafe(sql))
        .bind(texts_of(wanted))
        .fetch_all(db)
        .await?)
}

/// Every card of a board, each column from top to bottom.
pub(super) async fn of_board(db: &mut PgConnection, board: &Id) -> Result<Vec<Card>> {
    let sql = format!(
        "{SELECT} WHERE c.board_id = $1 ORDER BY c.column_id, c.position, c.created_at, c.id"
    );
    Ok(sqlx::query_as(AssertSqlSafe(sql))
        .bind(board.as_str())
        .fetch_all(db)
        .await?)
}

/// A card never changes its board.
async fn board_of(db: &mut PgConnection, card: &Id) -> Result<Option<Id>> {
    let board: Option<String> = sqlx::query_scalar("SELECT board_id FROM cards WHERE id = $1")
        .bind(card.as_str())
        .fetch_optional(db)
        .await?;
    board.map(stored_id).transpose()
}

/// A card that this person may see.
pub(super) async fn look(
    db: &mut PgConnection,
    user: &Id,
    card: &Id,
    now: i64,
) -> Result<(Member, Board, Card)> {
    let Some(board) = board_of(db, card).await? else {
        // Someone without any board must not learn which IDs exist.
        viewer(db, user, now).await?;
        return Err(Error::not_found());
    };
    let (member, board) = see(db, user, &board, now).await?;
    let found = load(db, std::slice::from_ref(card)).await?.pop();
    Ok((member, board, found.ok_or_else(Error::not_found)?))
}

/// The same question for a notice about a card.
pub(crate) async fn may_see_card(
    db: &mut PgConnection,
    user: &Id,
    card: &Id,
    now: i64,
) -> Result<()> {
    look(db, user, card, now).await.map(drop)
}

/// Those of these cards that this person may see now.
pub(crate) async fn cards_seen(
    db: &mut PgConnection,
    user: &Id,
    cards: &[Id],
    now: i64,
) -> Result<HashSet<Id>> {
    let member = viewer(db, user, now).await?;
    let found: Vec<(String, String)> =
        sqlx::query_as("SELECT id, board_id FROM cards WHERE id = ANY($1)")
            .bind(texts_of(cards))
            .fetch_all(&mut *db)
            .await?;
    let mut boards: Vec<String> = found.iter().map(|(_, board)| board.clone()).collect();
    boards.sort_unstable();
    boards.dedup();
    let boards = load_boards(db, Some(&boards)).await?.into_iter();
    let shown: HashSet<String> = boards
        .filter(|board| board.shows(&member))
        .map(|board| board.id.to_string())
        .collect();
    found
        .into_iter()
        .filter(|(_, board)| shown.contains(board))
        .map(|(card, _)| stored_id(card))
        .collect()
}

/// Opens a command on one card and holds its board.
pub(super) async fn enter(
    ctx: &mut Ctx,
    card: &Id,
    permission: Permission,
) -> Result<(Member, Board, Card)> {
    let (user, now) = (ctx.user()?, ctx.now);
    let Some(board) = board_of(ctx.db(), card).await? else {
        viewer(ctx.db(), &user, now).await?;
        return Err(Error::not_found());
    };
    let (member, board) = super::enter(ctx, &board, permission).await?;
    // It may have been deleted during the wait.
    let found = load(ctx.db(), std::slice::from_ref(card)).await?.pop();
    Ok((member, board, found.ok_or_else(Error::not_found)?))
}

/// Opens a command that changes a card, which nothing archived allows.
pub(super) async fn edit(ctx: &mut Ctx, card: &Id) -> Result<(Member, Board, Card)> {
    let (member, board, card) = enter(ctx, card, Permission::EditKanban).await?;
    board.active()?;
    card.active()?;
    Ok((member, board, card))
}

/// The cards of a column that aren't archived, from top to bottom.
pub(super) async fn order(
    db: &mut PgConnection,
    board: &Id,
    column: &str,
) -> Result<Vec<(String, i32)>> {
    Ok(sqlx::query_as(
        "SELECT id, position FROM cards WHERE board_id = $1 AND column_id = $2 AND NOT archived
         ORDER BY position, created_at, id",
    )
    .bind(board.as_str())
    .bind(column)
    .fetch_all(db)
    .await?)
}

/// Numbers a column anew, so that every card has a place of its own.
async fn arrange(ctx: &mut Ctx, column: &str, cards: Vec<String>) -> Result<()> {
    sqlx::query(
        "UPDATE cards c SET column_id = $1, position = o.place - 1
         FROM unnest($2::text[]) WITH ORDINALITY AS o(id, place)
         WHERE c.id = o.id AND (c.column_id, c.position) IS DISTINCT FROM ($1, o.place - 1)",
    )
    .bind(column)
    .bind(cards)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Refuses one more card in a column that is full. The board is held, so two
/// people can't both take the last place.
fn check_limit(board: &super::Texts, column: &str, held: usize) -> Result<()> {
    let limit = board
        .columns
        .iter()
        .find(|c| c.id == column)
        .ok_or_else(|| Error::conflict("That column is gone."))?
        .wip_limit;
    if limit.is_some_and(|limit| held >= limit as usize) {
        return Err(Error::conflict("That column is full."));
    }
    Ok(())
}

/// Something about the card changed that isn't one of its fields.
pub(super) async fn touched(ctx: &mut Ctx, card: &Card) -> Result<()> {
    let now = ctx.now;
    sqlx::query("UPDATE cards SET updated_at = greatest(updated_at, $2) WHERE id = $1")
        .bind(card.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    card_changed(ctx, &card.board, &card.id);
    Ok(())
}

/// The same for something that would be lost with the card, such as a comment. Whoever was asked
/// before that whether to delete the card or its board hasn't agreed to lose this.
pub(super) async fn added(ctx: &mut Ctx, card: &Card) -> Result<()> {
    sqlx::query("UPDATE cards SET changes = changes + 1 WHERE id = $1")
        .bind(card.id.as_str())
        .execute(ctx.db())
        .await?;
    touched(ctx, card).await
}

impl Handle for CreateCard {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (member, board) = super::enter(ctx, &self.board, Permission::EditKanban).await?;
        board.active()?;
        let title = text(&self.title, "The title", 200, false)?;
        let github_links: Vec<String> = self.github_link.into_iter().collect();
        check_github(&github_links)?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM cards WHERE board_id = $1")
            .bind(board.id.as_str())
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_CARDS as i64 {
            return Err(Error::conflict(format!(
                "This board already has {MAX_CARDS} cards, with the archived ones."
            )));
        }
        let texts = board.texts(&ctx.state).ok_or_else(content::unreadable)?;
        let held = order(ctx.db(), &board.id, &self.column).await?;
        check_limit(&texts, &self.column, held.len())?;
        let position = held.last().map_or(0, |(_, position)| position + 1);
        let (id, now) = (ctx.new_id(), ctx.now);
        let texts = Texts {
            title,
            github_links,
            ..Texts::default()
        };
        let sealed = content::seal_json(&ctx.state, scope::BOARD_CARD, &id, &texts)?;
        sqlx::query(
            "INSERT INTO cards (id, board_id, content, column_id, position, creator, created_at,
                updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
        )
        .bind(id.as_str())
        .bind(board.id.as_str())
        .bind(sealed)
        .bind(&self.column)
        .bind(position)
        .bind(member.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        card_changed(ctx, &board.id, &id);
        column_changed(ctx, &board.id, &self.column);
        activity(ctx, &id, "Created card").await?;
        Ok(id)
    }
}

fn check_github(links: &[String]) -> Result<()> {
    if links.len() > MAX_LINKS || links.iter().any(|url| github_link(url).is_none()) {
        return Err(Error::invalid(format!(
            "Use up to {MAX_LINKS} addresses of GitHub repositories, issues or pull requests."
        )));
    }
    Ok(())
}

fn check_links(links: &[Link]) -> Result<()> {
    let known: HashSet<_> = links
        .iter()
        .map(|link| (link.kind as u8, &link.id))
        .collect();
    if links.len() > MAX_LINKS || known.len() != links.len() {
        return Err(Error::invalid(format!(
            "Use up to {MAX_LINKS} different links."
        )));
    }
    if links
        .iter()
        .any(|link| link.within.is_some() != (link.kind == LinkKind::Message))
    {
        return Err(Error::invalid(
            "A link to a message, and no other, names its channel.",
        ));
    }
    Ok(())
}

fn check_checklist(before: &[ChecklistItem], after: &[ChecklistItem]) -> Result<()> {
    distinct(
        after.iter().map(|item| item.id.as_str()),
        MAX_CHECKLIST,
        "Checklist items",
    )?;
    for item in after {
        // Ticking one off must work, whatever 1.x let people write.
        if before
            .iter()
            .any(|old| old.id == item.id && old.text == item.text)
        {
            continue;
        }
        if item.id.is_empty() || item.id.len() > 100 {
            return Err(Error::invalid("A checklist item has no usable ID."));
        }
        if item.text.trim().is_empty() {
            return Err(Error::invalid("A checklist item can't be empty."));
        }
        content::limit(&item.text, "A checklist item", 500)?;
    }
    Ok(())
}

fn check_dates(start: Option<i64>, due: Option<i64>) -> Result<()> {
    if [start, due]
        .into_iter()
        .flatten()
        .any(|date| !(0..=MAX_DATE).contains(&date))
    {
        return Err(Error::invalid("That date can't be used."));
    }
    if start.zip(due).is_some_and(|(start, due)| start > due) {
        return Err(Error::invalid("The due date is before the start."));
    }
    Ok(())
}

impl Handle for UpdateCard {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let (_, board, card) = edit(ctx, &self.card).await?;
        if card.revision != self.revision {
            return Err(Error::conflict(
                "Someone else changed this card. Compare it with yours before you save.",
            ));
        }
        let mut texts = card.texts(&ctx.state).ok_or_else(content::unreadable)?;
        if let Some(title) = &self.title {
            texts.title = text(title, "The title", 200, false)?;
        }
        if let Some(notes) = self.notes {
            content::limit(&notes, "The description", MAX_NOTES)?;
            texts.notes = notes;
        }
        if let Some(checklist) = self.checklist {
            check_checklist(&texts.checklist, &checklist)?;
            texts.checklist = checklist;
        }
        if let Some(links) = self.github_links {
            check_github(&links)?;
            texts.github_links = links;
        }
        if let Some(links) = self.links {
            check_links(&links)?;
            texts.links = links;
        }
        let labels = self.labels.unwrap_or_else(|| card.labels.clone());
        if labels != card.labels {
            distinct(labels.iter().map(String::as_str), MAX_LABELS, "Labels")?;
            let known = board
                .texts(&ctx.state)
                .ok_or_else(content::unreadable)?
                .labels;
            if !labels.iter().all(|id| known.iter().any(|l| l.id == *id)) {
                return Err(Error::conflict("One of the labels is gone."));
            }
        }
        let assignees = self.assignees.unwrap_or_else(|| card.assignees.clone());
        distinct(assignees.iter().map(Id::as_str), MAX_PEOPLE, "People")?;
        // Someone who has left may stay on a card until somebody removes them.
        let added: Vec<Id> = assignees
            .iter()
            .filter(|id| !card.assignees.contains(id))
            .cloned()
            .collect();
        check_people(ctx, &added).await?;
        if board.private && !added.iter().all(|id| board.members.contains(id)) {
            return Err(Error::invalid(
                "Only members of this private board can have its cards.",
            ));
        }
        let start_at = self.start_at.unwrap_or(card.start_at);
        let due_at = self.due_at.unwrap_or(card.due_at);
        if self.start_at.is_some() || self.due_at.is_some() {
            check_dates(start_at, due_at)?;
        }
        if let Some(Some(estimate)) = self.estimate_minutes
            && !(0.0..=MAX_ESTIMATE).contains(&estimate)
        {
            return Err(Error::invalid(
                "An estimate is between 0 minutes and a year.",
            ));
        }
        let estimate = self.estimate_minutes.unwrap_or(card.estimate_minutes);
        let now = ctx.now;
        let sealed = content::seal_json(&ctx.state, scope::BOARD_CARD, &card.id, &texts)?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE cards SET content = $2, label_ids = $3, assignees = $4, priority = $5,
                start_at = $6, due_at = $7, estimate_minutes = $8,
                updated_at = greatest(updated_at, $9), revision = revision + 1,
                changes = changes + 1
             WHERE id = $1 RETURNING revision",
        )
        .bind(card.id.as_str())
        .bind(sealed)
        .bind(labels)
        .bind(texts_of(&assignees))
        .bind(priority_name(self.priority.unwrap_or(card.priority)))
        .bind(start_at)
        .bind(due_at)
        .bind(estimate)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        card_changed(ctx, &board.id, &card.id);
        activity(ctx, &card.id, "Updated card details").await?;
        notices::tell(ctx, Kind::Assigned, &board, &card.id, None, added).await?;
        Ok(revision)
    }
}

impl Handle for MoveCard {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let (_, board, card) = edit(ctx, &self.card).await?;
        let mut cards: Vec<String> = order(ctx.db(), &board.id, &self.column)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id != card.id.as_str())
            .collect();
        let texts = board.texts(&ctx.state).ok_or_else(content::unreadable)?;
        let elsewhere = card.column != self.column;
        if elsewhere {
            check_limit(&texts, &self.column, cards.len())?;
        }
        let at = match &self.before {
            None => cards.len(),
            Some(next) => cards
                .iter()
                .position(|id| id == next.as_str())
                .ok_or_else(|| Error::conflict("That card isn't in this column any more."))?,
        };
        cards.insert(at, card.id.to_string());
        arrange(ctx, &self.column, cards).await?;
        touched(ctx, &card).await?;
        column_changed(ctx, &board.id, &self.column);
        if elsewhere {
            column_changed(ctx, &board.id, &card.column);
        }
        let name = texts
            .columns
            .into_iter()
            .find(|column| column.id == self.column)
            .map(|column| column.name)
            .unwrap_or_default();
        activity(ctx, &card.id, &format!("Moved to {name}")).await?;
        // Nobody else can change an order before the commit, because the board is held.
        Ok(sqlx::query_scalar(
            "SELECT coalesce((SELECT head FROM stream_heads WHERE stream = $1), streams_from)
             FROM installation",
        )
        .bind(board_stream(&board.id))
        .fetch_one(ctx.db())
        .await?)
    }
}

impl Handle for ArchiveCard {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (_, board, card) = enter(ctx, &self.card, Permission::EditKanban).await?;
        board.active()?;
        if card.archived == self.archived {
            return Ok(());
        }
        if self.archived {
            timer::stop_card(ctx, &card.id).await?;
            set_archived(ctx, &card.id, true).await?;
        } else {
            let held = order(ctx.db(), &board.id, &card.column).await?;
            let texts = board.texts(&ctx.state).ok_or_else(content::unreadable)?;
            check_limit(&texts, &card.column, held.len())?;
            set_archived(ctx, &card.id, false).await?;
            // Back to about where it was.
            let at = held
                .iter()
                .position(|(_, position)| *position >= card.position)
                .unwrap_or(held.len());
            let mut cards: Vec<String> = held.into_iter().map(|(id, _)| id).collect();
            cards.insert(at, card.id.to_string());
            arrange(ctx, &card.column, cards).await?;
        }
        touched(ctx, &card).await?;
        column_changed(ctx, &board.id, &card.column);
        let line = if self.archived {
            "Archived card"
        } else {
            "Restored card"
        };
        activity(ctx, &card.id, line).await
    }
}

async fn set_archived(ctx: &mut Ctx, card: &Id, archived: bool) -> Result<()> {
    sqlx::query("UPDATE cards SET archived = $2 WHERE id = $1")
        .bind(card.as_str())
        .bind(archived)
        .execute(ctx.db())
        .await?;
    Ok(())
}

impl Handle for DeleteCard {
    /// Also from an archived board, as in 1.x.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (_, board, card) = enter(ctx, &self.card, Permission::ManageKanban).await?;
        content::as_seen(self.revision, card.revision)?;
        content::as_seen(self.changes, card.changes)?;
        let files = texts_of(&card.files);
        sqlx::query("DELETE FROM cards WHERE id = $1")
            .bind(card.id.as_str())
            .execute(ctx.db())
            .await?;
        files::release_unused(ctx, files).await?;
        notifications::withdraw(ctx, std::slice::from_ref(&card.id), None).await?;
        let purge = PurgeCard {
            card: card.id.clone(),
        };
        let now = ctx.now;
        ctx.enqueue(&purge, Some(card.id.as_str()), now).await?;
        card_changed(ctx, &board.id, &card.id);
        column_changed(ctx, &board.id, &card.column);
        let metadata = json!({"board": board.id});
        audit(ctx, "kanban.deleteCard", Some(&card.id), metadata).await
    }
}

impl Answer for GetCard {
    async fn run(self, view: &mut View) -> Result<Whole> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let (_, _, card) = look(view.db(), &user, &self.card, now).await?;
        Ok(whole(&state, card))
    }
}

impl Answer for CardTitles {
    async fn run(self, view: &mut View) -> Result<Vec<CardTitle>> {
        if self.cards.len() > MAX_TITLES {
            return Err(Error::invalid("That's too many cards at once."));
        }
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let seen = cards_seen(view.db(), &user, &self.cards, now).await?;
        let seen: Vec<Id> = seen.into_iter().collect();
        let cards = load(view.db(), &seen).await?.into_iter();
        let titles = cards.map(|card| CardTitle {
            title: card.texts(&state).unwrap_or_default().title,
            card: card.id,
            board: card.board,
        });
        Ok(titles.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{
        MAX_SERVER_FRAME, Server,
        board::{Board, BoardSnapshot, Column, Label, MAX_COLUMNS},
    };

    /// A board that is as full as the rules allow must still open.
    #[test]
    fn the_largest_board_fits_in_one_frame() {
        let id = |n: usize| Id::new(format!("{n:032}")).unwrap();
        let name = |n: usize| format!("{n:040}");
        let people: Vec<Id> = (0..MAX_PEOPLE).map(id).collect();
        let columns = (0..MAX_COLUMNS).map(|n| Column {
            id: name(n),
            name: "𝄞".repeat(80),
            wip_limit: Some(500),
        });
        let labels = (0..MAX_LABELS).map(|n| Label {
            id: name(n),
            name: "𝄞".repeat(50),
            color: "#aabbcc".into(),
        });
        let card = CardSummary {
            id: id(0),
            column: name(0),
            title: "𝄞".repeat(200),
            priority: Priority::Medium,
            labels: (0..MAX_LABELS).map(name).collect(),
            assignees: people.clone(),
            start_at: Some(MAX_DATE),
            due_at: Some(MAX_DATE),
            estimate_minutes: Some(1.0 / 3.0),
            has_notes: false,
            checklist_done: MAX_CHECKLIST,
            checklist_total: MAX_CHECKLIST,
            links: MAX_LINKS,
            files: 20,
            timer: Timer {
                tracked_ms: i64::MAX,
                running: Some(Running {
                    user: id(0),
                    since: i64::MAX,
                }),
            },
            archived: false,
            creator: id(0),
            created_at: i64::MAX,
            updated_at: i64::MAX,
            revision: i64::MAX,
            changes: i64::MAX,
            damaged: false,
        };
        let snapshot = BoardSnapshot {
            board: Board {
                id: id(0),
                name: "𝄞".repeat(120),
                description: "𝄞".repeat(5000),
                columns: columns.collect(),
                labels: labels.collect(),
                private: true,
                members: people,
                creator: id(0),
                archived: false,
                created_at: i64::MAX,
                updated_at: i64::MAX,
                revision: i64::MAX,
                damaged: false,
            },
            cards: vec![card; MAX_CARDS],
        };
        let frame = Server::Snapshot {
            stream: "board:x".into(),
            head: i64::MAX,
            data: serde_json::to_value(snapshot).unwrap(),
        };
        let size = serde_json::to_string(&frame).unwrap().len();
        assert!(size < MAX_SERVER_FRAME, "{size}");
    }

    #[test]
    fn links_say_exactly_where_they_lead() {
        let link = |kind, id: &str, within: Option<&str>| Link {
            kind,
            id: Id::new(id).unwrap(),
            within: within.map(|id| Id::new(id).unwrap()),
        };
        let note = link(LinkKind::Note, "n", None);
        let message = link(LinkKind::Message, "m", Some("c"));
        assert!(check_links(&[note.clone(), message, link(LinkKind::Card, "n", None)]).is_ok());
        for bad in [
            vec![note.clone(), note.clone()],
            vec![link(LinkKind::Message, "m", None)],
            vec![link(LinkKind::Note, "n", Some("c"))],
            (0..=MAX_LINKS)
                .map(|n| link(LinkKind::Card, &n.to_string(), None))
                .collect(),
        ] {
            assert!(check_links(&bad).is_err());
        }
    }
}
