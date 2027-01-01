//! One open conversation, for every client: its messages, its threads, what was read, who
//! is typing, and what someone is writing. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Conversation`] is told what happened,
//! and answers with [`Out`]: what to do about it, and which rows look different now. The
//! rules for messages are those of `aulora-client-chat`.

pub mod codes;
mod conversation;
mod drawer;
mod files;
mod line;
mod naming;
pub mod offering;
mod post;
mod search;
mod shelf;
#[cfg(test)]
mod stored;
mod talks;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod together;

use aulora_api::{
    Command, Id, Query,
    access::Readers,
    chat::{
        Correct, Delete, FollowThread, GetThread, History, Locate, MarkRead, Message, MessagesById,
        Pin, Pins, React, SeeThread, SendMessage, Typing, UnreadCounts,
    },
};

pub use aulora_client_chat::Pinned;

pub use self::{
    conversation::{Conversation, Thread},
    drawer::{Back, Drawer, Job},
    files::{About, Added, Going, Part, Picked, Read, too_large},
    line::{Change, Key, Line, Row},
    naming::{nameable, named},
    post::{Leave, Post},
    search::{Archives, Fill, Find, Found, Index, Next, Search},
    shelf::{Edge, Keep, Kept, Shelf, Unfinished, has_unsent_words, is_written},
    talks::{Pressed, Say, Step, Talks},
};

/// Two clocks. `ticks` is in milliseconds, from any start, and never goes back. `server` is
/// the server's time in Unix milliseconds, or this device's until that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub ticks: u64,
    pub server: i64,
}

/// A list of messages.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Channel,
    /// The replies to this message.
    Thread(Id),
}

impl Place {
    /// Where this message stands.
    pub fn of(message: &Message) -> Self {
        let root = message.thread.clone();
        root.map_or(Self::Channel, Self::Thread)
    }
}

/// Somewhere to write.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Channel,
    /// A reply in the thread of this message.
    Thread(Id),
    /// Another text for this message.
    Edit(Id),
}

/// What an app has to do, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    /// Read what this device keeps with [`Shelf::open`], for [`Conversation::opened`].
    Open,
    /// The same with [`Shelf::draft`], for [`Conversation::found_draft`].
    Draft(Slot),
    /// The same with [`Shelf::unfinished`], for [`Conversation::found_unfinished`].
    Unfinished,
    /// The same with [`Shelf::older`], for [`Conversation::found_older`].
    Older { ask: u64, before: Edge },
    /// Write it down with [`Shelf::keep`].
    Keep(Keep),
    /// Follow [`Conversation::stream`] from the event after this one, or from a snapshot.
    /// Pass on everything that the connection says about it to [`Conversation::hear`].
    Follow(Option<i64>),
    /// Ask the server, and give the answer to [`Conversation::answered`].
    Ask { ask: u64, question: Question },
    /// Change something, and tell [`Conversation::done`] what came of it.
    Change { act: u64, act_on: Act },
    /// Send the signal `typing` on the stream.
    Signal(Typing),
    /// Save the message with [`Post::send`], together with the draft of this slot.
    Send {
        id: Id,
        message: Box<SendMessage>,
        /// The ID that a reply gets in the channel, if it goes there too.
        copy: Option<Id>,
        slot: Option<Slot>,
    },
    /// Bring this message into view, and give it the focus.
    Show { place: Place, message: Id },
    /// Go to the end of the list.
    End(Place),
    /// Someone who is looking at the channel, or at the thread that this is in, has a new
    /// message. Read it out.
    Speak(Box<Message>),
    /// Say that something didn't work, and why.
    Tell(String),
    /// These words can't be sent any more. Offer them for copying, once.
    Rescue(Vec<Rescued>),
}

/// Something that a person wrote and nobody received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rescued {
    /// Where it was written. A reply that was only in the store counts as the channel's.
    pub slot: Slot,
    pub text: String,
}

impl From<&SendMessage> for Rescued {
    fn from(message: &SendMessage) -> Self {
        let thread = message.thread.clone();
        Self {
            slot: thread.map_or(Slot::Channel, Slot::Thread),
            text: message.body.clone(),
        }
    }
}

/// What came of a call. Do all of it before the next one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out {
    pub wants: Vec<Want>,
    /// For every view of these places.
    pub rows: Vec<(Place, Change)>,
    /// Call [`Conversation::tick`] after so many milliseconds. It takes the place of an
    /// earlier one, also if there is none now.
    pub wake: Option<u64>,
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
    };
}

kinds! {
    Question, Asker, ask:
    GetThread, History, Locate, MessagesById, Pins, Readers, UnreadCounts
}

kinds! {
    Act, Changer, change:
    Correct, Delete, FollowThread, MarkRead, Pin, React, SeeThread
}
