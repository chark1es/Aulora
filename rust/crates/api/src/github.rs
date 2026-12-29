//! GitHub through someone's own connected account. Nobody else sees any of it,
//! unless that person shares a link on purpose.
//!
//! Reads go to GitHub at once, so they are plain `POST`s with a [`Fetch`]. The
//! address is [`Fetch::PATH`].
//!
//! `user:<id>` announces `github.queue` when the queue changed, and
//! `github.comment` with the ID of a comment that was sent or refused.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// A read from GitHub with the caller's own access.
pub trait Fetch: Serialize + DeserializeOwned + Send + 'static {
    const PATH: &'static str;
    type Output: Serialize + DeserializeOwned + Send;
}

/// Pages start at 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub more: bool,
}

/// Where the operator's GitHub App is installed. An app sees only repositories
/// that their owner selected for it.
#[derive(Serialize, Deserialize)]
pub struct Installations {
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationPage {
    pub items: Vec<Installation>,
    pub more: bool,
    /// Where someone installs the app or selects more repositories.
    pub install_url: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub id: u64,
    /// The person or organization that owns the repositories.
    pub account: String,
    /// Only some repositories were selected.
    pub selected: bool,
    pub suspended: bool,
}
impl Fetch for Installations {
    const PATH: &'static str = "/v2/github/installations";
    type Output = InstallationPage;
}

#[derive(Serialize, Deserialize)]
pub struct Repositories {
    pub installation: u64,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    /// `owner/name`.
    pub name: String,
    pub url: String,
    pub private: bool,
    pub archived: bool,
    pub description: Option<String>,
}
impl Fetch for Repositories {
    const PATH: &'static str = "/v2/github/repositories";
    type Output = Page<Repository>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Issue,
    Pull,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Filter {
    Open,
    Closed,
    All,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemState {
    Open,
    Closed,
    Merged,
}

/// Issues or pull requests, the last changed first. A page can have fewer
/// issues than the next one, because GitHub counts pull requests as issues.
#[derive(Serialize, Deserialize)]
pub struct Items {
    pub repository: String,
    pub kind: Kind,
    pub filter: Filter,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub repository: String,
    pub number: u64,
    pub kind: Kind,
    pub title: String,
    pub state: ItemState,
    pub draft: bool,
    pub url: String,
    pub author: Option<String>,
    pub labels: Vec<String>,
    /// ISO 8601, as GitHub writes it.
    pub updated_at: String,
}
impl Fetch for Items {
    const PATH: &'static str = "/v2/github/items";
    type Output = Page<Item>;
}

#[derive(Serialize, Deserialize)]
pub struct GetItem {
    pub repository: String,
    pub kind: Kind,
    pub number: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub item: Item,
    /// Markdown.
    pub body: String,
    pub created_at: String,
    pub assignees: Vec<String>,
    pub comments: u64,
    pub pull: Option<Pull>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pull {
    pub base: String,
    pub head: String,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    /// `None` while GitHub still works it out.
    pub mergeable: Option<bool>,
    pub reviewers: Vec<String>,
}
impl Fetch for GetItem {
    const PATH: &'static str = "/v2/github/item";
    type Output = Detail;
}

/// The conversation on an issue or pull request, oldest first.
#[derive(Serialize, Deserialize)]
pub struct Comments {
    pub repository: String,
    pub number: u64,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: u64,
    pub author: Option<String>,
    /// Markdown.
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    pub url: String,
}
impl Fetch for Comments {
    const PATH: &'static str = "/v2/github/comments";
    type Output = Page<Comment>;
}

/// The changed files of a pull request. GitHub shows at most 3,000.
#[derive(Serialize, Deserialize)]
pub struct Files {
    pub repository: String,
    pub number: u64,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub path: String,
    pub previous_path: Option<String>,
    /// `added`, `removed`, `modified`, `renamed` and others.
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    /// Missing for binary files and for changes that GitHub finds too large.
    pub patch: Option<String>,
}
impl Fetch for Files {
    const PATH: &'static str = "/v2/github/files";
    type Output = Page<File>;
}

#[derive(Serialize, Deserialize)]
pub struct Reviews {
    pub repository: String,
    pub number: u64,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: u64,
    pub author: Option<String>,
    /// `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, `DISMISSED` or `PENDING`.
    pub state: String,
    pub body: String,
    pub submitted_at: Option<String>,
    pub url: String,
}
impl Fetch for Reviews {
    const PATH: &'static str = "/v2/github/reviews";
    type Output = Page<Review>;
}

/// Comments on lines of the changes.
#[derive(Serialize, Deserialize)]
pub struct ReviewComments {
    pub repository: String,
    pub number: u64,
    pub page: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    pub id: u64,
    pub reply_to: Option<u64>,
    pub author: Option<String>,
    pub path: String,
    /// Missing once the line is gone.
    pub line: Option<u64>,
    pub hunk: String,
    pub body: String,
    pub created_at: String,
    pub url: String,
}
impl Fetch for ReviewComments {
    const PATH: &'static str = "/v2/github/review-comments";
    type Output = Page<ReviewComment>;
}

/// Looks a link up before it is shared. Show the answer to the person: exactly
/// this becomes visible to everyone who can read the card or message.
#[derive(Serialize, Deserialize)]
pub struct GetPreview {
    pub url: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// Send it with the card or message. It works once, for ten minutes.
    pub id: Id,
    /// Warn before sharing something from a private repository.
    pub private: bool,
    pub shared: Shared,
}
/// What someone shared about a repository, issue or pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub url: String,
    pub title: String,
    /// `None` for a repository.
    pub kind: Option<Kind>,
    pub state: Option<ItemState>,
}
impl Fetch for GetPreview {
    const PATH: &'static str = "/v2/github/preview";
    type Output = Preview;
}

/// What these links look like now, to the caller. At most [`MAX_LINKS`].
#[derive(Serialize, Deserialize)]
pub struct Resolve {
    pub urls: Vec<String>,
}
pub const MAX_LINKS: usize = 20;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolved {
    pub url: String,
    /// `None` if the caller's own account can't see it.
    pub now: Option<Shared>,
}
impl Fetch for Resolve {
    const PATH: &'static str = "/v2/github/resolve";
    type Output = Vec<Resolved>;
}

/// Shows everyone who can read a message what [`Preview`] showed its author. The
/// message has to be the caller's own, with that link in it. Do this right after
/// sending. Sharing a link again replaces what it showed.
///
/// `chat:<channel>` announces it as `github` with the `message`.
#[derive(Serialize, Deserialize)]
pub struct ShareLink {
    pub message: Id,
    pub preview: Id,
}
impl Command for ShareLink {
    const NAME: &'static str = "github.shareLink";
    type Output = ();
}
/// Takes it back. The link stays in the message. Editing the link out or
/// deleting the message does the same.
#[derive(Serialize, Deserialize)]
pub struct UnshareLink {
    pub message: Id,
    pub url: String,
}
impl Command for UnshareLink {
    const NAME: &'static str = "github.unshareLink";
    type Output = ();
}
/// Links that one message can show.
pub const MAX_CARDS: usize = 5;
/// Messages in one [`GetCards`].
pub const MAX_MESSAGES: usize = 100;

/// What was shared under these messages. For any other link, ask [`Resolve`] what
/// the reader's own account sees.
#[derive(Serialize, Deserialize)]
pub struct GetCards {
    pub messages: Vec<Id>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub message: Id,
    /// As it was when it was shared.
    pub shared: Shared,
}
impl Query for GetCards {
    const NAME: &'static str = "github.cards";
    type Output = Vec<Card>;
}

/// Why something waits for you.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    ReviewRequested,
    ChangesRequested,
    Assigned,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    /// The entry itself, as `subject` of a wake and of "For you" has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Id>,
    pub reason: Reason,
    pub item: Item,
}
/// The GitHub part of "For you".
#[derive(Serialize, Deserialize)]
pub struct GetQueue {}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub items: Vec<Waiting>,
    /// `None` before the first time.
    pub synced_at: Option<i64>,
}
impl Query for GetQueue {
    const NAME: &'static str = "github.queue";
    type Output = Queue;
}
/// The entry that a wake was about, by its `subject`. `None` once it is done.
#[derive(Serialize, Deserialize)]
pub struct GetWaiting {
    pub entry: Id,
}
impl Query for GetWaiting {
    const NAME: &'static str = "github.waiting";
    type Output = Option<Waiting>;
}
/// Asks GitHub again now.
#[derive(Serialize, Deserialize)]
pub struct RefreshQueue {}
impl Command for RefreshQueue {
    const NAME: &'static str = "github.refreshQueue";
    type Output = ();
}

/// Comments on an issue or pull request as the connected account.
#[derive(Serialize, Deserialize)]
pub struct SendComment {
    /// The ID of the GitHub account that it was written with. It can wait for a connection, and
    /// another account can be there by then. That one never sends it.
    pub account: String,
    pub repository: String,
    pub number: u64,
    pub body: String,
}
impl Command for SendComment {
    const NAME: &'static str = "github.comment";
    /// Ask for it with [`GetSent`].
    type Output = Id;
}
#[derive(Serialize, Deserialize)]
pub struct GetSent {
    pub id: Id,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Sent {
    Sending,
    Sent {
        url: String,
    },
    Failed {
        message: String,
    },
    /// GitHub didn't answer, and nobody could find out whether the comment arrived.
    /// The person looks there, and sends it again or not.
    Unsure,
}
impl Query for GetSent {
    const NAME: &'static str = "github.sent";
    type Output = Sent;
}
