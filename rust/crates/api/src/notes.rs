//! The shared Markdown notes of a workspace.
//!
//! The stream `notes` carries the library: folders, tags and a summary of each
//! note. A client that has a note open reads it again when its revision moves.
//! Private notes about a member are something else.
use crate::{Command, Id, Query, access::Cursor};
use serde::{Deserialize, Serialize};

/// Characters.
pub const MAX_TITLE: usize = 200;
pub const MAX_BODY: usize = 100_000;
pub const MAX_FOLDER_NAME: usize = 80;
pub const MAX_TAG_NAME: usize = 32;
/// In one workspace.
pub const MAX_FOLDERS: usize = 500;
pub const MAX_NOTES: usize = 2000;
pub const MAX_TAGS: usize = 200;
/// Kept for each note. The oldest goes first.
pub const MAX_REVISIONS: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: Id,
    pub parent: Option<Id>,
    /// Empty if what is stored can't be opened.
    pub name: String,
    /// Among its siblings.
    pub position: i32,
    /// Goes up when its name or place changes. What a device kept from before there was one
    /// has none.
    #[serde(default)]
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: Id,
    /// Empty if what is stored can't be opened.
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    /// Goes up when its name or color changes. What a device kept from before there was one
    /// has none.
    #[serde(default)]
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: Id,
    /// `None` is unfiled.
    pub folder: Option<Id>,
    pub title: String,
    /// The start of the first line. Empty for an empty note.
    pub preview: String,
    pub tags: Vec<Id>,
    pub creator: Id,
    pub last_editor: Id,
    pub created_at: i64,
    pub updated_at: i64,
    /// Goes up with every change that the history records.
    pub revision: i64,
    pub archived: bool,
    /// What is stored can't be opened, so the texts are empty.
    pub damaged: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub summary: NoteSummary,
    pub body: String,
}

/// The snapshot of `notes`. Its events are `folder` ([`FolderChange`]), `tag`
/// ([`TagChange`]) and `note` ([`NoteChange`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    /// By position, whatever their parent is.
    pub folders: Vec<Folder>,
    pub tags: Vec<Tag>,
    /// Last changed first, with the archived ones.
    pub notes: Vec<NoteSummary>,
    /// Continue with [`ListNotes`] if there were too many for one message.
    pub next: Option<Cursor>,
}

/// `folder` is `None` once it is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderChange {
    pub id: Id,
    pub folder: Option<Folder>,
}

/// `tag` is `None` once it is deleted. Remove it from every note then: they get
/// no event of their own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagChange {
    pub id: Id,
    pub tag: Option<Tag>,
}

/// `note` is `None` once it is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteChange {
    pub id: Id,
    pub note: Option<NoteSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotePage {
    pub notes: Vec<NoteSummary>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisionAction {
    Created,
    /// The text changed, or more than one thing.
    Updated,
    Renamed,
    Moved,
    Tagged,
    Archived,
    Restored,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionEntry {
    /// The note's revision after this change.
    pub number: i64,
    pub actor: Id,
    pub action: RevisionAction,
    pub at: i64,
}

/// Everything that a revision keeps of a note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteText {
    pub title: String,
    pub body: String,
    pub folder_id: Option<Id>,
    pub tag_ids: Vec<Id>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub entry: RevisionEntry,
    /// `None` for a new note, and if what is stored can't be opened.
    pub before: Option<NoteText>,
    pub after: Option<NoteText>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteHit {
    pub id: Id,
    pub title: String,
    pub snippet: String,
    /// Higher is better. It can be compared between pages.
    pub score: u32,
    pub archived: bool,
    pub updated_at: i64,
}

/// One page of a search. It looks at the notes that changed last first, and
/// ranks what it found on this page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    /// Best first.
    pub hits: Vec<NoteHit>,
    /// How many notes this page looked at.
    pub scanned: usize,
    /// Older notes haven't been looked at yet. Say so, or ask for them.
    pub next: Option<Cursor>,
}

requests! { Command:
    CreateFolder("notes.create_folder") -> Id {
        name: String,
        #[serde(default)]
        parent: Option<Id>,
    }
    /// Returns the new revision. If someone else renamed or moved the folder since
    /// `revision`, nothing changes and the answer is a conflict.
    RenameFolder("notes.rename_folder") -> i64 {
        folder: Id,
        revision: i64,
        name: String,
    }
    /// To the end of another folder, or of the top level. Never into itself. The revision
    /// is as with [`RenameFolder`].
    MoveFolder("notes.move_folder") -> i64 {
        folder: Id,
        revision: i64,
        parent: Option<Id>,
    }
    /// Only an empty one. Archived notes count.
    DeleteFolder("notes.delete_folder") -> () {
        folder: Id,
        /// The one that the person saw when they were asked. If there is another one by now,
        /// nothing is deleted and the answer is a conflict. An older client doesn't say it.
        #[serde(default)]
        revision: Option<i64>,
    }
    CreateNote("notes.create", LARGE = true) -> Id {
        title: String,
        body: String,
        #[serde(default)]
        folder: Option<Id>,
        #[serde(default)]
        tags: Vec<Id>,
    }
    /// Fields left out stay as they are, and a `null` folder means unfiled.
    /// Returns the new revision. If someone else changed the note since
    /// `revision`, nothing is saved and the answer is a conflict.
    UpdateNote("notes.update", LARGE = true) -> i64 {
        note: Id,
        revision: i64,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default, deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
        folder: Option<Option<Id>>,
        #[serde(default)]
        tags: Option<Vec<Id>>,
    }
    ArchiveNote("notes.archive") -> () {
        note: Id,
        archived: bool,
    }
    /// For good, with its history.
    DeleteNote("notes.delete") -> () {
        note: Id,
        /// As with [`DeleteFolder`].
        #[serde(default)]
        revision: Option<i64>,
    }
    CreateTag("notes.create_tag") -> Id {
        name: String,
        color: String,
    }
    /// Fields left out stay as they are. The revision is as with [`RenameFolder`].
    UpdateTag("notes.update_tag") -> i64 {
        tag: Id,
        revision: i64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
    }
    /// Also takes it off every note.
    DeleteTag("notes.delete_tag") -> () {
        tag: Id,
        /// As with [`DeleteFolder`].
        #[serde(default)]
        revision: Option<i64>,
    }
}

impl UpdateNote {
    /// Changes nothing yet.
    pub fn new(note: Id, revision: i64) -> Self {
        Self {
            note,
            revision,
            title: None,
            body: None,
            folder: None,
            tags: None,
        }
    }
}

requests! { Query:
    /// Last changed first.
    ListNotes("notes.list") -> NotePage {
        before: Option<Cursor>,
    }
    GetNote("notes.note") -> Note {
        note: Id,
    }
    /// Newest first, without the texts.
    NoteHistory("notes.history") -> Vec<RevisionEntry> {
        note: Id,
    }
    GetRevision("notes.revision") -> Revision {
        note: Id,
        number: i64,
    }
    /// Notes with any of the words, or with a word that starts with one.
    SearchNotes("notes.search") -> SearchPage {
        text: String,
        #[serde(default)]
        before: Option<Cursor>,
    }
}
