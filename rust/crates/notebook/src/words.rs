//! What an app says about notes, in the words that the web client uses.

use aulora_api::notes::{RevisionAction, Tag};
use aulora_client_notes::{Order, Refusal, Which};

use crate::{Notebook, Saving, Search};

pub const OFFLINE: &str = "You’re offline. Try again once you’re connected.";
pub const NOT_ALLOWED: &str = "Your roles don’t allow this.";
pub const TIMEOUT: &str = "You can read, but not take part right now.";
/// Before the server has said what someone may do.
pub const UNKNOWN: &str = "The notes are still loading. Try again in a moment.";
pub const TOO_BUSY: &str = "Others are changing this note right now. Try again.";
pub const CHANGED: &str = "Someone else has just changed this text. Look at it again.";
pub const NOT_OPEN: &str = "This note isn’t open any more.";
pub const SAVE_FIRST: &str = "Save or discard what you wrote first.";
pub const UNNAMED: &str = "A note needs a title.";
pub const SAME: &str = "The note has this text already.";
pub const TOO_NEW: &str = "The server sent something that this version of Aulora can’t read.";
pub const DAMAGED: &str = "This note can’t be read, so it can’t be changed either.";
pub const UNREADABLE: &str = "This version can’t be read.";
/// Who can read a note.
pub const READERS: &str = "Everyone in the workspace who may see notes can read this note.";

/// Somebody else moved the folder that someone chooses a place for.
pub const MOVED: &str = "Someone else has moved this folder meanwhile. The list shows where it is.";

/// The server has done what somebody sent under this name. They have written on in the same field,
/// which is still open.
pub fn done(name: &str) -> String {
    format!("“{name}” is saved. What you have written since then isn’t.")
}

/// The colors on offer for tags, with names for those who can't see them.
pub const COLORS: [(&str, &str); 8] = [
    ("Orange", "#c2410c"),
    ("Red", "#be123c"),
    ("Pink", "#a21caf"),
    ("Violet", "#6d28d9"),
    ("Blue", "#1d4ed8"),
    ("Teal", "#0f766e"),
    ("Green", "#15803d"),
    ("Brown", "#854d0e"),
];

/// What is stored can be damaged, and then it has no name. `what` says what it is.
pub fn named(name: &str, what: &str) -> String {
    if name.is_empty() {
        format!("A {what} that can’t be read")
    } else {
        name.to_owned()
    }
}

/// Somebody else gave a folder this name while someone was renaming it.
pub fn renamed(other: &str) -> String {
    let name = named(other, "folder");
    format!("Someone else has renamed this folder to “{name}” meanwhile.")
}

/// Somebody else changed the same of a tag as someone here. This is the tag now.
pub fn retagged(now: &Tag) -> String {
    let name = named(&now.name, "tag");
    let known = COLORS.iter().find(|(_, code)| *code == now.color);
    let color = known.map_or(now.color.as_str(), |(color, _)| *color);
    format!(
        "Someone else has changed this tag meanwhile. Its name is “{name}” now, and its color is \
         {color}."
    )
}

/// What comes first in a list, for someone who chooses it under "Sort by".
pub const ORDERS: [(Order, &str); 3] = [
    (Order::Updated, "Recently updated"),
    (Order::Created, "Recently created"),
    (Order::Title, "Title (A–Z)"),
];

/// For a screen reader, once someone has chosen it.
pub fn sorted(order: Order) -> &'static str {
    match order {
        Order::Updated => "The notes that changed last come first.",
        Order::Created => "The newest notes come first.",
        Order::Title => "The notes are in the order of their titles.",
    }
}

/// What a list of notes is called.
pub fn place(book: &Notebook, which: &Which) -> String {
    let shelves = book.shelves();
    match which {
        Which::All => "All notes".into(),
        Which::Unfiled => "Without a folder".into(),
        Which::Archived => "Archive".into(),
        Which::Folder(id) => {
            let folder = shelves.and_then(|shelves| shelves.folder(id));
            named(folder.map_or("", |folder| &folder.name), "folder")
        }
        Which::Tag(id) => {
            let tags = shelves.map(|shelves| shelves.tags()).unwrap_or_default();
            let tag = tags.into_iter().find(|tag| tag.id == *id);
            named(tag.map_or("", |tag| &tag.name), "tag")
        }
    }
}

/// In a comparison, for the lines that are the same in both texts and aren't shown.
pub fn skipped(many: usize) -> String {
    match many {
        1 => "One line is the same".into(),
        _ => format!("{many} lines are the same"),
    }
}

pub(crate) const UNREAD: &str = "This device can’t read a change to a note that isn’t saved yet. \
                                 It is still there, and Aulora tries again.";
pub(crate) const UNDELETED: &str = "This device can’t delete the change to a note that you took \
                                    back. If you close Aulora now, the change is saved after the \
                                    next start.";

pub(crate) fn refusal(why: Refusal) -> &'static str {
    match why {
        Refusal::Timeout(_) => TIMEOUT,
        Refusal::NotAllowed => NOT_ALLOWED,
    }
}

/// Whether what someone wrote is saved. Nothing if there is nothing to say.
pub fn saving(saving: &Saving) -> Option<String> {
    Some(match saving {
        Saving::Nothing => return None,
        Saving::Saved => "Saved".into(),
        Saving::Waiting => "Not saved yet…".into(),
        Saving::Sending => "Saving…".into(),
        Saving::Offline => "Not saved: you’re offline. This device keeps what you wrote.".into(),
        Saving::Contested => "Not saved: someone else has changed the same text.".into(),
        Saving::Earlier => {
            "Not saved: you wrote another text here before, and Aulora could only read it now. \
             Choose one of them."
                .into()
        }
        Saving::Unnamed => "Not saved: a note needs a title.".into(),
        Saving::TooLong { over } => {
            format!("Not saved. This is {over} characters too long.")
        }
        Saving::Refused(why) => format!("Not saved. {why}"),
        Saving::Gone => "Not saved: someone has deleted this note. Copy what you need, or make a \
                         new note of it."
            .into(),
        Saving::Undeleted => UNDELETED.into(),
        Saving::Unkept => "Not saved, and this device can’t keep it either. Copy what you need \
                           before you close Aulora."
            .into(),
    })
}

/// What was found, and what hasn't been searched. Nothing before someone looks for something.
pub fn found(search: &Search) -> String {
    if search.text().is_empty() {
        return String::new();
    }
    let found = match search.hits().len() {
        0 => "No note was found".to_owned(),
        1 => "One note was found".into(),
        many => format!("{many} notes were found"),
    };
    if let Some(why) = search.problem() {
        return format!("{found} by title and first line. {why}");
    }
    if search.is_busy() {
        return "Searching…".into();
    }
    if search.has_more() {
        let scanned = search.scanned();
        return format!(
            "{found} in the {scanned} that changed last. Older ones haven’t been searched."
        );
    }
    format!("{found}.")
}

pub fn action(action: RevisionAction) -> &'static str {
    match action {
        RevisionAction::Created => "Created",
        RevisionAction::Updated => "Changed",
        RevisionAction::Renamed => "Renamed",
        RevisionAction::Moved => "Moved",
        RevisionAction::Tagged => "Tags changed",
        RevisionAction::Archived => "Archived",
        RevisionAction::Restored => "Restored",
        RevisionAction::Deleted => "Deleted",
    }
}
