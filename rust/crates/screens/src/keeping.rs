//! Words that nobody has saved yet, for a part of the app that has them in no draft of its own.
//! They are sealed in the store of their account, so that they are there again after the phone
//! has ended the app.

use aulora_account::{Account, Now};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use aulora_storage::Store;

use crate::{Errand, stores::Work};

/// How long after a change it is written down. Nobody waits for it.
const SOON: u64 = 400;
/// How long after a try that failed there is another one.
const AGAIN: u64 = 5_000;
const UNKEPT: &str = "This phone can’t save anything right now. Make some room on it, or what you \
    have just changed is lost once Aulora closes.";

/// Stands for a text that the store has or was given. The text itself can be long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark(usize, u64);

impl Mark {
    fn of(words: &str) -> Self {
        let mut mark = DefaultHasher::new();
        words.hash(&mut mark);
        Self(words.len(), mark.finish())
    }
}

#[derive(Debug, PartialEq)]
enum Todo {
    Open,
    Keep(String),
    /// Comes back after everything that was given before it.
    Rest,
}

/// Work for an account's store, in its thread.
#[derive(Debug, PartialEq)]
pub struct Job {
    stream: String,
    slot: &'static str,
    todo: Todo,
}

/// What came of it, for the part with this slot.
#[derive(Debug, PartialEq)]
pub struct Back {
    pub slot: &'static str,
    pub what: What,
}

#[derive(Debug, PartialEq)]
pub enum What {
    /// Empty if nothing was kept.
    Opened(String),
    /// The store can't say now what it has.
    Unopened,
    /// The store has these words now.
    Kept(Mark),
    /// It couldn't take them, such as because the disk is full.
    Unkept(Mark),
    Rested,
}

impl Job {
    pub(crate) fn run(self, store: &mut Store) -> Back {
        let Self { stream, slot, todo } = self;
        let what = match todo {
            Todo::Open => match store.long_draft(&stream, slot) {
                Ok(text) => What::Opened(text),
                Err(_) => What::Unopened,
            },
            // Only this thread writes there.
            Todo::Keep(text) => match store.save_long_draft(&stream, slot, &text) {
                Ok(()) => What::Kept(Mark::of(&text)),
                Err(_) => What::Unkept(Mark::of(&text)),
            },
            Todo::Rest => What::Rested,
        };
        Back { slot, what }
    }

    /// The answer if there is no store that could do it.
    pub(crate) fn lost(&self) -> Back {
        let what = match &self.todo {
            Todo::Open => What::Unopened,
            Todo::Keep(text) => What::Unkept(Mark::of(text)),
            Todo::Rest => What::Rested,
        };
        Back {
            slot: self.slot,
            what,
        }
    }
}

/// What the store has of one part, for one account.
pub(crate) struct Keeper {
    account: u64,
    stream: String,
    slot: &'static str,
    /// The store has said that it has this.
    kept: Mark,
    /// What it was given last, until it says how that went.
    sent: Option<Mark>,
    /// The store has said what was there. Before that nothing may replace it.
    is_open: bool,
    /// It was asked for that, and hasn't answered.
    asks: bool,
    /// There are words that the store wasn't given.
    is_new: bool,
    at: Option<u64>,
    is_resting: bool,
    /// Somebody has left the app before the store had said what was there. Once it does, both are
    /// written down without a pause.
    hurries: bool,
    /// The person knows that it doesn't work now.
    is_told: bool,
}

impl Keeper {
    /// Give the store [`Keeper::open`] next.
    pub fn new(account: &Account, slot: &'static str) -> Self {
        Self {
            account: account.number,
            stream: format!("user:{}", account.kept.user),
            slot,
            kept: Mark::of(""),
            sent: None,
            is_open: false,
            asks: true,
            is_new: false,
            at: None,
            is_resting: false,
            hurries: false,
            is_told: false,
        }
    }

    fn job(&self, todo: Todo) -> Errand {
        let job = Job {
            stream: self.stream.clone(),
            slot: self.slot,
            todo,
        };
        Errand::Run {
            account: self.account,
            work: Work::Words(job),
        }
    }

    pub fn open(&self) -> Errand {
        self.job(Todo::Open)
    }

    pub fn opened(&mut self, kept: &str) {
        self.kept = Mark::of(kept);
        self.is_open = true;
        self.asks = false;
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Takes what the store says, and tells the person if it couldn't do it. Then the part is due
    /// again a little later. [`What::Opened`] is for the part itself, and for [`Keeper::opened`].
    pub fn hear(&mut self, what: What, now: Now) -> Option<String> {
        match what {
            What::Opened(_) => return None,
            What::Rested => {
                self.is_resting = false;
                return None;
            }
            What::Kept(words) => {
                if self.sent == Some(words) {
                    self.sent = None;
                }
                self.kept = words;
                self.is_told = false;
                return None;
            }
            What::Unkept(words) => {
                // Something newer is on its way.
                if self.sent.is_some_and(|sent| sent != words) {
                    return None;
                }
                self.sent = None;
            }
            What::Unopened => self.asks = false,
        }
        self.at = Some(now.ticks + AGAIN);
        // Nobody misses what an earlier run has left before they look for it.
        let is_missed = !self.is_open && !self.is_new;
        (!is_missed && !std::mem::replace(&mut self.is_told, true)).then(|| UNKEPT.to_owned())
    }

    pub fn is_resting(&self) -> bool {
        self.is_resting
    }

    /// The app goes on. Whoever was away can have missed what it said.
    pub fn go_on(&mut self) {
        self.is_resting = false;
        self.is_told = false;
    }

    pub fn wake(&self) -> Option<u64> {
        self.at
    }

    pub fn is_due(&self, now: Now) -> bool {
        self.at.is_some_and(|at| at <= now.ticks)
    }

    /// What the store has once it has done everything that it was given.
    fn latest(&self) -> Mark {
        self.sent.unwrap_or(self.kept)
    }

    /// The words that the store was given last and hasn't answered yet.
    pub fn given(&self) -> Option<Mark> {
        self.sent
    }

    /// These are the words now.
    pub fn remember(&mut self, words: &str, now: Now) {
        self.is_new = Mark::of(words) != self.latest();
        if self.is_open && std::mem::take(&mut self.hurries) {
            self.at = self.is_new.then_some(now.ticks);
        } else if self.is_new {
            self.at.get_or_insert(now.ticks + SOON);
        } else if self.is_open {
            self.at = None;
        }
    }

    /// Writes them down, if the store doesn't have them yet. Until it has said what is there, this
    /// only asks it again for that.
    pub fn write_down(&mut self, words: String) -> Option<Errand> {
        self.at = None;
        if !self.is_open {
            let asks = std::mem::replace(&mut self.asks, true);
            return (!asks).then(|| self.job(Todo::Open));
        }
        self.is_new = false;
        let mark = Mark::of(&words);
        if mark == self.latest() {
            return None;
        }
        self.sent = Some(mark);
        Some(self.job(Todo::Keep(words)))
    }

    /// The system is about to stop the app.
    pub fn rest(&mut self, words: String) -> Vec<Errand> {
        self.hurries = !self.is_open;
        let mut out: Vec<Errand> = self.write_down(words).into_iter().collect();
        // Also for what it was given before.
        if self.sent.is_some() {
            self.is_resting = true;
            out.push(self.job(Todo::Rest));
        }
        out
    }
}
