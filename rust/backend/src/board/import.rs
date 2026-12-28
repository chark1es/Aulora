//! Boards, cards, comments and activity of 1.x. `docs/rust-redesign/import.md`
//! describes the framework.
//!
//! Sealed values move as they are: the scopes and the IDs are the same.
use super::{Board, load_boards, timer};
use crate::{
    Result, State,
    access::{self, Permission},
    import::{Check, Import, Ms, Old, Reference, Target, Whole},
    stored_id,
};
use aulora_api::Id;
use aulora_crypto::{Context, scope};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(super) const FEATURE: &str = "board";

fn context(scope: &'static str, id: &str) -> Context {
    Context::new(scope).record(id)
}

pub(super) struct Boards;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BoardRow {
    deleted: Option<bool>,
    content_ciphertext: String,
    private: bool,
    member_ids: Vec<String>,
    creator_id: String,
    archived: bool,
    updated_at: Ms,
}

/// Whoever deleted their account has no place on a board any more.
async fn members(to: &mut Target, rows: &[Old<BoardRow>]) -> Result<HashSet<String>> {
    let named: Vec<&String> = rows.iter().flat_map(|old| &old.row.member_ids).collect();
    to.people(&named).await
}

impl Import for Boards {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "kanbanBoards";
    const REFERENCES: &'static [Reference] = &[Reference::person("creatorId")];
    type Row = BoardRow;

    async fn store(to: &mut Target, rows: Vec<Old<BoardRow>>) -> Result<()> {
        let known = members(to, &rows).await?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            if row.deleted == Some(true) {
                to.leave(&id, "someone had deleted it, and 1.x was still cleaning up");
                continue;
            }
            let sealed = context(scope::BOARD, &id);
            let content = to.sealed(&id, "the board", &sealed, row.content_ciphertext)?;
            sqlx::query(
                "INSERT INTO boards (id, content, private, creator, archived, created_at,
                    updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(&id)
            .bind(content)
            .bind(row.private)
            .bind(&row.creator_id)
            .bind(row.archived)
            .bind(created_at)
            .bind(row.updated_at.0)
            .execute(to.db())
            .await?;
            let (stay, gone): (Vec<String>, Vec<String>) = row
                .member_ids
                .into_iter()
                .partition(|user| known.contains(user));
            if !gone.is_empty() {
                to.unresolved(
                    &id,
                    format!("the member {} has no account", gone.join(", ")),
                );
            }
            sqlx::query(
                "INSERT INTO board_members SELECT $1, u FROM unnest($2::text[]) u
                 ON CONFLICT DO NOTHING",
            )
            .bind(&id)
            .bind(stay)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<BoardRow>>) -> Result<()> {
        type Stored = (String, bool, String, bool, i64, i64, Vec<String>);
        let known = members(to, &rows).await?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT content, private, creator, archived, created_at, updated_at,
                    ARRAY(SELECT user_id FROM board_members m WHERE m.board_id = b.id)
                 FROM boards b WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let Some((content, private, creator, archived, created, updated, members)) = stored
            else {
                to.differs(&id, "the board is missing");
                continue;
            };
            let sealed = context(scope::BOARD, &id);
            let expected: BTreeSet<&String> = row
                .member_ids
                .iter()
                .filter(|user| known.contains(*user))
                .collect();
            let same = to.same_sealed(&sealed, Some(&row.content_ciphertext), Some(&content))
                && (private, archived) == (row.private, row.archived)
                && creator == row.creator_id
                && (created, updated) == (created_at, row.updated_at.0)
                && members.iter().collect::<BTreeSet<_>>() == expected;
            if !same {
                to.differs(&id, "the board isn't the same");
            }
        }
        Ok(())
    }
}

/// Which files belong to a board. Everything else about them, and every other
/// file, is for the files feature.
pub(super) struct Files;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileRow {
    kanban_board_id: Option<String>,
    uploader_id: String,
}

impl Import for Files {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "files";
    const REFERENCES: &'static [Reference] =
        &[Reference::may("kanbanBoardId", FEATURE, "kanbanBoards")];
    type Row = FileRow;

    async fn store(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let Some(board) = row.kanban_board_id else {
                to.pass(&id);
                continue;
            };
            sqlx::query(
                "INSERT INTO board_files (file_id, board_id, uploader, added_at)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(&id)
            .bind(board)
            .bind(row.uploader_id)
            .bind(created_at)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<(String, String, i64)> = sqlx::query_as(
                "SELECT board_id, uploader, added_at FROM board_files WHERE file_id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let expected = row
                .kanban_board_id
                .map(|board| (board, row.uploader_id, created_at));
            if stored != expected {
                to.differs(&id, "the file isn't on the same board");
            }
        }
        Ok(())
    }
}

pub(super) struct Cards;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CardRow {
    board_id: String,
    content_ciphertext: String,
    column_id: String,
    position: Whole,
    label_ids: Vec<String>,
    assignee_ids: Vec<String>,
    priority: String,
    start_at: Option<Ms>,
    due_at: Option<Ms>,
    estimate_minutes: Option<f64>,
    file_ids: Vec<String>,
    creator_id: String,
    archived: bool,
    tracked_ms: Ms,
    timer_started_at: Option<Ms>,
    timer_user_id: Option<String>,
    updated_at: Ms,
    revision: Whole,
}

impl CardRow {
    /// What the clock showed when the old server was frozen.
    fn tracked_when_frozen(&self, frozen_at: i64) -> i64 {
        let running = self.timer_started_at.map_or(0, |since| frozen_at - since.0);
        self.tracked_ms.0 + running.max(0)
    }

    /// Each file once, in its first place.
    fn files(&self) -> Vec<&str> {
        let mut files: Vec<&str> = Vec::new();
        for file in &self.file_ids {
            if !files.contains(&file.as_str()) {
                files.push(file);
            }
        }
        files
    }
}

const STOPPED: &str = "its timer was running for someone who can't use it any more, and has \
                       stopped with the time until the freeze";

impl Import for Cards {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "kanbanCards";
    /// Who may still run a timer depends on all of these.
    const AFTER: &'static [(&'static str, &'static str)] = &[
        ("access", "roles"),
        ("access", "members"),
        ("access", "server"),
        ("access", "bots"),
        ("access", "bans"),
    ];
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("boardId", FEATURE, "kanbanBoards"),
        Reference::person("creatorId"),
        Reference::person("assigneeIds"),
        Reference::may("fileIds", FEATURE, "files"),
    ];
    type Row = CardRow;

    async fn store(to: &mut Target, rows: Vec<Old<CardRow>>) -> Result<()> {
        let frozen_at = to.manifest().freeze.frozen_at;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let mut timer = row
                .timer_user_id
                .as_ref()
                .zip(row.timer_started_at.map(|at| at.0))
                .filter(|_| !row.archived);
            if let Some((user, _)) = timer {
                // 2.0 keeps everyone to one timer. So did 1.x, but not by a rule
                // of its database.
                let another: bool =
                    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM cards WHERE timer_user = $1)")
                        .bind(user)
                        .fetch_one(to.db())
                        .await?;
                if another {
                    timer = None;
                }
            }
            let tracked = match timer {
                Some(_) => row.tracked_ms.0,
                None => row.tracked_when_frozen(frozen_at),
            };
            if timer.is_none() && row.timer_started_at.is_some() {
                to.noted(&id, STOPPED);
            }
            let sealed = context(scope::BOARD_CARD, &id);
            let content = to.sealed(&id, "the card", &sealed, row.content_ciphertext.clone())?;
            sqlx::query(
                "INSERT INTO cards (id, board_id, content, column_id, position, label_ids,
                    assignees, priority, start_at, due_at, estimate_minutes, creator, archived,
                    tracked_ms, timer_user, timer_since, created_at, updated_at, revision)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                    $18, $19)",
            )
            .bind(&id)
            .bind(&row.board_id)
            .bind(content)
            .bind(&row.column_id)
            .bind(row.position.0)
            .bind(&row.label_ids)
            .bind(&row.assignee_ids)
            .bind(&row.priority)
            .bind(row.start_at.map(|at| at.0))
            .bind(row.due_at.map(|at| at.0))
            .bind(row.estimate_minutes)
            .bind(&row.creator_id)
            .bind(row.archived)
            .bind(tracked)
            .bind(timer.map(|(user, _)| user))
            .bind(timer.map(|(_, since)| since))
            .bind(created_at)
            .bind(row.updated_at.0)
            .bind(i64::from(row.revision.0))
            .execute(to.db())
            .await?;
            sqlx::query(
                "INSERT INTO card_files (card_id, file_id, added_at)
                 SELECT $1, f.file_id, f.added_at
                 FROM unnest($2::text[]) WITH ORDINALITY AS u(id, place)
                 JOIN board_files f ON f.file_id = u.id ORDER BY u.place",
            )
            .bind(&id)
            .bind(row.files())
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    /// 1.x let a timer run on after a kick or a lost role. 2.0 stops it at once,
    /// and nobody could stop it later without that right.
    async fn finish(to: &mut Target) -> Result<()> {
        let frozen_at = to.manifest().freeze.frozen_at;
        let lost = timer::lost(to.db(), None, frozen_at).await?;
        sqlx::query(
            "UPDATE cards SET tracked_ms = tracked_ms + greatest(0, $1 - timer_since),
                timer_user = NULL, timer_since = NULL WHERE id = ANY($2)",
        )
        .bind(frozen_at)
        .bind(&lost)
        .execute(to.db())
        .await?;
        for card in lost {
            to.noted(&card, STOPPED);
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<CardRow>>) -> Result<()> {
        // In two halves, because a tuple of all columns would be too long.
        type Place = (
            String,
            String,
            String,
            i32,
            String,
            String,
            bool,
            i64,
            i64,
            i64,
        );
        type Rest = (
            Vec<String>,
            Vec<String>,
            Option<i64>,
            Option<i64>,
            Option<f64>,
            i64,
            Option<String>,
            Option<i64>,
            Vec<String>,
        );
        let frozen_at = to.manifest().freeze.frozen_at;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let place: Option<Place> = sqlx::query_as(
                "SELECT content, board_id, column_id, position, priority, creator, archived,
                    created_at, updated_at, revision FROM cards WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let rest: Option<Rest> = sqlx::query_as(
                "SELECT label_ids, assignees, start_at, due_at, estimate_minutes, tracked_ms,
                    timer_user, timer_since,
                    ARRAY(SELECT file_id FROM card_files f WHERE f.card_id = c.id ORDER BY place)
                 FROM cards c WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let (Some(place), Some(rest)) = (place, rest) else {
                to.differs(&id, "the card is missing");
                continue;
            };
            let (labels, assignees, start, due, estimate, tracked, user, since, files) = rest;
            let sealed = context(scope::BOARD_CARD, &id);
            let same = to.same_sealed(&sealed, Some(&row.content_ciphertext), Some(&place.0))
                && place.1 == row.board_id
                && place.2 == row.column_id
                && place.3 == row.position.0
                && place.4 == row.priority
                && place.5 == row.creator_id
                && place.6 == row.archived
                && (place.7, place.8) == (created_at, row.updated_at.0)
                && place.9 == i64::from(row.revision.0)
                && labels == row.label_ids
                && assignees == row.assignee_ids
                && (start, due) == (row.start_at.map(|at| at.0), row.due_at.map(|at| at.0))
                && estimate == row.estimate_minutes
                && files == row.files();
            // It runs on, or it stopped and nothing of the time is lost.
            let timer = if user.is_some() {
                user == row.timer_user_id
                    && since == row.timer_started_at.map(|at| at.0)
                    && tracked == row.tracked_ms.0
            } else {
                tracked == row.tracked_when_frozen(frozen_at)
            };
            if !same {
                to.differs(&id, "the card isn't the same");
            } else if !timer {
                to.differs(&id, "the timer of the card isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct Comments;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CommentRow {
    card_id: String,
    author_id: String,
    body_ciphertext: String,
    updated_at: Ms,
}

impl Import for Comments {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "kanbanComments";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("cardId", FEATURE, "kanbanCards"),
        Reference::person("authorId"),
    ];
    type Row = CommentRow;

    async fn store(to: &mut Target, rows: Vec<Old<CommentRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let sealed = context(scope::BOARD_COMMENT, &id);
            let body = to.sealed(&id, "the comment", &sealed, row.body_ciphertext)?;
            sqlx::query(
                "INSERT INTO card_comments (id, card_id, author, body, at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&id)
            .bind(row.card_id)
            .bind(row.author_id)
            .bind(body)
            .bind(created_at)
            .bind(row.updated_at.0)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<CommentRow>>) -> Result<()> {
        type Stored = (String, String, String, i64, i64);
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT card_id, author, body, at, updated_at FROM card_comments WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let sealed = context(scope::BOARD_COMMENT, &id);
            let same = stored.is_some_and(|(card, author, body, at, updated_at)| {
                to.same_sealed(&sealed, Some(&row.body_ciphertext), Some(&body))
                    && (card, author) == (row.card_id, row.author_id)
                    && (at, updated_at) == (created_at, row.updated_at.0)
            });
            if !same {
                to.differs(&id, "the comment isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct ActivityLines;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ActivityRow {
    card_id: String,
    actor_id: String,
    body_ciphertext: String,
    at: Ms,
}

impl Import for ActivityLines {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "kanbanActivity";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("cardId", FEATURE, "kanbanCards"),
        Reference::person("actorId"),
    ];
    type Row = ActivityRow;

    async fn store(to: &mut Target, rows: Vec<Old<ActivityRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let sealed = context(scope::BOARD_ACTIVITY, &id);
            let body = to.sealed(&id, "the line", &sealed, row.body_ciphertext)?;
            sqlx::query(
                "INSERT INTO card_activity (id, card_id, actor, body, at)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&id)
            .bind(row.card_id)
            .bind(row.actor_id)
            .bind(body)
            .bind(row.at.0)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ActivityRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(String, String, String, i64)> =
                sqlx::query_as("SELECT card_id, actor, body, at FROM card_activity WHERE id = $1")
                    .bind(&id)
                    .fetch_optional(to.db())
                    .await?;
            let sealed = context(scope::BOARD_ACTIVITY, &id);
            let same = stored.is_some_and(|(card, actor, body, at)| {
                to.same_sealed(&sealed, Some(&row.body_ciphertext), Some(&body))
                    && (card, actor, at) == (row.card_id, row.actor_id, row.at.0)
            });
            if !same {
                to.differs(&id, "the line isn't the same");
            }
        }
        Ok(())
    }
}

/// Who sees which board, by the rule of `requireBoardForUser` in `lib/kanban.ts`
/// and the lists in the export. What each person may do on boards at all is part
/// of their permissions, which access compares.
pub(super) struct Visible;

impl Check for Visible {
    const FEATURE: &'static str = FEATURE;

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        let now = to.now();
        let users: Vec<String> = sqlx::query_scalar("SELECT user_id FROM members")
            .fetch_all(to.db())
            .await?;
        let people = access::members_among(to.db(), &users, now).await?;
        let old: BTreeMap<String, BoardRow> = to
            .table::<BoardRow>("kanbanBoards")
            .await?
            .into_iter()
            .filter(|old| old.row.deleted != Some(true))
            .map(|old| (old.id, old.row))
            .collect();
        let new: BTreeMap<Id, Board> = load_boards(to.db(), None)
            .await?
            .into_iter()
            .map(|board| (board.id.clone(), board))
            .collect();
        let mut boards: BTreeSet<Id> = new.keys().cloned().collect();
        for id in old.keys() {
            boards.insert(stored_id(id.clone())?);
        }
        for person in &people {
            let views = person.has(Permission::ViewKanban);
            let manages = person.has(Permission::ManageKanban);
            for id in &boards {
                let before = views
                    && old.get(id.as_str()).is_some_and(|row| {
                        !row.private
                            || manages
                            || row
                                .member_ids
                                .iter()
                                .any(|user| user == person.user().as_str())
                    });
                let after = views && new.get(id).is_some_and(|board| board.shows(person));
                if before != after {
                    let what = if before { "doesn't see" } else { "sees" };
                    let end = if before { "any more" } else { "now" };
                    let user = person.user().to_string();
                    to.changed(&user, format!("someone {what} the board {id} {end}"));
                }
            }
        }
        Ok(format!(
            "Which of {} boards {} people and bots see.",
            boards.len(),
            people.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(extra: serde_json::Value) -> CardRow {
        let mut row = json!({
            "boardId": "b", "contentCiphertext": "x", "columnId": "todo", "position": 0.0,
            "labelIds": [], "assigneeIds": [], "priority": "none", "fileIds": ["b", "a", "b"],
            "creatorId": "u", "archived": false, "trackedMs": 100.0, "updatedAt": 1.0,
            "revision": 0.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn a_stopped_timer_keeps_the_time_until_the_freeze() {
        assert_eq!(row(json!({})).tracked_when_frozen(1000), 100);
        let running = row(json!({"timerStartedAt": 400.0, "timerUserId": "u"}));
        assert_eq!(running.tracked_when_frozen(1000), 700);
        // A clock that ran ahead takes nothing away.
        assert_eq!(running.tracked_when_frozen(300), 100);
        assert_eq!(running.files(), ["b", "a"]);
    }
}
