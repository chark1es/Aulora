//! The files of one account, for every native client: the lists, open files, the search, what
//! is on its way in either direction, Google Drive, and what the device keeps. See the README
//! for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Drive`] is told what happened, and
//! answers with [`Out`]: what to do about it, and what looks different now. The rules for a
//! single file are those of `aulora-client-files`.

mod asks;
mod back;
mod changes;
mod docs;
mod drive;
mod file;
mod google;
mod hub;
mod keeper;
mod keeps;
mod ledger;
mod lists;
mod loads;
mod passing;
mod refers;
mod runner;
mod saves;
mod search;
mod telling;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod together;
mod unsaved;
mod uploads;
mod words;

use std::ops::Range;

use aulora_account::Bytes;
use aulora_api::{
    Id,
    files::{Saved, Shelf},
};

pub use aulora_client_clean::Doing;
pub use aulora_conversation::{Asker, Changer, Now};

pub use self::{
    asks::{Act, Order, Question},
    changes::Change,
    docs::{Cells, Doc},
    drive::{Drive, MOST_DECIDED},
    file::{How, PutOver, Sheet, UNREADABLE},
    google::Google,
    keeper::{Back, Job, Keeper},
    lists::List,
    loads::{Going as Leaving, To},
    refers::Referred,
    runner::{Disk, Runner, Step},
    search::Search,
    telling::{Ask, Finding, Take, Telling, others_read},
    unsaved::{OWN_SLOTS, has_unsaved},
    uploads::{Batch, Goal, Going, Source, Stage},
    words::{refusal, typed},
};

/// How much of what is shown is true now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fresh {
    /// Nothing is here yet.
    #[default]
    Loading,
    /// It was true at this time of the server. Say so. It is brought up to date by itself once
    /// that is possible.
    Old(i64),
    Now,
    /// It is deleted, or not for this person any more, and nothing of it is left. This says
    /// so in plain words.
    Gone(String),
}

impl Fresh {
    pub fn is_gone(&self) -> bool {
        matches!(self, Self::Gone(_))
    }

    /// The connection doesn't keep it current any more.
    pub(crate) fn ages(&mut self, now: i64) {
        if *self == Self::Now {
            *self = Self::Old(now);
        }
    }
}

/// What an app has to do, in order.
#[derive(Debug)]
pub enum Want {
    /// Let [`Keeper::run`] do this in the store's thread, and give what comes back to
    /// [`Drive::back`]. Keep the order.
    Store(Job),
    /// Follow this stream from a snapshot. Pass on everything that the connection says about
    /// it to [`Drive::hear`].
    Follow(String),
    /// Stop following it.
    Leave(String),
    /// Ask the server, and give the answer to [`Drive::answered`].
    Ask { ask: u64, question: Question },
    /// The same with a request that isn't a question.
    Send { ask: u64, order: Box<Order> },
    /// Change something, and tell [`Drive::done`] what came of it.
    Change { act: u64, act_on: Act },
    /// `PUT` these bytes to a path of the server, and give the answer to [`Drive::answered`].
    Put {
        ask: u64,
        path: String,
        bytes: Bytes,
    },
    /// Get these bytes from an address of the server, for [`Drive::fetched`].
    Fetch {
        ask: u64,
        path: String,
        range: Range<u64>,
    },
    /// Read a part of a file that someone added, away from the main thread, for
    /// [`Drive::read`].
    Read(Read),
    /// Make an unfinished file for this download that no other one has, and tell
    /// [`Drive::reserved`] its place, in words that are still good after a restart.
    Reserve { load: u64, to: To, name: String },
    /// Write a part of a file, away from the main thread, and tell [`Drive::wrote`].
    Write(Part),
    /// After a restart: is that there? Tell [`Drive::there`].
    Look { load: u64, there: Unfinished },
    /// Nobody needs this file any more, by [`Source::source`]. A copy can be deleted.
    Free(String),
    /// A download was given up. What is there of it can be deleted, if it is surely this one's.
    Drop(Unfinished),
}

/// A download that isn't there as a whole. **Between two looks anything can happen at its place.** So
/// before the app writes there, or deletes it, it makes sure that it still is the same file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unfinished {
    /// What [`Want::Reserve`] came to.
    pub place: String,
    /// So much is written.
    pub got: u64,
    /// The sum of that, by [`Drive::wrote_part`].
    pub sum: String,
}

/// A part of a chosen file. If the file isn't the same as when it was chosen, say that there
/// is nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub upload: u64,
    pub source: String,
    pub index: u32,
    pub bytes: Range<u64>,
}

/// A part of a file that has arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub load: u64,
    pub to: To,
    /// What it is called, for a place that is a folder. It is one name and no path, and none
    /// is given twice for one folder.
    pub name: String,
    /// What [`Want::Reserve`] came to. Nothing for a view.
    pub place: Option<String>,
    pub from: u64,
    /// The sum of all before that, by [`Drive::wrote_part`].
    pub sum: String,
    pub bytes: Bytes,
    /// The file is whole now, and gets its name. Until then nobody should take it for one. It never
    /// says so after [`Drive::wrote_and_wants`].
    pub is_last: bool,
}

/// What the views have to show, or to say.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// [`Drive::list`] of this shelf.
    List(Shelf),
    /// Anything of this open file.
    File(Id),
    /// This open file reads differently now, so an editor has to begin with its content again.
    /// Nothing that was typed is lost.
    Reread(Id),
    /// The search of this view.
    Search(u64),
    /// [`Drive::uploads`] or [`Drive::loads`].
    Moving,
    /// [`Drive::google`].
    Google,
    /// Anything of this Google document.
    Doc(Id),
    /// [`Drive::referred`] of this file. It may have to be needed again.
    Referred(Id),
    /// What the device keeps for reading without a connection.
    Kept,
    /// What came of [`Drive::change`] and the like. If it didn't work, this says why.
    Acted {
        act: u64,
        result: Result<(), String>,
    },
    /// [`Drive::change`] with this number would show a picture to others that can say where it was
    /// taken. Nothing happens until somebody has answered [`Drive::asks`].
    Asks(u64),
    /// New content is on the server. `file` is the one that it is in.
    Saved { act: u64, file: Id, saved: Saved },
    /// Say why something didn't work.
    Tell(String),
    /// [`Drive::is_unkept`] is another now.
    Unkept,
    /// Read this out to whoever can't see it.
    Speak(String),
    /// Access has ended, or it is deleted. Offer these words for copying. They are in
    /// [`Drive::rescued`] until somebody has taken them.
    Rescue(Vec<Rescued>),
}

/// Something that a person wrote and that can't be saved any more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rescued {
    pub file: Id,
    /// The file's name, if it was known.
    pub name: Option<String>,
    pub text: String,
}

/// What came of a call. Do all of it before the next one.
#[derive(Debug, Default)]
pub struct Out {
    pub wants: Vec<Want>,
    pub says: Vec<Say>,
    /// Call [`Drive::tick`] after so many milliseconds. It takes the place of an earlier one,
    /// also if there is none now.
    pub wake: Option<u64>,
}
