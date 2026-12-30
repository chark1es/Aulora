//! Everyone who is signed in on this device: their connections, their stores and
//! their sign-ins. Phones and the desktop share it. See the README.
//!
//! [`Accounts`] decides. It is told what happened and answers with what to do about it, so
//! it has no thread, clock, network or file, and all of it runs in host tests. [`net`]
//! carries out requests and live connections, and [`thread`] runs them for an app. [`Desk`]
//! does everything else that an app on a computer needs, except for drawing.

mod account;
mod client;
mod counts;
#[cfg(feature = "device")]
mod desk;
mod enter;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
#[cfg(feature = "device")]
mod hands;
#[cfg(feature = "device")]
mod left;
mod lists;
#[cfg(feature = "device")]
pub mod net;
#[cfg(feature = "device")]
mod notes;
mod once;
#[cfg(feature = "device")]
mod progress;
mod refusal;
#[cfg(feature = "device")]
pub mod shelf;
#[cfg(feature = "device")]
pub mod thread;
#[cfg(feature = "device")]
mod vault;

use std::{collections::BTreeMap, fmt, ops::Range};

use aulora_api::{Failure, Id, Query, Server, SessionOver, identity::Removed};
use aulora_api_client::{
    Gate, News, Origin, Reply, Secret,
    sign_in::{Method, PendingVisit, Request, Ticket},
};
use serde::{Deserialize, Serialize};

pub use self::{
    account::{Account, Kept, Lapsed, Status},
    client::Accounts,
    enter::{Act, Enter, Problem, explain},
    lists::{Entry, Group, GroupKind, Lists, Need, Remembered, Standing},
    once::{Once, is_unclear},
    refusal::Refusal,
};
#[cfg(feature = "device")]
pub use self::{
    desk::{Desk, Happened, Setup, Step, Trouble, now},
    left::{Here, Left},
    notes::Notes,
};

/// One request, to a path on a server that is named apart from it.
#[derive(Clone, Debug)]
pub struct Ask {
    pub method: Method,
    pub path: String,
    /// JSON. It can hold a password.
    pub body: Option<Secret>,
}

impl From<Request> for Ask {
    fn from(request: Request) -> Self {
        Self {
            method: request.method,
            path: request.path.to_owned(),
            body: request.body,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Timer {
    /// An account's connection.
    Live(u64),
    /// Questions that an account asks again.
    Again(u64),
    /// An account's counts of unread messages.
    Counts(u64),
    /// The next try to delete the sign-in of somebody who has left.
    Leave,
}

/// A part of a file. It says only how long it is when it is printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

/// What to do, in order.
#[derive(Debug)]
pub enum Do {
    /// Read what [`Do::Keep`] wrote.
    Recall,
    /// Seal it and write it. The ticket comes back with [`Event::Saved`].
    Keep {
        ticket: u64,
        saved: Saved,
        /// Sessions that this device has just left. If the app ends before that is written, they
        /// may not come back: see [`Left::note`].
        gone: Vec<Id>,
    },
    /// See which version a server runs.
    Check {
        ticket: u64,
        origin: Origin,
    },
    Send {
        ticket: u64,
        origin: Origin,
        token: Option<Secret>,
        ask: Ask,
    },
    /// `PUT` these bytes, such as a part of an upload. [`Event::Replied`] says what came of it.
    Put {
        ticket: u64,
        origin: Origin,
        token: Secret,
        path: String,
        bytes: Bytes,
    },
    /// Get the bytes at an address that needs no token, or this part of them.
    Fetch {
        ticket: u64,
        origin: Origin,
        path: String,
        range: Option<Range<u64>>,
    },
    /// Open the live connection.
    Open {
        socket: u64,
        origin: Origin,
        token: Secret,
    },
    Frame {
        socket: u64,
        text: String,
    },
    /// Says nothing more about it.
    Close {
        socket: u64,
    },
    /// Replaces an earlier one for the same timer.
    Wake {
        timer: Timer,
        after: u64,
    },
    /// Open a page in the system browser.
    Browse(String),
}

/// Why the saved sign-ins can't be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unopened {
    /// Not now. Another try may work.
    Busy,
    /// Never again, such as after the system's secure storage was reset.
    Lost,
}

/// What this device still has of a sign-in after somebody has left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Departed {
    /// Nothing. Also if nobody has left.
    Gone,
    /// It couldn't be deleted. The next start knows that, tries again and signs nobody in with it.
    Noted,
    /// The same, and nobody could write that down either. The next start could sign them in again.
    Unsure,
}

/// What happened.
pub enum Event {
    Recalled(Result<Saved, Unopened>),
    Saved {
        ticket: u64,
        /// False if the sign-ins of those who are here last only until the app ends.
        kept: bool,
        /// What is still there of those who have left with this.
        gone: Departed,
    },
    Checked {
        ticket: u64,
        gate: Gate,
        refused: Option<Refusal>,
    },
    Replied {
        ticket: u64,
        /// Nothing if nobody answered.
        reply: Option<Reply>,
        refused: Option<Refusal>,
    },
    /// What came of [`Do::Fetch`]. Nothing if nobody answered, or with something else.
    Fetched {
        ticket: u64,
        status: u16,
        bytes: Option<Bytes>,
    },
    Received {
        socket: u64,
        frame: Server,
    },
    /// The socket ended, or never opened.
    Closed {
        socket: u64,
        refused: Option<Refusal>,
    },
    /// The server doesn't take the token.
    Unauthorized {
        socket: u64,
        /// Why, if the answer said it.
        reason: Option<SessionOver>,
    },
    Woke(Timer),
}

/// Everything that outlives the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub accounts: Vec<Kept>,
    /// The browser is in front, and the system may end the app meanwhile.
    pub visit: Option<PendingVisit>,
}

/// What a request was for.
#[derive(Debug)]
pub(crate) enum Asked {
    Check,
    /// The same for a server where this account is signed in.
    Version(u64),
    /// Each attempt counts its tickets from the start, and the next can be at another
    /// server.
    SignIn {
        attempt: u64,
        ticket: Ticket,
        origin: Origin,
    },
    Need(u64, Need),
    Sessions(u64),
    /// Whether the account is still there, after a deletion that nobody knows about.
    StillThere(u64),
    /// Whether an account that has no session any more is gone for good.
    StillOver(u64),
    SignOut,
    /// The mark of an account that is being deleted, or that it is gone again. The sign-in
    /// itself was saved or not before, so nobody needs to hear of it.
    Mark,
    /// The session that a newer sign-in to the same account replaced.
    Nothing,
    /// The page to open once the visit is saved.
    Browse(String),
    /// The app asked it for an account.
    App(u64),
    /// The same for the bytes of a file.
    Bytes(u64),
}

/// Numbers for requests and sockets. None is used twice.
#[derive(Default)]
pub(crate) struct Tickets {
    last: u64,
    waiting: BTreeMap<u64, Asked>,
}

impl Tickets {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn ask(&mut self, asked: Asked) -> u64 {
        let ticket = self.next();
        self.waiting.insert(ticket, asked);
        ticket
    }
}

/// Where chance comes from. Tests use their own.
#[derive(Clone, Copy)]
pub struct Chance {
    /// 0 to 1, for pauses.
    pub unit: fn() -> f64,
    /// Fit for secrets. Nothing if the system has none to give.
    pub bytes: fn() -> Option<[u8; 64]>,
}

/// The two clocks. `ticks` goes on while the device sleeps, and nobody can set it.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub ticks: u64,
    /// Unix milliseconds.
    pub unix: i64,
}

/// Why an account is gone from this device. Everything that the device has kept of it has to go
/// too, each time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// Someone signed out here.
    SignedOut,
    /// Someone signed this device out from elsewhere, or the account is deleted or has no place
    /// in the workspace any more.
    ByServer,
    /// Someone deleted the account from here.
    Deleted,
    /// The session ended while the account was being deleted, so nobody will ever say how that
    /// went.
    PerhapsDeleted,
}

impl Gone {
    /// What to say after a deletion. `name` is the one from [`Told::Left`].
    pub fn farewell(self, name: &str) -> Option<String> {
        match self {
            Self::SignedOut | Self::ByServer => None,
            // Nothing about this device, since clearing it takes a moment and can fail.
            Self::Deleted => Some(format!("Your account in {name} is deleted.")),
            Self::PerhapsDeleted => Some(format!(
                "You were signed out of {name} while your account there was being deleted. If you \
                 can still sign in, it wasn’t deleted."
            )),
        }
    }
}

/// Why somebody has to sign in again. What this device has kept of the account stays for that,
/// since it must not cost anyone a draft. Until then nothing of it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lapse {
    PasswordChanged,
    RanOut,
    /// The server doesn't know, such as after a restore from a backup.
    #[serde(other)]
    Unknown,
}

impl Lapse {
    pub fn message(self) -> &'static str {
        match self {
            Self::PasswordChanged => {
                "The password of this account was changed or removed. Sign in again to go on."
            }
            Self::RanOut => "You weren’t here for a long time. Sign in again to go on.",
            Self::Unknown => "Your session is over. Sign in again to go on.",
        }
    }
}

/// What came of the last calls, beyond what to do. An app goes elsewhere because of it, or
/// says it once. See [`Accounts::told`].
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    /// The saved sign-ins are here, or were lost for good and there are none.
    Ready { lost: bool },
    /// Someone signed in, and nothing about this account is told before. If they already were, this account takes the place of the older
    /// one, which has another number and isn't in [`Told::Left`]. It can be one that had
    /// [lapsed](Told::Lapsed), and goes on with what was kept of that. `removed` are older ways
    /// into the account that the server took away. Show that once, such as with [`explain`].
    SignedIn {
        number: u64,
        removed: Option<Removed>,
    },
    /// This account is gone from this device, with everything that it showed and kept.
    Left {
        number: u64,
        name: String,
        why: Gone,
    },
    /// This account has no session any more. It stays in [`Accounts::all`] under its number, with
    /// what the device has kept, and has an [`Account::lapse`] until someone signs in again or
    /// removes it with [`Accounts::leave`]. Whatever was on its way for it has no answer. So
    /// stop its calls and players, and show nothing of it. The same account can lapse once more
    /// with a better reason, or leave after all.
    Lapsed {
        number: u64,
        name: String,
        why: Lapse,
    },
    /// What an account's connection said, in order. The lists have used it already. Only
    /// [`News::Closed`] means that access to a stream is gone.
    ///
    /// [`News::Closed`]: aulora_api_client::News::Closed
    News { number: u64, news: News },
    /// What came of [`Accounts::ask`]. [`read`] makes something of a good one.
    Answer {
        number: u64,
        ticket: u64,
        answer: Result<String, Failure>,
    },
    /// What came of [`Accounts::fetch`].
    Fetched {
        number: u64,
        ticket: u64,
        bytes: Result<Bytes, Failure>,
    },
    /// The system opened the app with this address, and it isn't the way back of someone who
    /// signs in. It can be the way back from connecting another service. Any program can open
    /// such an address, so compare it with the visit that waits, and ignore every other one.
    Returned { address: Secret },
    /// What came of [`Accounts::ask_version`].
    Version { number: u64, gate: Gate },
    /// A sign-in lasts only until the app ends, because it couldn't be saved.
    Unsaved,
    /// Someone signed out here, and the server couldn't be told. The session is still
    /// there.
    Untold,
    /// Somebody has signed out here, and their sign-in couldn't be deleted yet.
    Undeleted {
        /// The next start tries again, and signs nobody in with it. Otherwise it could: then
        /// [`Accounts::is_leaving`] until a later try has worked, and the app shouldn't end.
        noted: bool,
    },
}

/// A good answer to a question of the kind `Q`. Nothing if the server is so new that this
/// app can't read it.
pub fn read<Q: Query>(answer: &str) -> Option<Q::Output> {
    serde_json::from_str(answer).ok()
}
