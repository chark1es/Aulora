//! What an app says about notes, in the words that the web client uses.

use aulora_api::notes::RevisionAction;
use aulora_client_notes::Refusal;

use crate::{Saving, Search};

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
        Saving::Unnamed => "Not saved: a note needs a title.".into(),
        Saving::TooLong { over } => {
            format!("Not saved. This is {over} characters too long.")
        }
        Saving::Refused(why) => format!("Not saved. {why}"),
        Saving::Gone => "Not saved: someone has deleted this note. Copy what you need, or make a \
                         new note of it."
            .into(),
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
