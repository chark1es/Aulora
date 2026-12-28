//! Words that nobody has saved yet, for a part of the app that has them in no draft of its own.
//! They are sealed in the store of their account, so that they are there again after the phone
//! has ended the app.

use aulora_account::{Account, Now};
use aulora_storage::Store;

use crate::{Errand, stores::Work};

/// How long after a change it is written down. Nobody waits for it.
const SOON: u64 = 400;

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
    Rested,
}

impl Job {
    pub(crate) fn run(self, store: &mut Store) -> Option<Back> {
        let Self { stream, slot, todo } = self;
        let what = match todo {
            Todo::Open => What::Opened(store.draft(&stream, slot).unwrap_or_default().text),
            Todo::Keep(text) => {
                let draft = store.draft(&stream, slot).ok()?;
                // Only this thread writes there, so nobody was faster. If the disk is full, the
                // words last until the app ends.
                let _ = store.save_draft(&stream, slot, draft.revision, &text);
                return None;
            }
            Todo::Rest => What::Rested,
        };
        Some(Back { slot, what })
    }
}

/// What the store has of one part, for one account.
pub(crate) struct Keeper {
    account: u64,
    stream: String,
    slot: &'static str,
    kept: String,
    /// The store has said what was there. Before that nothing may replace it.
    is_open: bool,
    at: Option<u64>,
    is_resting: bool,
}

impl Keeper {
    pub fn new(account: &Account, slot: &'static str) -> Self {
        Self {
            account: account.number,
            stream: format!("user:{}", account.kept.user),
            slot,
            kept: String::new(),
            is_open: false,
            at: None,
            is_resting: false,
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
        kept.clone_into(&mut self.kept);
        self.is_open = true;
    }

    pub fn rested(&mut self) {
        self.is_resting = false;
    }

    pub fn is_resting(&self) -> bool {
        self.is_resting
    }

    pub fn wake(&self) -> Option<u64> {
        self.at
    }

    pub fn is_due(&self, now: Now) -> bool {
        self.at.is_some_and(|at| at <= now.ticks)
    }

    /// These are the words now.
    pub fn remember(&mut self, words: &str, now: Now) {
        if words == self.kept {
            self.at = None;
        } else {
            self.at.get_or_insert(now.ticks + SOON);
        }
    }

    /// Writes them down, if the store doesn't have them yet.
    pub fn write_down(&mut self, words: String) -> Option<Errand> {
        self.at = None;
        if !self.is_open || words == self.kept {
            return None;
        }
        self.kept.clone_from(&words);
        Some(self.job(Todo::Keep(words)))
    }

    /// The system is about to stop the app.
    pub fn rest(&mut self, words: String) -> Vec<Errand> {
        let Some(errand) = self.write_down(words) else {
            return vec![];
        };
        self.is_resting = true;
        vec![errand, self.job(Todo::Rest)]
    }
}
