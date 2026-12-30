//! Boards, their cards, comments and the work timer.
//!
//! Three streams: `boards` lists what the reader may open, `board:<id>` has one
//! board with a summary of each card, and `card:<id>` has one whole card with
//! its latest comments and activity. After an `access` event about themselves,
//! a client subscribes to `boards` again without a cursor.
use crate::{Command, Id, Query, access::Cursor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_BOARDS: usize = 200;
/// Archived cards count too.
pub const MAX_CARDS: usize = 500;
pub const MAX_COLUMNS: usize = 20;
pub const MAX_LABELS: usize = 50;
/// On a private board, and on one card.
pub const MAX_PEOPLE: usize = 100;
pub const MAX_CHECKLIST: usize = 100;
/// Of each kind of link on one card.
pub const MAX_LINKS: usize = 20;
pub const MAX_FILES: usize = 20;
/// Characters.
pub const MAX_NOTES: usize = 30_000;
pub const MAX_COMMENT: usize = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Priority {
    #[default]
    None,
    Low,
    Medium,
    High,
    Urgent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    /// Made by the client: up to 40 letters, digits, dashes and underscores.
    pub id: String,
    pub name: String,
    /// How many cards may be here at once, from 1 to 500. Archived ones don't count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip_limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    /// Made by the client, by the rule for columns.
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
}

/// One line of the board switcher. The snapshot of `boards` is a list of these,
/// and its only event is `board` ([`BoardChange`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSummary {
    pub id: Id,
    /// Empty if what is stored can't be opened.
    pub name: String,
    pub private: bool,
    pub archived: bool,
    pub updated_at: i64,
}

/// `board` is `None` once it is deleted or no longer visible to the reader.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardChange {
    pub id: Id,
    pub board: Option<BoardSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Board {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub columns: Vec<Column>,
    pub labels: Vec<Label>,
    /// Only `members` and whoever manages boards can see it.
    pub private: bool,
    /// Kept while the board is open to everyone, for when it closes again.
    pub members: Vec<Id>,
    pub creator: Id,
    pub archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// Goes up when the settings or the members change.
    pub revision: i64,
    /// What is stored can't be opened, so the texts are empty.
    pub damaged: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub user: Id,
    pub since: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    /// Without the time since `running.since`.
    pub tracked_ms: i64,
    pub running: Option<Running>,
}

/// What a board shows of a card.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardSummary {
    pub id: Id,
    pub column: String,
    pub title: String,
    pub priority: Priority,
    /// IDs of [`Label`]s of the board.
    pub labels: Vec<String>,
    pub assignees: Vec<Id>,
    pub start_at: Option<i64>,
    pub due_at: Option<i64>,
    pub estimate_minutes: Option<f64>,
    pub has_notes: bool,
    pub checklist_done: usize,
    pub checklist_total: usize,
    pub links: usize,
    pub files: usize,
    pub timer: Timer,
    pub archived: bool,
    pub creator: Id,
    pub created_at: i64,
    pub updated_at: i64,
    /// Goes up when a field of [`UpdateCard`] changes. Moves, comments, files
    /// and the timer don't get in the way of someone who is editing.
    pub revision: i64,
    /// Goes up with everything that would be lost with the card: a field of [`UpdateCard`], a
    /// comment, a file, the start of the timer. What a device kept from before there was one has
    /// none. See [`DeleteCard`].
    #[serde(default)]
    pub changes: i64,
    /// What is stored can't be opened, so the texts are empty.
    pub damaged: bool,
}

/// `card` is `None` once it is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardChange {
    pub id: Id,
    pub card: Option<CardSummary>,
}

/// The cards of one column that aren't archived, from top to bottom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnOrder {
    pub column: String,
    pub cards: Vec<Id>,
}

/// The snapshot of `board:<id>`. Its events are `board` ([`Board`]), `card`
/// ([`CardChange`]) and `column` ([`ColumnOrder`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSnapshot {
    pub board: Board,
    /// Each column from top to bottom.
    pub cards: Vec<CardSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    Channel,
    /// `within` is its channel.
    Message,
    Meeting,
    Note,
    Card,
    /// A file in Drive, which keeps its own permissions.
    Drive,
}

/// A reference to something else in the workspace. It carries no title: each
/// reader asks the target's own feature, which checks their access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Link {
    pub kind: LinkKind,
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub board: Id,
    pub summary: CardSummary,
    pub notes: String,
    pub checklist: Vec<ChecklistItem>,
    /// Addresses that [`github_link`] reads.
    pub github_links: Vec<String>,
    pub links: Vec<Link>,
    pub files: Vec<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: Id,
    pub author: Id,
    /// `None` if what is stored can't be opened.
    pub body: Option<String>,
    pub at: i64,
    /// Later than `at` once it was edited.
    pub updated_at: i64,
    /// Goes up with every edit. What a device kept from before there was one has none.
    #[serde(default)]
    pub revision: i64,
}

/// `comment` is `None` once it is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentChange {
    pub id: Id,
    pub comment: Option<Comment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub id: Id,
    pub actor: Id,
    pub body: Option<String>,
    pub at: i64,
}

/// Newest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentPage {
    pub comments: Vec<Comment>,
    pub next: Option<Cursor>,
}

/// The snapshot of `card:<id>`. Its events are `card` ([`Card`]), `comment`
/// ([`CommentChange`]) and `activity` ([`Activity`]). The stream closes with
/// `NotFound` when the card is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardSnapshot {
    pub card: Card,
    pub comments: CommentPage,
    /// The 50 latest, newest first.
    pub activity: Vec<Activity>,
}

/// On `user:<id>`, as `board.assigned`, `board.mentioned` or `board.commented`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub board: Id,
    pub card: Id,
    pub comment: Option<Id>,
    pub actor: Id,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardHit {
    pub board: Id,
    pub card: CardSummary,
}

/// `next` is set while there are cards that weren't looked at yet, also if
/// this page found nothing.
/// Cards in one [`CardTitles`].
pub const MAX_TITLES: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTitle {
    pub card: Id,
    pub board: Id,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardPage {
    pub hits: Vec<CardHit>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GithubTarget {
    Repository,
    Issue(u64),
    Pull(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GithubLink<'a> {
    /// `owner/name`.
    pub repository: &'a str,
    pub target: GithubTarget,
}

/// Reads the address of a repository, an issue or a pull request on github.com.
/// Nothing else can be on a card.
pub fn github_link(url: &str) -> Option<GithubLink<'_>> {
    let path = url.strip_prefix("https://github.com/")?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let word = |text: &str, max: usize, more: &[u8]| {
        (1..=max).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
    };
    if !word(owner, 39, b"-")
        || owner.starts_with('-')
        || !word(name, 100, b"_.-")
        || matches!(name, "." | "..")
    {
        return None;
    }
    let target = match (parts.next(), parts.next(), parts.next()) {
        (None, ..) => GithubTarget::Repository,
        (Some(kind), Some(number), None) if number.bytes().all(|b| b.is_ascii_digit()) => {
            let number = number.parse().ok()?;
            match kind {
                "issues" => GithubTarget::Issue(number),
                "pull" => GithubTarget::Pull(number),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(GithubLink {
        repository: &path[..owner.len() + 1 + name.len()],
        target,
    })
}

requests! { Command:
    /// Starts with the four usual columns. The caller joins `members`.
    CreateBoard("board.create") -> Id {
        name: String,
        #[serde(default)]
        private: bool,
        #[serde(default)]
        members: Vec<Id>,
    }
    /// Fields left out stay as they are. Returns the new revision. A column or
    /// label that a card still uses can't be removed.
    UpdateBoard("board.update") -> i64 {
        board: Id,
        revision: i64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        columns: Option<Vec<Column>>,
        #[serde(default)]
        labels: Option<Vec<Label>>,
    }
    /// Who can see the board. Returns the new revision. People who aren't on a
    /// private board are also taken off its cards.
    ShareBoard("board.share") -> i64 {
        board: Id,
        revision: i64,
        private: bool,
        members: Vec<Id>,
    }
    /// An archived board can only be read, restored and deleted.
    ArchiveBoard("board.archive") -> () {
        board: Id,
        archived: bool,
    }
    /// For good, with everything on it.
    DeleteBoard("board.delete") -> () {
        board: Id,
        /// The one that the person saw when they were asked. If there is another one by now,
        /// nothing is deleted and the answer is a conflict. An older client doesn't say it.
        #[serde(default)]
        revision: Option<i64>,
        /// Every card that was on the board then, also the archived ones, with its
        /// [`changes`](CardSummary::changes). If there is another card by now, or something new in
        /// one of these, it is a conflict too. One that is gone doesn't matter.
        #[serde(default)]
        cards: Option<BTreeMap<Id, i64>>,
    }
    /// At the end of the column.
    CreateCard("board.create_card") -> Id {
        board: Id,
        column: String,
        title: String,
        #[serde(default)]
        github_link: Option<String>,
    }
    /// Fields left out stay as they are, and `null` clears a date or the
    /// estimate. Returns the new revision. If someone else changed the card
    /// since `revision`, nothing is saved and the answer is a conflict.
    UpdateCard("board.update_card") -> i64 {
        card: Id,
        revision: i64,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        notes: Option<String>,
        #[serde(default)]
        checklist: Option<Vec<ChecklistItem>>,
        #[serde(default)]
        github_links: Option<Vec<String>>,
        #[serde(default)]
        links: Option<Vec<Link>>,
        #[serde(default)]
        labels: Option<Vec<String>>,
        #[serde(default)]
        assignees: Option<Vec<Id>>,
        #[serde(default)]
        priority: Option<Priority>,
        #[serde(default, deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
        start_at: Option<Option<i64>>,
        #[serde(default, deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
        due_at: Option<Option<i64>>,
        #[serde(default, deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
        estimate_minutes: Option<Option<f64>>,
    }
    /// In front of another card, or to the end. If that card has left the
    /// column meanwhile, the answer is a conflict. The output is the last
    /// event of the board before it: every order of the column that comes with
    /// a later one has this move.
    MoveCard("board.move_card") -> i64 {
        card: Id,
        column: String,
        #[serde(default)]
        before: Option<Id>,
    }
    ArchiveCard("board.archive_card") -> () {
        card: Id,
        archived: bool,
    }
    /// For good, with its comments and files.
    DeleteCard("board.delete_card") -> () {
        card: Id,
        /// As with [`DeleteBoard`].
        #[serde(default)]
        revision: Option<i64>,
        /// The [`changes`](CardSummary::changes) of the card then. A comment doesn't make a new
        /// revision, and nobody deletes one that they haven't seen.
        #[serde(default)]
        changes: Option<i64>,
    }
    /// One for each card, and one for each person in all boards.
    StartTimer("board.start_timer") -> () {
        card: Id,
    }
    /// The caller's own, or with `ManageKanban` anyone's.
    StopTimer("board.stop_timer") -> () {
        card: Id,
    }
    /// A file that the caller uploaded for this board.
    AttachFile("board.attach_file") -> () {
        card: Id,
        file: Id,
    }
    /// The file is deleted if no other card has it.
    DetachFile("board.detach_file") -> () {
        card: Id,
        file: Id,
    }
    AddComment("board.add_comment") -> Id {
        card: Id,
        body: String,
        /// Whom to tell. Those who can't see the board are left out.
        #[serde(default)]
        mentions: Vec<Id>,
    }
    /// The caller's own, or with `ManageKanban` anyone's. Returns the new revision. If
    /// someone else changed it since `revision`, nothing is saved and the answer is a
    /// conflict.
    EditComment("board.edit_comment") -> i64 {
        comment: Id,
        revision: i64,
        body: String,
    }
    /// The caller's own, or with `ManageKanban` anyone's.
    DeleteComment("board.delete_comment") -> () {
        comment: Id,
        /// As with [`DeleteBoard`].
        #[serde(default)]
        revision: Option<i64>,
    }
}

impl DeleteBoard {
    /// Deletes no more than this board with these cards, as somebody sees them.
    pub fn seen<'a>(board: &Board, cards: impl IntoIterator<Item = &'a CardSummary>) -> Self {
        let cards = cards.into_iter();
        Self {
            board: board.id.clone(),
            revision: Some(board.revision),
            cards: Some(cards.map(|card| (card.id.clone(), card.changes)).collect()),
        }
    }
}

impl DeleteCard {
    /// Deletes no more than this card as somebody sees it.
    pub fn seen(card: &CardSummary) -> Self {
        Self {
            card: card.id.clone(),
            revision: Some(card.revision),
            changes: Some(card.changes),
        }
    }
}

impl UpdateCard {
    /// Changes nothing yet.
    pub fn new(card: Id, revision: i64) -> Self {
        Self {
            card,
            revision,
            title: None,
            notes: None,
            checklist: None,
            github_links: None,
            links: None,
            labels: None,
            assignees: None,
            priority: None,
            start_at: None,
            due_at: None,
            estimate_minutes: None,
        }
    }
}

requests! { Query:
    GetCard("board.card") -> Card {
        card: Id,
    }
    /// What these cards are called, for a list that has only their IDs. Those that the caller
    /// can't see are left out. At most [`MAX_TITLES`].
    CardTitles("board.titles") -> Vec<CardTitle> {
        cards: Vec<Id>,
    }
    Comments("board.comments") -> CommentPage {
        card: Id,
        before: Option<Cursor>,
    }
    /// Cards on every board that the caller sees, last changed first. Choices
    /// inside one filter widen the result, and separate filters narrow it.
    SearchCards("board.search") -> CardPage {
        /// Part of the title or the description, in any case.
        #[serde(default)]
        text: String,
        #[serde(default)]
        board: Option<Id>,
        #[serde(default)]
        assignees: Vec<Id>,
        /// Also cards that nobody has.
        #[serde(default)]
        unassigned: bool,
        #[serde(default)]
        labels: Vec<String>,
        #[serde(default)]
        priorities: Vec<Priority>,
        /// Archived cards instead of the others. Without `board`, all cards of
        /// an archived board count as archived.
        #[serde(default)]
        archived: bool,
        #[serde(default)]
        before: Option<Cursor>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_link_is_a_repository_an_issue_or_a_pull_request() {
        for (url, repository, target) in [
            (
                "https://github.com/acme/app",
                "acme/app",
                GithubTarget::Repository,
            ),
            (
                "https://github.com/acme/app.js/",
                "acme/app.js",
                GithubTarget::Repository,
            ),
            (
                "https://github.com/a-b/c_d/issues/12",
                "a-b/c_d",
                GithubTarget::Issue(12),
            ),
            (
                "https://github.com/acme/app/pull/7/",
                "acme/app",
                GithubTarget::Pull(7),
            ),
        ] {
            assert_eq!(github_link(url), Some(GithubLink { repository, target }));
        }
        let long = format!("https://github.com/{}/app", "a".repeat(40));
        for bad in [
            "http://github.com/acme/app",
            "https://github.com.evil.example/acme/app",
            "https://github.com/acme",
            "https://github.com/-acme/app",
            "https://github.com/acme/..",
            "https://github.com/acme/app/issues",
            "https://github.com/acme/app/issues/",
            "https://github.com/acme/app/issues/1x",
            "https://github.com/acme/app/pulls/1",
            "https://github.com/acme/app/pull/1/files",
            "https://github.com/acme/app?tab=readme",
            "https://github.com/acme/app//",
            "javascript:alert(1)",
            &long,
        ] {
            assert_eq!(github_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn leaving_a_date_out_differs_from_clearing_it() {
        let parse = |text: &str| serde_json::from_str::<UpdateCard>(text).unwrap();
        let same = parse(r#"{"card":"c","revision":1}"#);
        assert_eq!(same, UpdateCard::new(Id::new("c").unwrap(), 1));
        assert!(!serde_json::to_string(&same).unwrap().contains("dueAt"));
        let clear = parse(r#"{"card":"c","revision":1,"dueAt":null}"#);
        assert_eq!(clear.due_at, Some(None));
        assert_eq!(parse(&serde_json::to_string(&clear).unwrap()), clear);
        let set = parse(r#"{"card":"c","revision":1,"dueAt":5}"#);
        assert_eq!(set.due_at, Some(Some(5)));
    }
}
