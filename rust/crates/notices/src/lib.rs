//! What waits for someone, and what this device tells them about it. The desktop and the
//! phones share it. See the README.
//!
//! [`Notices`] decides. It is told what happened and answers with a [`Step`]. Like
//! `aulora-account` it has no thread, clock, network, file or view.

mod account;
mod book;
mod choices;
mod host;
mod list;
mod notices;
mod settings;
mod short;
mod table;
#[cfg(test)]
mod tests;
mod waits;
mod words;

use aulora_account::Do;
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use self::{
    book::{Apart, Back, Job, SLOTS},
    choices::{Choices, Chosen, Edit, Joins, Same, Scope},
    host::{Host, Known, Roster},
    list::{Entry, Inbox},
    notices::{Badge, Notices},
    settings::{Content, Cue, Hours, Settings, Sounds},
};

use self::short::field;

/// Where something is: for a click on it, and for what a window shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Place {
    Channel {
        channel: Id,
        message: Option<Id>,
    },
    /// `thread` is its first message.
    Thread {
        channel: Id,
        thread: Id,
        message: Option<Id>,
    },
    Call {
        call: Id,
        channel: Option<Id>,
    },
    Meeting {
        meeting: Id,
    },
    Card {
        board: Option<Id>,
        card: Id,
    },
    /// A pull request or an issue on GitHub.
    Review {
        repository: String,
        number: u64,
    },
    /// The settings for connected services.
    Connections,
    File {
        file: Id,
    },
    /// Everything that waits.
    ForYou,
    /// Whatever the app itself told of, see [`Notices::tell`]. The app knows what this names. It
    /// has IDs and never content.
    Own {
        route: String,
    },
}

impl short::Read for Place {
    fn of(data: &Value) -> Option<Self> {
        let data = data.as_object()?;
        Some(match data.get("type")?.as_str()? {
            "channel" => Self::Channel {
                channel: field(data, "channel")?,
                message: field(data, "message")?,
            },
            "thread" => Self::Thread {
                channel: field(data, "channel")?,
                thread: field(data, "thread")?,
                message: field(data, "message")?,
            },
            "call" => Self::Call {
                call: field(data, "call")?,
                channel: field(data, "channel")?,
            },
            "meeting" => Self::Meeting {
                meeting: field(data, "meeting")?,
            },
            "card" => Self::Card {
                board: field(data, "board")?,
                card: field(data, "card")?,
            },
            "review" => Self::Review {
                repository: field(data, "repository")?,
                number: field(data, "number")?,
            },
            "connections" => Self::Connections,
            "file" => Self::File {
                file: field(data, "file")?,
            },
            "forYou" => Self::ForYou,
            "own" => Self::Own {
                route: field(data, "route")?,
            },
            _ => return None,
        })
    }
}

impl Place {
    /// The channel that someone has to be able to read for it.
    pub fn channel(&self) -> Option<&Id> {
        match self {
            Self::Channel { channel, .. } | Self::Thread { channel, .. } => Some(channel),
            Self::Call { channel, .. } => channel.as_ref(),
            _ => None,
        }
    }

    /// Whether whoever has this in front of them sees the other one too.
    pub(crate) fn shows(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Channel { channel: here, .. }, Self::Channel { channel, .. }) => here == channel,
            (Self::Thread { thread: here, .. }, Self::Thread { thread, .. }) => here == thread,
            (Self::Call { call: here, .. }, Self::Call { call, .. }) => here == call,
            (Self::Card { card: here, .. }, Self::Card { card, .. }) => here == card,
            _ => self == other,
        }
    }
}

/// Something that is in front of someone now: visible, in a window that has the focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub account: u64,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// In a channel or a conversation.
    Message,
    /// It names this person, or everyone.
    Mention,
    Thread,
    Ring,
    MissedCall,
    Meeting,
    /// Someone waits to be let into a meeting.
    Knock,
    Card,
    Review,
    Connection,
    File,
    /// From the app itself.
    Own,
}
short::words!(Kind);

/// What the system shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// Names it for good, on this device and for this account, also after a restart. One
    /// with the same ID replaces it. It holds no content. Some systems take only 64 bytes,
    /// so shorten it with a hash there.
    pub id: String,
    pub account: u64,
    pub kind: Kind,
    /// Where a click goes.
    pub place: Place,
    pub title: String,
    pub body: String,
    /// The time that it speaks of, such as when a meeting starts. Write it after the body,
    /// in the way of the person's system.
    pub when: Option<i64>,
    /// Notices with the same one belong together.
    pub group: String,
    pub cue: Option<Cue>,
    /// It is over then, in Unix milliseconds of this device. [`Step::hides`] says so too.
    pub until: Option<i64>,
}

/// What came of a wake on a phone. See [`Notices::woken`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It is in [`Step::shows`].
    Shown(Box<Notice>),
    /// There is nothing to show: it was read, or shown already, or nobody may see it any more.
    Nothing,
    /// Nobody answered. If the system insists on a text, say only that there is something.
    Unreachable,
}

/// What an app has to do after a call, all of it before the next one. Afterwards pass on
/// [`Accounts::told`](aulora_account::Accounts::told), as after every use of the accounts.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the store of each one's account, in this order, with [`Job::run`].
    pub jobs: Vec<Job>,
    /// Take these away first, by [`Notice::id`].
    pub hides: Vec<String>,
    /// These accounts are gone from this device: how the ID of each of their notices begins. The
    /// system may still show some that nobody here knows of, such as from an earlier run.
    pub leaves: Vec<String>,
    /// What [`Notices::reopened`] took over for these accounts is in their stores now.
    pub taken: Vec<u64>,
    pub shows: Vec<Notice>,
    /// Which wakes are done, with the ID that the app gave.
    pub woken: Vec<(Option<Id>, Outcome)>,
    /// A choice wasn't taken. Say why, once.
    pub says: Vec<String>,
    /// Lists, badges or choices may be others. Draw them again.
    pub changed: bool,
    /// Call [`Notices::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
}
