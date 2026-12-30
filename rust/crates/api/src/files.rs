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
    documents::{CellContent, Content as Holds, Edits},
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
    /// One that a player can begin with, by its bytes. The download says which kind.
    Film,
    /// The same.
    Sound,
    /// Everything else, and whatever a newer server knows more of. It has no preview. **Never open
    /// it by itself:** a client offers to save it, with the same words as for any other file.
    #[serde(other)]
    Other,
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
    /// Set if Google wrote it as a copy of a document.
    #[serde(default)]
    pub copy_of: Option<CopyOf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyOf {
    /// How old the document was when it was fetched last, and when that was.
    pub modified_at: i64,
    pub fetched_at: i64,
    /// The document, if it is in the caller's own list. Then [`RefreshCopy`] can fetch it.
    pub google: Option<Id>,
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
    /// Both then wait for a decision, as after a stale [`Save`]. If `base` is a version that waits
    /// for one already, they go into that, whether they fit the current one or not.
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
    /// One version made of both: that of `side` with these steps, which count places in it. The
    /// server writes the file, so a client needs to know no format.
    Edited {
        side: Side,
        edits: Edits,
    },
    /// This side stays here. The other becomes a file of its own, without a Drive link.
    KeepBoth {
        side: Side,
        file: Id,
        name: String,
        place: FilePlace,
        /// Who had the file when somebody decided this, as in [`Share`].
        seen: Vec<Person>,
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
    /// From [`Told::versions`], as for [`Share`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked: Option<i64>,
}
command!(Move, "files.move", ());

/// Sets everybody but the owner who may use the file wherever it is.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Share {
    pub file: Id,
    /// Who they were when somebody decided this, from [`File::people`]. If they are others by now,
    /// it is refused with [`Code::Conflict`](crate::Code::Conflict): the new list would give
    /// access back to whoever has just lost it.
    pub seen: Vec<Person>,
    pub people: Vec<Person>,
    /// From [`Told::versions`]. If somebody can read the file by this who can't now, and it is of a
    /// kind that [`GetTells`] looks at, nothing happens without it, or if there are more versions
    /// by now. Then ask again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked: Option<i64>,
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

/// What has pages: everything after the question for them is the same for both.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PageSource {
    /// A version of a file.
    File { file: Id, revision: i64 },
    /// What a message or a card carries. Whoever may download it gets its pages too, and
    /// nobody but its uploader once its last message is deleted.
    Attachment { attachment: Id },
}

/// The pages of a PDF, drawn by the server, for a client that can't draw them itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPages {
    pub of: PageSource,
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

/// Where the pictures of a presentation are, for one version of the file.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetImages {
    pub file: Id,
    pub revision: i64,
}
action!(GetImages, "/v2/files/images", Images);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Images {
    /// [`Images::of`] makes the address of one picture from it. It works for a few minutes
    /// without a session, as those of files do.
    pub url: String,
}

impl Images {
    /// The address of a picture, by [`Image::part`](crate::documents::Image::part). It is a
    /// PNG, a JPEG or a WebP. Anything else in the file is refused, such as a drawing of Windows.
    pub fn of(&self, part: &str) -> String {
        let mut address = format!("{}?part=", self.url);
        for own in part.bytes() {
            match own {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                    address.push(char::from(own));
                }
                own => address.push_str(&format!("%{own:02X}")),
            }
        }
        address
    }
}

/// What a page says and where, to select, search and read aloud.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetPageText {
    pub of: PageSource,
    /// From zero.
    pub page: u32,
}
action!(GetPageText, "/v2/files/page-text", PageText);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageText {
    /// In the order in which the page draws it, and between it what fields and text boxes
    /// say. A box to tick is `\u{2611}` or `\u{2610}`.
    pub text: String,
    /// For each `char`: left, top, right and bottom in points from the page's top left
    /// corner. All 0 for a space or a line end that isn't drawn. The letters of a field share
    /// its place in equal parts.
    pub boxes: Vec<[f32; 4]>,
    /// False if the page has more letters than are given.
    pub complete: bool,
    /// Some characters can't be drawn, because their font isn't in the file. **Say so beside
    /// the page**, or somebody takes the holes for what is in it.
    #[serde(default)]
    pub missing: bool,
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

/// What Drive's history of a picked file holds. **Show it with [`Terms`] before somebody links the
/// file.** The pick must not have ended.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetDriveHistory {
    pub connection: Id,
    pub drive_file: String,
}
action!(GetDriveHistory, "/v2/files/drive/history", DriveHistory);

/// Drive can leave versions out when it lists them, so there are at least so many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveHistory {
    pub versions: u32,
    /// Those that are kept for good, by anybody. A file has room for 200.
    pub pinned: u32,
    pub unpinned: u32,
    /// Aulora pins no more than so many others.
    pub headroom: u32,
    /// The next upload can make Drive delete old versions before their 30 days are over.
    pub early_purge: bool,
}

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
    /// A Google Doc, Sheet or Slides file, which stays in Drive: [`AddGoogle`].
    Google,
    Nothing,
}

/// Copies a file that was picked in Drive into a new file here, with the name that it has
/// there. Afterwards the two have nothing to do with each other. Every kind of file can be
/// copied, except for Google's own.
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

// --- Google Docs, Sheets and Slides ---
//
// They stay in Drive, and nothing here ever writes to one. Each person has a list of their
// own, with their own access to Google: nobody else sees that a document is in it.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoogleKind {
    Document,
    Spreadsheet,
    Presentation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleFile {
    pub id: Id,
    /// As of the last look. `None` if it can't be opened any more.
    pub name: Option<String>,
    pub kind: GoogleKind,
    /// When it last changed, as of the last look.
    pub modified_at: i64,
    pub added_at: i64,
    /// False once the connection has ended. Picking it again brings it back.
    pub connected: bool,
}

/// Puts a document that was picked into the caller's list. Again gives the same one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddGoogle {
    pub connection: Id,
    pub drive_file: String,
}
action!(AddGoogle, "/v2/files/google/add", GoogleFile);

/// The caller's list, those that changed last first. It doesn't ask Google.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetGoogleFiles {}
query!(GetGoogleFiles, "files.google", Vec<GoogleFile>);

/// Takes it off the list. The document and its copies stay.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoveGoogle {
    pub google: Id,
}
command!(RemoveGoogle, "files.removeGoogle", ());

/// Asks Google how it stands now.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenGoogle {
    pub google: Id,
}
action!(OpenGoogle, "/v2/files/google/open", OpenedGoogle);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedGoogle {
    pub file: GoogleFile,
    pub trashed: bool,
    /// What a copy can be. Empty if its owner allows none, and then there is no view either.
    pub formats: Vec<Format>,
    /// Files here that Google wrote from it, latest first.
    pub copies: Vec<Id>,
}

/// What a Google document holds right now, one tab at a time and one part after another. It
/// is the model of an Office file, so the same editor shows it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadGoogle {
    pub google: Id,
    /// The first one without it. A sheet of a spreadsheet is named by its title.
    #[serde(default)]
    pub tab: Option<String>,
    /// The cells to read of a sheet, such as `A1:Z200`, at most 50,000. Ask for more as
    /// somebody scrolls.
    #[serde(default)]
    pub range: Option<String>,
    /// From the answer to the first part, for the others. If an answer has another one,
    /// the document has changed: start again with part 0.
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub part: usize,
}
action!(ReadGoogle, "/v2/files/google/read", GoogleContent);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleContent {
    /// Google's name for what was read. An edit says it.
    pub revision: String,
    /// What the person may do in Google counts, and whether everything in this tab can be
    /// told for certain.
    pub can_edit: bool,
    pub tabs: Vec<GoogleTab>,
    /// The one that is shown.
    pub tab: String,
    pub parts: usize,
    pub content: Holds,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleTab {
    /// Of a sheet it is its name.
    pub id: String,
    /// Google's own number of a sheet. Another one can get the name of one that was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<i64>,
    pub title: String,
    /// 0 for one that is inside no other. Those inside a tab follow it.
    pub level: u32,
    /// Of a sheet: how many rows and columns it has.
    #[serde(default)]
    pub size: Option<(u32, u32)>,
}

/// Changes a Google document in Google, in the name and with the rights of whoever asks.
///
/// **Keep what was typed until the answer is `Saved`.** Without an answer, or after
/// `unavailable`, send the same request with the same `save` again. The server then finds
/// out whether the change is in before it sends anything.
///
/// For a spreadsheet the editor's help has to say once: "If you and somebody in Google
/// Sheets change the same cell within the same second, only one of the two stays. The other
/// is in Google's version history." No answer can tell that it happened.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditGoogle {
    pub google: Id,
    pub once: Once,
    /// The revision that the change counts places in, from [`GoogleContent`].
    #[serde(default)]
    pub revision: Option<String>,
    pub change: GoogleChange,
}
action!(EditGoogle, "/v2/files/google/edit", EditedGoogle);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "do",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum GoogleChange {
    /// At most 100 steps. All are made, or none.
    Edit {
        /// Of a Google Doc. Steps of a spreadsheet name their sheet.
        #[serde(default)]
        tab: Option<String>,
        edits: Edits,
    },
    /// Of a Google Doc, as the next two: an empty tab behind this one, or in front of all.
    AddTab {
        title: String,
        #[serde(default)]
        after: Option<String>,
    },
    /// `seen` is what it was called.
    RenameTab {
        tab: String,
        seen: String,
        title: String,
    },
    RemoveTab {
        tab: String,
        seen: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum EditedGoogle {
    /// It is in the document.
    Saved {
        /// The document's by now, to go on from. `None` if it couldn't be read again. If the
        /// server can't prove that nobody else was there, it takes from here only what it can
        /// compare, such as plain values in a spreadsheet. Anything else is `Moved` until the
        /// document was read again.
        revision: Option<String>,
        /// The document reads differently than after this change alone, or can: read it again
        /// before anything else is sent.
        merged: bool,
        /// Whether the result was compared at all. If not, read it again as well.
        checked: bool,
        /// Paragraphs or cells of this change that hold something else now, because
        /// somebody wrote at the same time. **Show each with what the person wanted**, so
        /// that they can look and put it back. Nothing is put back by itself.
        review: Vec<Review>,
    },
    /// Nothing was changed, because the document is another one by now. Read it again, show
    /// that beside what was typed, and make the change again there.
    Moved {
        revision: Option<String>,
        why: String,
    },
    /// Google never answered, and somebody has written since. Nobody can say whether the
    /// change is in, and it isn't sent again by itself. Show the document beside what was
    /// typed and let the person decide.
    Unsure { revision: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    /// What it should read.
    pub yours: String,
    /// Where it is and what it reads now, if it can be found.
    pub at: Option<Place>,
    pub now: Option<String>,
    /// Only for a cell, and always for one: the same as what it holds. The words alone don't say
    /// whether `=1+1` is a formula or a text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<ReviewedCell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedCell {
    pub yours: CellContent,
    /// The format that the number in `yours` was meant in, and `General` for none, as in
    /// [`SheetEdit::Set`](crate::documents::SheetEdit::Set). `20` dollars aren't `20` euros. Nothing if
    /// nobody said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    pub now: Option<CellContent>,
}

/// Named as the edits of its kind name it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum Place {
    Paragraph {
        index: usize,
    },
    Cell {
        sheet: String,
        cell: String,
    },
    /// On a slide.
    Text {
        slide: usize,
        text: usize,
        paragraph: usize,
    },
}

/// What it holds, by way of a copy that isn't kept. Google writes that as an Office file,
/// so it can look different than in Google. Nothing can be changed in it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewGoogle {
    pub google: Id,
    /// From the answer to the first part, for the others. If the next answer has another
    /// one, the document has changed: start again with part 0.
    #[serde(default)]
    pub modified_at: Option<i64>,
    #[serde(default)]
    pub part: usize,
}
action!(ViewGoogle, "/v2/files/google/view", GoogleView);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleView {
    pub modified_at: i64,
    pub parts: usize,
    pub content: Holds,
}

/// Has Google write a copy into a new file here. Whoever may read that file reads what the
/// document held at that moment, whatever their access in Google is.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyGoogle {
    pub google: Id,
    /// One of [`OpenedGoogle::formats`].
    pub format: Format,
    /// As in [`Create`].
    pub file: Id,
    pub once: Once,
    pub place: FilePlace,
    #[serde(default)]
    pub people: Vec<Person>,
}
action!(CopyGoogle, "/v2/files/google/copy", Saved);

/// Fetches a copy again, as a new version of the same file. If somebody has changed the
/// copy since, nothing is overwritten: [`Saved::conflict`] says what to decide.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RefreshCopy {
    pub file: Id,
    pub once: Once,
}
action!(RefreshCopy, "/v2/files/google/refresh", Refreshed);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Refreshed {
    /// The document is as it was.
    Unchanged {
        modified_at: i64,
    },
    Saved {
        saved: Saved,
    },
}

// --- Before others can read a picture ---

/// Whether a file says where it was taken, or when and with what. **Ask this before a file goes
/// where others can read it**, by moving or sharing it, and ask the person first if it does or
/// if nobody can tell. Drive keeps what somebody uploaded, so nothing is taken out by itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetTells {
    pub file: Id,
}
action!(GetTells, "/v2/files/tells", Told);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Told {
    /// The current version when it was looked at, for [`CopyClean`].
    pub revision: i64,
    /// So many versions there were, also those beside the current one. Every other one makes it
    /// more. Give it to [`Share`] and [`Move`], so that nobody gets one that nobody has looked at.
    pub versions: i64,
    pub current: Finding,
    /// All other versions together that are still kept. Whoever may read the file can open
    /// them too, so sharing the file as it is shares what they say.
    pub older: Finding,
}

/// Nothing of it is set if the picture says nothing, and for a file that is no picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Finding {
    /// Where it was taken.
    pub place: bool,
    /// When, with what, or by whom.
    pub camera: bool,
    /// Something couldn't be looked at for certain, so it can say either.
    pub unsure: bool,
}

impl Finding {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// Copies one version of a picture into a new file without place and camera data. The original
/// and all of its versions stay as they are and where they are, so **say that there are two
/// files then**. The copy has no history and no link to Drive. A picture that can't be cleaned
/// for certain is refused.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyClean {
    pub file: Id,
    /// From [`Told::revision`].
    pub revision: i64,
    /// Of the new file, as in [`Create`].
    pub copy: Id,
    pub once: Once,
    pub name: String,
    pub place: FilePlace,
    /// Who had the original when somebody decided this, as in [`Share`].
    pub seen: Vec<Person>,
    #[serde(default)]
    pub people: Vec<Person>,
}
action!(CopyClean, "/v2/files/copy-clean", Saved);

/// Copies one version of a PDF into a new file in which its highlights and drawings are a part of
/// the pages, so that every program shows and prints them. Comments stay as they are, and so does a
/// mark that somebody has written something to, because nobody could read those words any more. The copy is the caller's own, and has no history and no link to
/// Drive. **It isn't a way to hide something:** whoever has it can still get the pages without the
/// marks out of it. One without anything to draw is refused.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyDrawn {
    pub file: Id,
    pub revision: i64,
    /// Of the new file, as in [`Create`].
    pub copy: Id,
    pub once: Once,
    pub name: String,
}
action!(CopyDrawn, "/v2/files/copy-drawn", Saved);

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Ends the link for good, for those who have [`DriveLink::ending`]. Both files stay as they
    /// are. `seen` is that, as the person was shown it: if more is open by now, nothing happens,
    /// and they are to look again.
    End { seen: Ending },
}

/// What is still open on a link. Say it before the link is ended. Whatever only one side has
/// stays there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ending {
    /// Drive doesn't have the newest version from here.
    pub unsent: bool,
    /// An upload may still arrive, or waits for somebody to look at it.
    pub uncertain: bool,
    /// Drive has a version that isn't here yet.
    pub missing: bool,
    /// Both sides have changed, and nobody has decided yet.
    pub conflict: bool,
    /// There is a separate copy in Drive. It stays, and so does who can see it.
    pub copy: bool,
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
    /// Since when a version waits for its turn, once that has taken ten minutes. Nobody has to do
    /// anything about it.
    #[serde(default)]
    pub waiting_since: Option<i64>,
    /// Who reads and edits the file now, for [`LinkStep::Approve`]. Only for editors.
    pub audience: Option<String>,
    /// Whose Google account it uses, so that others know whom to ask. Only for editors.
    #[serde(default)]
    pub holder: Option<Id>,
    /// The version that both sides have.
    pub revision: i64,
    pub gaps: Vec<Gap>,
    #[serde(default)]
    pub history: DriveHistory,
    pub copy: Option<ConflictCopy>,
    /// This is the link of the copy that Drive has while both versions wait for a decision. It
    /// only sends, and it isn't among [`Opened::links`] any more once somebody has decided.
    #[serde(default)]
    pub is_copy: bool,
    /// Only for those who may end the link: whoever linked the file, whoever's Google account it
    /// uses, and whoever manages the file. For [`LinkStep::End`].
    #[serde(default)]
    pub ending: Option<Ending>,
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

/// Those of these files that this person can still read. A device that keeps files for reading
/// without a connection asks at each new one, and forgets the rest. Up to 200.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Readable {
    pub files: Vec<Id>,
}
query!(Readable, "files.readable", Vec<Id>);

/// What the file side has told somebody, newest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetNotices {}
query!(GetNotices, "files.notices", Vec<Notice>);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    /// The `subject` of its entry in "For you". Nothing for an older one, which has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Id>,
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
    fn the_name_of_a_picture_stays_one_part_of_its_address() {
        let images = Images {
            url: "/v2/files/content/t/image".into(),
        };
        assert_eq!(
            images.of("ppt/media/a b&c=ü.png"),
            "/v2/files/content/t/image?part=ppt%2Fmedia%2Fa%20b%26c%3D%C3%BC.png"
        );
    }

    #[test]
    fn requests_look_as_the_guide_says() {
        let place = serde_json::to_value(FilePlace::Channel(Id::new("c").unwrap())).unwrap();
        assert_eq!(place, json!({"kind": "channel", "id": "c"}));
        let step: LinkStep = serde_json::from_value(json!({"do": "review", "gap": 4})).unwrap();
        assert!(matches!(step, LinkStep::Review { gap: 4 }));
        // What a newer server knows of besides doesn't get in the way.
        let seen = json!({"unsent": true, "later": true});
        let step: LinkStep = serde_json::from_value(json!({"do": "end", "seen": seen})).unwrap();
        let LinkStep::End { seen } = step else {
            panic!("{step:?}");
        };
        let unsent = Ending {
            unsent: true,
            ..Ending::default()
        };
        assert_eq!(seen, unsent);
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

    #[test]
    fn a_format_that_nobody_knows_yet_is_another_file() {
        for (wire, format) in [
            ("film", Format::Film),
            ("text", Format::Text),
            ("other", Format::Other),
            ("hologram", Format::Other),
        ] {
            assert_eq!(
                serde_json::from_value::<Format>(json!(wire)).unwrap(),
                format
            );
        }
        // One of them doesn't take the others of its list along.
        let all: Vec<Format> = serde_json::from_value(json!(["pdf", "hologram"])).unwrap();
        assert_eq!(all, [Format::Pdf, Format::Other]);
        assert_eq!(
            json!([Format::Sound, Format::Other]),
            json!(["sound", "other"])
        );
    }

    #[test]
    fn a_file_and_an_attachment_are_asked_for_in_the_same_way() {
        let id = |text: &str| Id::new(text).unwrap();
        let file = PageSource::File {
            file: id("f1"),
            revision: 3,
        };
        let attachment = PageSource::Attachment {
            attachment: id("a1"),
        };
        let json_of = |of| serde_json::to_value(GetPages { of }).unwrap();
        assert_eq!(
            json_of(file),
            json!({"of": {"kind": "file", "file": "f1", "revision": 3}})
        );
        assert_eq!(
            json_of(attachment),
            json!({"of": {"kind": "attachment", "attachment": "a1"}})
        );
    }
}
