//! The shared notes of a workspace, for every native app: the library, open notes, writing
//! while others write, the history and the search. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Notebook`] is told what happened, and
//! answers with [`Out`]: what to do about it, and what looks different now. The rules for a
//! single note are those of `aulora-client-notes`.

mod acts;
mod history;
mod keeper;
mod notebook;
mod page;
mod pages;
mod runner;
mod search;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod together;
pub mod words;

use aulora_api::{
    Command, Id, Query,
    notes::{
        ArchiveNote, CreateFolder, CreateNote, CreateTag, DeleteFolder, DeleteNote, DeleteTag,
        GetNote, GetRevision, ListNotes, MoveFolder, NoteHistory, RenameFolder, SearchNotes,
        UpdateNote, UpdateTag,
    },
};

pub use self::{
    acts::Doing,
    history::{Against, Compared, History, Row},
    keeper::{Back, Job, Keeper, OWN_SLOTS, has_unsaved},
    notebook::{Age, Notebook, Places, State},
    page::{Page, Saving},
    runner::{Runner, Step},
    search::Search,
};

/// The stream with the library. What the device keeps of notes is kept under the same name.
pub const STREAM: &str = "notes";

/// Two clocks. `ticks` is in milliseconds, from any start, and never goes back. `server` is
/// the server's time in Unix milliseconds, or this device's until that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub ticks: u64,
    pub server: i64,
}

/// What an app has to do, in order.
#[derive(Debug, PartialEq)]
pub enum Want {
    /// Follow [`STREAM`] from the event after this one, or from a snapshot, instead of
    /// before. Pass on everything that the connection says to [`Notebook::hear`].
    Follow(Option<i64>),
    Unfollow,
    /// Ask the server, and give the answer to [`Notebook::answered`].
    Ask {
        ask: u64,
        question: Question,
    },
    /// Change something, and tell [`Notebook::done`] what came of it.
    Change {
        act: u64,
        act_on: Box<Act>,
    },
    /// Do it with [`Keeper::run`], where the store is, and give what that returns to
    /// [`Notebook::back`]. One after the other.
    Keep(Job),
}

/// What the views have to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    /// Folders, tags, the list, what someone may do, or how old all of it is.
    Library,
    /// Something about this note, such as its text or whether it is saved.
    Note(Id),
    /// The search has other results, or knows more.
    Found,
    /// What came of [`Notebook::act`]. If it didn't work, this says why.
    Acted {
        act: u64,
        result: Result<(), String>,
    },
    /// A note that was made here is on the server. Open it.
    Created(Id),
    /// An earlier version is the note's text again.
    Restored(Id),
    /// Say beside this note why something didn't work.
    Tell { note: Id, why: String },
    /// Access has ended. Offer these words for copying, once.
    Rescue(Vec<Rescued>),
    /// After [`Notebook::pause`]: the device has everything that isn't saved, or can't keep it.
    Rested,
}

/// Something that a person wrote and that is nowhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rescued {
    pub note: Id,
    /// Only the lines that this person wrote: the rest isn't theirs to keep.
    pub text: String,
}

/// What came of a call. Do all of it before the next one.
#[derive(Debug, Default, PartialEq)]
pub struct Out {
    pub wants: Vec<Want>,
    /// For every view, in this order. The same can be there more than once.
    pub says: Vec<Say>,
    /// Call [`Notebook::tick`] after so many milliseconds. It takes the place of an earlier
    /// one, also if there is none now.
    pub wake: Option<u64>,
}

impl Out {
    /// Says it once, however often it is said.
    fn say(&mut self, say: Say) {
        if !self.says.contains(&say) {
            self.says.push(say);
        }
    }

    fn tell(&mut self, note: Id, why: &str) {
        let why = why.to_owned();
        self.say(Say::Tell { note, why });
    }

    fn keep(&mut self, work: keeper::Work) {
        self.wants.push(Want::Keep(Job(work)));
    }
}

/// Puts a question, whatever its kind is.
pub trait Asker {
    type Output;
    fn ask<Q: Query>(self, question: &Q) -> Self::Output;
}

/// Makes a change, whatever its kind is.
pub trait Changer {
    type Output;
    fn change<C: Command>(self, command: &C) -> Self::Output;
}

macro_rules! kinds {
    ($(#[$note:meta])* $name:ident, $through:ident, $call:ident: $($kind:ident),*) => {
        $(#[$note])*
        #[derive(Clone, Debug, PartialEq)]
        pub enum $name {
            $($kind($kind),)*
        }

        impl $name {
            pub fn give<T: $through>(&self, to: T) -> T::Output {
                match self {
                    $(Self::$kind(one) => to.$call(one),)*
                }
            }
        }

        $(impl From<$kind> for $name {
            fn from(one: $kind) -> Self {
                Self::$kind(one)
            }
        })*
    };
}

kinds! {
    Question, Asker, ask:
    GetNote, GetRevision, ListNotes, NoteHistory, SearchNotes
}

kinds! {
    /// A change that someone makes. [`Notebook::act`] takes all but [`UpdateNote`], for which
    /// there are functions that know what else happens to the note.
    Act, Changer, change:
    ArchiveNote, CreateFolder, CreateNote, CreateTag, DeleteFolder, DeleteNote, DeleteTag,
    MoveFolder, RenameFolder, UpdateNote, UpdateTag
}
