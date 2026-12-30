//! The boards of one account, for every native client: the list, open boards, open cards,
//! searches, and whatever someone changes there. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Boards`] is told what happened, and
//! answers with [`Out`]: what to do about it, and what looks different now. The rules for
//! cards and columns are those of `aulora-client-board`.

mod boards;
mod cabinet;
mod card;
mod carrier;
mod edits;
mod forms;
mod mail;
mod open;
mod search;
mod settings;
mod strays;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod together;
mod unsaved;
mod uploads;
mod words;

use aulora_account::Bytes;
use aulora_api::{
    Command, Id, Query,
    attachments::{Discard, Finish, Get, GetProgress, Start},
    board::{
        ArchiveBoard, ArchiveCard, AttachFile, Comments, CreateBoard, DeleteBoard, DeleteCard,
        DeleteComment, DetachFile, EditComment, GetCard, MoveCard, SearchCards, ShareBoard,
        StartTimer, StopTimer, UpdateBoard, UpdateCard,
    },
};

pub use aulora_conversation::{Added, Asker, Changer, Going, Now, Picked};

pub use self::{
    boards::Boards,
    cabinet::{Back, Cabinet, Job, OWN_SLOTS, has_unsaved},
    card::{FileInfo, NewComment, Sheet},
    carrier::{Carrier, Step},
    forms::{Form, FormState},
    mail::Post,
    open::{Key, NewCard, Open, Row},
    search::Search,
    settings::{COLORS, Setting},
    strays::{Stray, StrayKey},
    uploads::Read,
    words::{github_name, meanwhile, refusal, too_many_files},
};

/// How much of what is shown is true now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fresh {
    /// Nothing is here yet.
    #[default]
    Loading,
    /// It was true at this time of the server. Say so. It is updated by itself once that is
    /// possible.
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

/// A text of a card that someone can write.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Spot {
    Title,
    Notes,
    /// A new comment.
    Comment,
    /// Another text for this comment.
    EditComment(Id),
    /// A line of the checklist.
    Item(String),
    NewItem,
}

/// A text of a board that someone can write.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum BoardSpot {
    /// The title of a new card in this column.
    NewCard(String),
    Name,
    Description,
    /// The name of this column.
    Column(String),
    NewColumn,
    /// The name of this label.
    Label(String),
    NewLabel,
}

/// What an app has to do, in order.
#[derive(Debug, PartialEq)]
pub enum Want {
    /// Let [`Cabinet::run`] do this in the store's thread, and give what comes back to
    /// [`Boards::back`]. Keep the order.
    Store(Job),
    /// Follow this stream from the event after this one, or from a snapshot. Pass on
    /// everything that the connection says about it to [`Boards::hear`].
    Follow { stream: String, from: Option<i64> },
    /// Stop following it.
    Leave(String),
    /// Ask the server, and give the answer to [`Boards::answered`].
    Ask { ask: u64, question: Question },
    /// Change something, and tell [`Boards::done`] what came of it.
    Change { act: u64, act_on: Box<Act> },
    /// Do this with the outbox of the account, the one that its messages use.
    Post(Post),
    /// Find out what these people are called, and draw their names again then.
    Names(Vec<Id>),
    /// Read a part of a file that someone added, away from the main thread, for
    /// [`Boards::read`].
    Read(Read),
    /// `PUT` these bytes to a path of the server, and tell [`Boards::arrived`].
    Put {
        put: u64,
        path: String,
        bytes: Bytes,
    },
    /// Nobody needs this file any more, by [`Picked::source`]. A copy can be deleted.
    Free(String),
}

/// What the views have to show, or to say.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// [`Boards::list`] or its state.
    List,
    /// Anything of this board.
    Board(Id),
    /// Anything of this open card, also what someone writes there.
    Card(Id),
    /// The search of this view.
    Search(u64),
    /// Say why something didn't work.
    Tell(String),
    /// Read this out to whoever can't see it.
    Speak(String),
    /// The board that someone just made. Open it where they made it.
    MadeBoard(Id),
    /// Access has ended, or it is deleted. Offer these words for copying, once.
    Rescue(Vec<Rescued>),
}

/// Something that a person wrote and that can't be saved any more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rescued {
    /// What it was going to be, such as `Comment on “Trail map”`.
    pub what: String,
    pub text: String,
}

/// What came of a call. Do all of it before the next one.
#[derive(Debug, Default, PartialEq)]
pub struct Out {
    pub wants: Vec<Want>,
    pub says: Vec<Say>,
    /// Call [`Boards::tick`] after so many milliseconds. It takes the place of an earlier
    /// one, also if there is none now.
    pub wake: Option<u64>,
}

impl Out {
    /// Views draw once, however often something changed in one call.
    pub(crate) fn say(&mut self, say: Say) {
        if !self.says.contains(&say) {
            self.says.push(say);
        }
    }

    pub(crate) fn tell(&mut self, why: impl Into<String>) {
        self.say(Say::Tell(why.into()));
    }
}

macro_rules! kinds {
    ($(#[$note:meta])* $name:ident, $through:ident, $call:ident: $($kind:ident),*) => {
        $(#[$note])*
        #[derive(Clone, Debug)]
        pub enum $name {
            $($kind($kind),)*
        }

        impl $name {
            pub fn give<T: $through>(&self, to: T) -> T::Output {
                match self {
                    $(Self::$kind(one) => to.$call(one),)*
                }
            }

            /// Its name on the server.
            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$kind(_) => $kind::NAME,)*
                }
            }
        }

        $(impl From<$kind> for $name {
            fn from(one: $kind) -> Self {
                Self::$kind(one)
            }
        })*

        /// The same request, whatever it was made for.
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                struct Text;
                impl Asker for Text {
                    type Output = Option<String>;
                    fn ask<Q: Query>(self, question: &Q) -> Self::Output {
                        serde_json::to_string(question).ok()
                    }
                }
                impl Changer for Text {
                    type Output = Option<String>;
                    fn change<C: Command>(self, command: &C) -> Self::Output {
                        serde_json::to_string(command).ok()
                    }
                }
                self.name() == other.name() && self.give(Text) == other.give(Text)
            }
        }
    };
}

kinds! {
    /// Give it to [`Accounts::ask`](aulora_account::Accounts::ask) with [`Question::give`].
    Question, Asker, ask:
    Comments, Get, GetCard, GetProgress, SearchCards
}

kinds! {
    /// Give it to [`Accounts::change`](aulora_account::Accounts::change) with [`Act::give`].
    Act, Changer, change:
    ArchiveBoard, ArchiveCard, AttachFile, CreateBoard, DeleteBoard,
    DeleteCard, DeleteComment, DetachFile, Discard, EditComment, Finish, MoveCard, ShareBoard,
    Start, StartTimer, StopTimer, UpdateBoard, UpdateCard
}

/// The name of a board's stream. The store uses the same.
pub(crate) fn board_stream(board: &Id) -> String {
    format!("board:{board}")
}

pub(crate) fn card_stream(card: &Id) -> String {
    format!("card:{card}")
}

/// The stream with the list.
pub(crate) const LIST: &str = "boards";
