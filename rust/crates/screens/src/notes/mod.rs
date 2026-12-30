//! Notes on a phone: the library with its folders and tags, a note to read and then to write
//! in, its history, and what happens when others change the same text. `aulora-notebook` keeps
//! all of it current and decides what is allowed. This says what each screen shows and what a
//! tap means.

mod acts;
mod desks;
mod library;
mod note;
mod write;

use aulora_account::Account;
use aulora_api::Id;
use aulora_client_chat::{document::Tick, seen};
use aulora_client_notes::{Order, Which};
use aulora_notebook::{Age, Doing, Notebook, Now, words};
use serde::{Deserialize, Serialize};

use self::desks::Desk;
pub(crate) use self::desks::Desks;
use crate::{
    asking,
    rows::List,
    view::{Action, Row, Shape, View},
};

/// What someone gives a name to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Name {
    /// A new note, in this folder or with this tag.
    Note(Which),
    /// A new folder, perhaps inside another one.
    Folder(Option<Id>),
    Rename(Id),
    Tag,
    EditTag(Id),
}

/// Something that can't be undone, so someone is asked first. Each one says what they saw then, by
/// its revision or as a [`seen::Seen`]. Until the yes, others can change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sure {
    DeleteNote(Id, i64),
    DeleteFolder(Id, i64),
    DeleteTag(Id, i64),
    /// Throws away what someone wrote in a note that is gone.
    Discard(Id, seen::Seen),
    TakeTheirs(Id, seen::Seen),
    /// An earlier start left another text of a note, and the one that is written there now stays.
    KeepThis(Id, seen::Seen),
    /// The same, and the earlier one stays.
    TakeEarlier(Id, seen::Seen),
    /// Brings back this version of a note, over this revision of the note.
    Restore(Id, i64, i64),
}

/// What can be open of notes, on top of a workspace's first screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    /// The folders and tags, and the way to every list.
    Home,
    List(Which),
    /// What can be done with a folder or a tag.
    Menu(Which),
    /// Where this folder can go.
    Into(Id),
    Search,
    /// A note to read.
    Note(Id),
    /// Its fields, on top of that.
    Write(Id),
    /// What the text will look like that someone writes.
    Preview(Id),
    Details(Id),
    /// The folder that a note is in.
    Folder(Id),
    Tags(Id),
    Links(Id),
    /// What differs from what somebody else wrote in the same place.
    Conflict(Id),
    History(Id),
    Version(Id, i64),
    Name(Name),
}

impl Pane {
    /// Whether it is there again after a restart. What someone wrote in a note comes back with
    /// it, because the phone keeps that as a draft.
    pub(crate) fn lasts(&self) -> bool {
        matches!(
            self,
            Self::Home | Self::List(_) | Self::Note(_) | Self::Write(_)
        )
    }

    /// The note that has to be open for it.
    fn note(&self) -> Option<&Id> {
        match self {
            Self::Note(note)
            | Self::Write(note)
            | Self::Preview(note)
            | Self::Details(note)
            | Self::Folder(note)
            | Self::Tags(note)
            | Self::Links(note)
            | Self::Conflict(note)
            | Self::History(note)
            | Self::Version(note, _) => Some(note),
            _ => None,
        }
    }
}

/// What a tap means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    /// To the fields of a note, if this person may write there.
    Write(Id),
    /// Ticks a box in the text, or clears it.
    Tick(Id, Tick),
    /// Into this folder, or out of every one.
    File(Id, Option<Id>),
    Tag(Id, Id, bool),
    /// What comes first in every list on this phone.
    Sort(Order),
    Archive(Id, bool),
    /// The folder, its revision as the person sees it, and where it goes.
    MoveFolder(Id, i64, Option<Id>),
    /// For the tag that someone names, `#rrggbb`.
    Color(String),
    /// Makes or changes what someone gave a name to.
    Make,
    /// The same, in place of what somebody else changed meanwhile.
    UseMine,
    /// Leaves it as somebody else changed it.
    UseTheirs,
    /// Someone is done with writing. Leaving the screen does the same.
    Done(Id),
    KeepMine(Id),
    /// Makes a new note of what someone wrote in this one.
    AsNew(Id),
    /// The title and the text.
    Copy(Id),
    /// Compares the version with the other one: the one before, or the note now.
    Turn(Id, i64),
    /// Searches older notes, or tries again.
    More,
    /// Asks for the history again.
    Again(Id),
    /// Opens this address in the browser.
    Browse(String),
    /// Someone was asked, and is sure.
    Sure(Sure),
}

pub(crate) fn action(account: u64, act: Act) -> Action {
    Action::Notes(account, act)
}

/// Everything that a screen needs to know of one account's notes.
struct Seen<'a> {
    account: &'a Account,
    desk: &'a Desk,
    book: &'a Notebook,
    now: Now,
}

/// A list on a screen of its own.
fn listed(title: impl Into<String>, status: Vec<String>, rows: Vec<Row>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status: (!status.is_empty()).then(|| status.join(" ")),
        busy: false,
        rows,
    }
}

fn many(count: usize) -> String {
    match count {
        1 => "1 note".into(),
        _ => format!("{count} notes"),
    }
}

/// `5 minutes ago`. Both times are the server's.
fn ago(at: i64, now: i64) -> String {
    let minutes = (now - at).max(0) / 60_000;
    let count = |count: i64, one: &str| {
        let more = if count == 1 { "" } else { "s" };
        format!("{count} {one}{more} ago")
    };
    match minutes {
        0 => "a moment ago".into(),
        1..60 => count(minutes, "minute"),
        60..1440 => count(minutes / 60, "hour"),
        _ => count(minutes / 1440, "day"),
    }
}

/// A folder's depth as a row shows it. Further in, only the names would get shorter.
fn depth(depth: usize) -> u8 {
    u8::try_from(depth.min(5)).unwrap_or(5)
}

impl Seen<'_> {
    fn act(&self, act: Act) -> Action {
        action(self.account.number, act)
    }

    fn open(&self, pane: Pane) -> Action {
        self.act(Act::Open(pane))
    }

    fn may(&self, doing: Doing) -> bool {
        self.book.may(doing, self.now).is_ok()
    }

    /// Why this person may not do it, once that is known.
    fn refusal(&self, doing: Doing) -> Option<String> {
        let why = self.book.may(doing, self.now).err();
        why.filter(|why| why != words::UNKNOWN)
    }

    fn called(&self, person: &Id) -> &str {
        self.account.lists.called(person)
    }

    /// How old what is shown is. Nothing while it is current.
    fn age(&self) -> Option<String> {
        match self.book.age() {
            Age::Now | Age::Unknown => None,
            Age::Since(at) => Some(format!(
                "You’re offline. This is from {}.",
                ago(at, self.now.server)
            )),
        }
    }

    /// Instead of everything that nobody here may see, or that isn't here. It never says which.
    fn nothing(&self) -> View {
        let words = "This isn’t here, or you can’t open it any more.";
        listed("Notes", vec![words.into()], vec![])
    }

    /// Asks before this happens.
    fn ask(&self, sure: Sure) -> Action {
        let note = |id: &Id| {
            let page = self.book.page(id).map(|page| page.title());
            let summary = self.book.summary(id).map(|note| note.title.as_str());
            let title = page.or(summary).unwrap_or_default();
            words::named(title, "note")
        };
        let place = |which| words::place(self.book, &which);
        let (title, text, word) = match &sure {
            Sure::DeleteNote(id, _) => (
                format!("Delete “{}”?", note(id)),
                "Its history goes with it. It can’t be brought back. An archived note can.",
                "Delete",
            ),
            Sure::DeleteFolder(id, _) => (
                format!("Delete “{}”?", place(Which::Folder(id.clone()))),
                "The folder is empty.",
                "Delete",
            ),
            Sure::DeleteTag(id, _) => (
                format!("Delete “{}”?", place(Which::Tag(id.clone()))),
                "Every note loses this tag. The notes stay.",
                "Delete",
            ),
            Sure::Discard(..) => (
                "Discard what you wrote?".into(),
                "Nothing brings it back.",
                "Discard",
            ),
            Sure::TakeTheirs(..) => (
                "Take their version?".into(),
                "What you wrote here since the last save is lost.",
                "Take theirs",
            ),
            Sure::KeepThis(..) => (
                "Keep what is written here now?".into(),
                "The text that you wrote before is lost.",
                "Keep this one",
            ),
            Sure::TakeEarlier(..) => (
                "Take the earlier text?".into(),
                "What is written here now is lost.",
                "Take the earlier one",
            ),
            Sure::Restore(..) => (
                "Bring this version back?".into(),
                "The note gets this title and text again. What it has now stays in the history.",
                "Bring it back",
            ),
        };
        let ask = asking::Ask {
            title,
            text: text.into(),
            word: word.into(),
            is_danger: !matches!(sure, Sure::Restore(..)),
            then: self.act(Act::Sure(sure)),
        };
        Action::Ask(self.account.number, Box::new(ask))
    }

    /// One screen of notes.
    fn view(&self, list: List<'_>, pane: &Pane) -> View {
        match pane {
            Pane::Home => self.home(list),
            Pane::List(which) => self.list(list, which),
            Pane::Menu(which) => self.menu(list, which),
            Pane::Into(folder) => self.targets(list, folder),
            Pane::Search => self.search(list),
            Pane::Note(note) => self.reading(list, note),
            Pane::Preview(note) => self.preview(list, note),
            Pane::Details(note) => self.details(list, note),
            Pane::Folder(note) => self.folders(list, note),
            Pane::Tags(note) => self.tags(list, note),
            Pane::Links(note) => self.links(list, note),
            Pane::Conflict(note) => self.conflict(list, note),
            Pane::History(note) => self.history(list, note),
            Pane::Version(note, number) => self.version(list, note, *number),
            Pane::Write(note) => self.write_view(note),
            Pane::Name(name) => self.name_view(list, name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_said_in_words() {
        let minute = 60_000;
        for (passed, words) in [
            (-5, "a moment ago"),
            (minute, "1 minute ago"),
            (59 * minute, "59 minutes ago"),
            (60 * minute, "1 hour ago"),
            (49 * 60 * minute, "2 days ago"),
        ] {
            assert_eq!(ago(1_000, 1_000 + passed), words);
        }
    }
}
