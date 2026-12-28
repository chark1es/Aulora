//! Office files, PDFs, pictures and text with every version they ever had, and the
//! same files in Google Drive.
//!
//! Content comes in as an upload of [`attachments`](crate::attachments) for
//! [`Place::Own`](crate::attachments::Place), so it can be interrupted and resumed.
//! What reads or writes content is an [`Action`]: a `POST` that is applied at most once
//! for each `save` ID, for as long as the file exists. The rest are commands and
//! queries. `file:<id>` follows one file, `files:<place>` a list.
use crate::{
    Command, Id, Query,
    documents::{Content as Holds, Edits},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// A request to `POST` as JSON. A failure looks like a command's.
pub trait Action: Serialize + DeserializeOwned + Send + 'static {
    const PATH: &'static str;
    type Output: Serialize + DeserializeOwned + Send;
}

macro_rules! action {
    ($name:ident, $path:literal, $output:ty) => {
        impl Action for $name {
            const PATH: &'static str = $path;
            type Output = $output;
        }
    };
}
macro_rules! command {
    ($name:ident, $wire:literal, $output:ty) => {
        impl Command for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    };
}
macro_rules! query {
    ($name:ident, $wire:literal, $output:ty) => {
        impl Query for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Docx,
    Xlsx,
    Pptx,
    Pdf,
    Png,
    Jpeg,
    Gif,
    Webp,
    /// Any UTF-8: plain text, Markdown, CSV or code. The name's ending says which.
    Text,
}

/// Where a file belongs. In a channel, whoever sees the channel reads it, and whoever
/// may send files there edits it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum FilePlace {
    /// The owner's, and the people it is shared with.
    Private,
    Channel(Id),
}

/// Someone who may use a file wherever it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Person {
    pub user: Id,
    pub edit: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub id: Id,
    /// `None` if it can't be opened any more.
    pub name: Option<String>,
    pub format: Format,
    pub place: FilePlace,
    pub owner: Id,
    pub people: Vec<Person>,
    /// The current version, and who saved it when.
    pub revision: i64,
    pub size: i64,
    pub saved_by: Id,
    pub saved_at: i64,
    pub created_at: i64,
    pub can_edit: bool,
    /// Rename, move, share and delete.
    pub can_manage: bool,
    /// Versions that wait for a decision.
    pub conflicts: u32,
    /// The current version's content didn't survive a restore. Older ones may have, and
    /// a new one can be saved over it.
    pub lost: bool,
    pub deleted_at: Option<i64>,
}

/// What a tab can offer for this file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    View,
    EditOriginal,
    SaveCopy,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub file: File,
    pub way: Way,
    /// Why not more than that, if it isn't editing.
    pub reason: Option<String>,
    /// The bytes of `file.revision`. It serves ranges and ends after a few minutes.
    /// `None` if they are lost.
    pub url: Option<String>,
    pub links: Vec<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub revision: i64,
    pub parents: Vec<i64>,
    pub author: Id,
    pub at: i64,
    pub size: i64,
    /// False once retention has removed the content, or if it was lost.
    pub kept: bool,
    /// The content didn't survive a restore.
    pub lost: bool,
}

/// A save over a version that was no longer the current one, or a version recovered
/// from Drive. It waits beside the file until somebody decides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: i64,
    pub base: i64,
    pub tip: i64,
    pub from_drive: bool,
}

/// What a save came to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub revision: i64,
    /// The file's current version after it. Another one than `revision` if somebody was
    /// faster: then `conflict` says what to decide.
    pub head: i64,
    pub conflict: Option<i64>,
    /// The new file that "keep both" made.
    pub fork: Option<Id>,
}

/// What every change of content carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Once {
    /// Made by the client and kept with the change until it is answered: 1 to 64
    /// letters, digits, `-` or `_`.
    pub save: Id,
    /// From the `Welcome` of the connection, as for a command.
    pub epoch: i64,
}

/// Makes a file of an upload.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Create {
    /// 32 lower-case hexadecimal digits that the client makes at random.
    pub file: Id,
    pub once: Once,
    pub name: String,
    pub format: Format,
    pub place: FilePlace,
    #[serde(default)]
    pub people: Vec<Person>,
    pub upload: Id,
}
action!(Create, "/v2/files/create", Saved);

/// Saves an upload over the version that was opened.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Save {
    pub file: Id,
    pub once: Once,
    pub base: i64,
    pub upload: Id,
}
action!(Save, "/v2/files/save", Saved);

/// Makes an empty file: a Word document, a workbook, a presentation, a PDF of one blank
/// page, or text. There are no empty pictures.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct New {
    /// As in [`Create`].
    pub file: Id,
    pub once: Once,
    pub name: String,
    pub format: Format,
    pub place: FilePlace,
    #[serde(default)]
    pub people: Vec<Person>,
}
action!(New, "/v2/files/new", Saved);

/// Changes the version that was viewed, on the server, and saves the result.
///
/// If somebody has saved since, the changes are made to the current version instead,
/// where they still fit. Otherwise nothing is saved and the answer is
/// [`Edited::Moved`]. **Keep what was typed until the answer is `Saved`.** A refusal
/// leaves it with the client too.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edit {
    pub file: Id,
    pub once: Once,
    /// The version that `edits` counts places in.
    pub base: i64,
    pub edits: Edits,
    /// If they don't fit the current version, save them over the old one all the same.
    /// Both then wait for a decision, as after a stale [`Save`].
    #[serde(default)]
    pub beside: bool,
}
action!(Edit, "/v2/files/edit", Edited);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Edited {
    Saved {
        saved: Saved,
        /// Somebody else's changes are in it too: view it again.
        merged: bool,
        /// Charts or pivot tables in it still show the numbers from before, until
        /// Excel opens it.
        stale_charts: bool,
    },
    /// Nothing was saved: the file is another one by now, and why that matters. View
    /// `head` and make the change again there, or send it with `beside`.
    Moved { head: i64, why: String },
}

/// What a version holds, one part at a time. See [`documents`](crate::documents).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct View {
    pub file: Id,
    pub revision: i64,
    /// From zero.
    #[serde(default)]
    pub part: usize,
}
action!(View, "/v2/files/view", Viewed);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewed {
    pub revision: i64,
    /// How many there are, at least one.
    pub parts: usize,
    pub content: Holds,
}

/// Makes an old version the current one again, as a new version over `base`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Restore {
    pub file: Id,
    pub once: Once,
    pub base: i64,
    pub revision: i64,
}
action!(Restore, "/v2/files/restore", Saved);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Current,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Decision {
    Keep {
        side: Side,
    },
    /// Both were put together by hand.
    Merged {
        upload: Id,
    },
    /// This side stays here. The other becomes a file of its own, without a Drive link.
    KeepBoth {
        side: Side,
        file: Id,
        name: String,
        place: FilePlace,
        #[serde(default)]
        people: Vec<Person>,
    },
}

/// Ends a conflict. `head` and `tip` are the versions that were compared: if either has
/// moved on, nothing happens.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resolve {
    pub file: Id,
    pub once: Once,
    pub conflict: i64,
    pub head: i64,
    pub tip: i64,
    pub decision: Decision,
}
action!(Resolve, "/v2/files/resolve", Saved);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rename {
    pub file: Id,
    pub name: String,
}
command!(Rename, "files.rename", ());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Move {
    pub file: Id,
    pub place: FilePlace,
}
command!(Move, "files.move", ());

/// Sets everybody but the owner who may use the file wherever it is.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Share {
    pub file: Id,
    pub people: Vec<Person>,
}
command!(Share, "files.share", ());

/// Hides a file from everybody. For 30 days it can be brought back.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Delete {
    pub file: Id,
}
command!(Delete, "files.delete", ());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Undelete {
    pub file: Id,
}
command!(Undelete, "files.undelete", ());

/// Files, those saved last first.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct List {
    pub place: Shelf,
    /// From the page before.
    #[serde(default)]
    pub after: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Shelf {
    /// One's own, and those shared with one by name.
    Mine,
    Channel(Id),
    /// All that one may read: one's own, those shared with one, and those of every channel
    /// that one sees. It has no stream of its own. Ask again when one of the others changes.
    Recent,
    /// Those one deleted, or could, while they can still be brought back.
    Deleted,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub files: Vec<File>,
    pub next: Option<String>,
}
query!(List, "files.list", Page);

/// Files with all of these words in their name, among those of [`Shelf::Recent`]. The
/// server looks at some thousand names for each page, so a page can be short or empty and
/// still have a next one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Search {
    pub text: String,
    #[serde(default)]
    pub after: Option<String>,
}
query!(Search, "files.search", Page);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Open {
    pub file: Id,
}
query!(Open, "files.open", Opened);

/// Versions after `after`, oldest first, up to a hundred.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct History {
    pub file: Id,
    #[serde(default)]
    pub after: i64,
}
query!(History, "files.history", Vec<Version>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Conflicts {
    pub file: Id,
}
query!(Conflicts, "files.conflicts", Vec<Conflict>);

/// An address for the bytes of one version.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Content {
    pub file: Id,
    pub revision: i64,
}
query!(Content, "files.content", String);
/// Where the bytes are, for a token.
pub const CONTENT: &str = "/v2/files/content";

/// The pages of a PDF, drawn by the server, for a client that can't draw them itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPages {
    pub file: Id,
    pub revision: i64,
}
action!(GetPages, "/v2/files/pages", Pages);

/// The widest picture of a page, in pixels.
pub const MOST_WIDE: u32 = 2048;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pages {
    /// Width and height of each, in points. Both are 0 for a page that can't be read.
    pub sizes: Vec<(f32, f32)>,
    /// `{url}/{page}/{width}` is a picture of one page, counted from zero, at least that
    /// many pixels wide. Only a page that is much higher than wide can come smaller. It is
    /// a WebP or a JPEG.
    ///
    /// The address works for a few minutes without a session, as those of files do. Ask
    /// for a new one when a picture is refused.
    pub url: String,
}

/// What a page says and where, to select, search and read aloud.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPageText {
    pub file: Id,
    pub revision: i64,
    /// From zero.
    pub page: u32,
}
action!(GetPageText, "/v2/files/page-text", PageText);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageText {
    /// In the order in which the page draws it.
    pub text: String,
    /// For each `char`: left, top, right and bottom in points from the page's top left
    /// corner. All 0 for a space or a line end that isn't drawn.
    pub boxes: Vec<[f32; 4]>,
    /// False if the page has more letters than are given.
    pub complete: bool,
}

// --- Google Drive ---

/// What to show before a file is linked, in these words and in full.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetTerms {}
query!(GetTerms, "files.driveTerms", Terms);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Terms {
    /// Each is a paragraph.
    pub text: Vec<String>,
    /// Send it back with [`Link`]. It changes when the text does.
    pub id: String,
}

/// What the caller has picked in Google's picker, latest first. Nobody else can ask for
/// it, and a pick ends after a day. Connecting again opens the picker again.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPicked {}
action!(GetPicked, "/v2/files/drive/picked", Vec<Picked>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picked {
    pub connection: Id,
    pub drive_file: String,
    /// When it has to be picked again.
    pub until: i64,
    /// `None` if Drive didn't answer for it just now.
    pub seen: Option<PickedFile>,
    /// The file here that it is linked to already, if the caller may read that one.
    pub linked: Option<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedFile {
    /// `None` if Drive no longer says.
    pub name: Option<String>,
    pub can: PickedUse,
    /// Why not more than that.
    pub why: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickedUse {
    /// [`Link`] keeps both the same, and [`Import`] makes a copy.
    Link,
    /// Only [`Import`].
    Copy,
    Nothing,
}

/// Copies a file that was picked in Drive into a new file here, with the name that it has
/// there. Afterwards the two have nothing to do with each other. What isn't text, a
/// picture, an Office file or a PDF is refused.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Import {
    /// The caller's own connection to Google Drive.
    pub connection: Id,
    pub drive_file: String,
    /// As in [`Create`].
    pub file: Id,
    pub once: Once,
    pub place: FilePlace,
    #[serde(default)]
    pub people: Vec<Person>,
}
action!(Import, "/v2/files/drive/import", Saved);

/// Keeps a file that was picked in Drive the same here and there. The pick must not have
/// ended, see [`GetPicked`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Link {
    /// The caller's own connection to Google Drive.
    pub connection: Id,
    pub drive_file: String,
    /// Of the Aulora file to make, as in [`Create`].
    pub file: Id,
    pub place: FilePlace,
    #[serde(default)]
    pub people: Vec<Person>,
    /// [`Terms::id`] of the text that the person has read and agreed to.
    pub agreed: String,
}
action!(Link, "/v2/files/drive/link", Id);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", deny_unknown_fields)]
pub enum LinkStep {
    /// Try again what has paused.
    Retry,
    /// Go on after the file was put right in Drive.
    Resume,
    /// Go on with these readers and editors, from [`DriveLink::audience`].
    Approve { audience: String },
    /// This uncertain write has been looked at.
    Review { gap: i64 },
    /// This version is lost, and that is accepted.
    Acknowledge { gap: i64 },
    /// Here are the bytes of a version that couldn't be fetched.
    Supply { gap: i64, upload: Id },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decide {
    pub link: Id,
    pub step: LinkStep,
}
action!(Decide, "/v2/files/drive/decide", ());

/// How a link stands.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetLink {
    pub link: Id,
}
action!(GetLink, "/v2/files/drive/status", DriveLink);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Active,
    /// It waits for somebody. The reasons say for what.
    Blocked,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveLink {
    pub state: LinkState,
    pub reasons: Vec<String>,
    pub notices: Vec<String>,
    /// Who reads and edits the file now, for [`LinkStep::Approve`]. Only for editors.
    pub audience: Option<String>,
    /// The version that both sides have.
    pub revision: i64,
    pub gaps: Vec<Gap>,
    /// At least this many versions are pinned in Drive, and Aulora pins no more than
    /// `headroom` others.
    pub pinned: u32,
    pub headroom: u32,
    /// The next upload can make Drive delete old versions early.
    pub early_purge: bool,
    pub copy: Option<ConflictCopy>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gap {
    pub id: i64,
    pub reason: String,
    pub detail: String,
    pub reviewed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictCopy {
    pub drive_file: String,
    pub name: String,
    pub link: Option<Id>,
    pub delivered: bool,
    pub withheld: Option<String>,
}

/// Every link that stops when the caller disconnects Google Drive. Show them first, and
/// send their IDs along with the disconnect.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewDisconnect {}
query!(PreviewDisconnect, "files.driveAffected", Vec<AffectedLink>);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AffectedLink {
    pub link: Id,
    pub file: Id,
    /// A save that Drive doesn't have yet.
    pub unsent: bool,
    /// An upload whose outcome isn't known.
    pub uncertain: bool,
    /// A conflicted copy in Drive that others can see. Its access is theirs to end
    /// from then on.
    pub copy: bool,
}

/// What the file side has told somebody, newest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetNotices {}
query!(GetNotices, "files.notices", Vec<Notice>);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    /// `push`, `gap`, `conflict`, `reminder` or `access`.
    pub kind: String,
    pub file: Id,
    pub lines: Vec<String>,
    pub at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_look_as_the_guide_says() {
        let place = serde_json::to_value(FilePlace::Channel(Id::new("c").unwrap())).unwrap();
        assert_eq!(place, json!({"kind": "channel", "id": "c"}));
        let step: LinkStep = serde_json::from_value(json!({"do": "review", "gap": 4})).unwrap();
        assert!(matches!(step, LinkStep::Review { gap: 4 }));
        let keep: Decision =
            serde_json::from_value(json!({"kind": "keep", "side": "current"})).unwrap();
        assert!(matches!(
            keep,
            Decision::Keep {
                side: Side::Current
            }
        ));
        assert_eq!(Save::PATH, "/v2/files/save");
    }
}
