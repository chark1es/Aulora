//! What a device keeps: everything that was read last, what someone is writing, and a visit
//! to the browser. All of it is in the person's own stream of the sealed store, so it goes
//! with the account.

use std::collections::BTreeMap;

use aulora_api::Id;
use aulora_storage::{DraftSave, Error, Store};

use crate::drafts::Drafts;

/// Work for [`Cabinet::run`], in the order in which it was handed out.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    slot: String,
    /// What to write, or nothing to read.
    text: Option<String>,
    /// Somebody goes on without what is there, although nobody can read it.
    gives_up: bool,
    pub(crate) place: Place,
}

/// Where a [`Job`] works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the person's own stream, where each slot has a name.
    #[default]
    Own,
    /// Among the letters. Each has the slot of its ID in the outbox, and reading gives all of them.
    Letters,
}

/// The stream of the letters. The outbox writes there too: see
/// [`Posting::keeps`](aulora_client_chat::outbox::Posting::keeps).
pub(crate) const LETTERS: &str = "connections:letters";

impl Job {
    pub(crate) fn read(slot: impl Into<String>) -> Self {
        Self {
            slot: slot.into(),
            text: None,
            gives_up: false,
            place: Place::Own,
        }
    }

    /// All letters.
    pub(crate) fn letters() -> Self {
        Self {
            place: Place::Letters,
            ..Self::read(LETTERS)
        }
    }

    /// One letter. Empty text forgets it for good.
    pub(crate) fn letter(op: &Id, text: String) -> Self {
        Self {
            place: Place::Letters,
            ..Self::write(op.as_str(), text)
        }
    }

    /// Empties it whatever is in it, and says then that there is nothing.
    pub(crate) fn give_up(slot: impl Into<String>) -> Self {
        Self {
            gives_up: true,
            ..Self::read(slot)
        }
    }

    #[cfg(test)]
    pub(crate) fn slot(&self) -> &str {
        &self.slot
    }

    #[cfg(test)]
    pub(crate) fn gives_up(&self) -> bool {
        self.gives_up
    }

    /// Whether [`Came::Found`] comes of it.
    pub(crate) fn is_read(&self) -> bool {
        self.text.is_none()
    }

    /// Empty text forgets it.
    pub(crate) fn write(slot: impl Into<String>, text: String) -> Self {
        Self {
            slot: slot.into(),
            text: Some(text),
            gives_up: false,
            place: Place::Own,
        }
    }
}

/// What came of a [`Job`].
#[derive(Clone, Debug, PartialEq)]
pub struct Back {
    pub(crate) slot: String,
    pub(crate) came: Came,
    pub(crate) place: Place,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Came {
    Found(String),
    /// Every letter, and whether there are some that nobody can read.
    All(Vec<String>, bool),
    /// Nobody can say what is there, such as because the server hasn't allowed it for too long. It
    /// isn't the same as nothing.
    Unread {
        /// Waiting doesn't help, as far as anybody can say.
        damaged: bool,
    },
    Kept,
    /// Nothing was written, because there are words that nobody has read yet.
    Other(String),
    /// Nothing was written, because the disk or its key can't be used.
    Lost,
}

/// Everything here is in the person's own stream.
pub(crate) fn stream(me: &Id) -> String {
    format!("user:{me}")
}

/// Lives beside the store of one account.
pub struct Cabinet {
    stream: String,
    revisions: BTreeMap<String, u64>,
}

impl Cabinet {
    pub fn new(me: &Id) -> Self {
        Self {
            stream: stream(me),
            revisions: BTreeMap::new(),
        }
    }

    /// Can wait for the disk, so never call it where something is drawn.
    pub fn run(&mut self, store: &mut Store, job: Job) -> Back {
        let place = job.place;
        let (slot, came) = match place {
            Place::Own => self.run_own(store, job),
            Place::Letters => {
                let came = match &job.text {
                    None => match store.drafts(LETTERS) {
                        Ok(found) => Came::All(found.texts, found.damaged),
                        Err(_) => Came::Unread { damaged: false },
                    },
                    Some(text) => file(store, &job.slot, text),
                };
                (job.slot, came)
            }
        };
        Back { slot, came, place }
    }

    fn run_own(&mut self, store: &mut Store, job: Job) -> (String, Came) {
        let Job {
            slot,
            text,
            gives_up,
            ..
        } = job;
        if gives_up {
            // If that doesn't work, reading it says so.
            let _ = store.give_up_draft(&self.stream, &slot);
        }
        let came = match text {
            None => match store.draft(&self.stream, &slot) {
                Ok(found) => {
                    self.revisions.insert(slot.clone(), found.revision);
                    Came::Found(found.text)
                }
                Err(error) => Came::Unread {
                    damaged: matches!(error, Error::Damaged(_)),
                },
            },
            Some(text) => self.write(store, &slot, &text),
        };
        (slot, came)
    }

    fn write(&mut self, store: &mut Store, slot: &str, text: &str) -> Came {
        let known = self.revisions.get(slot).copied();
        let mut base = known.unwrap_or_default();
        // Nobody else writes here, so another revision is only one that nobody read yet, or
        // the outbox that took a draft with it.
        for _ in 0..2 {
            match store.save_draft(&self.stream, slot, base, text) {
                Ok(DraftSave::Saved(revision)) => {
                    self.revisions.insert(slot.to_owned(), revision);
                    return Came::Kept;
                }
                Ok(DraftSave::Conflict(there)) => {
                    let is_unseen = known.is_none() && !there.text.is_empty();
                    if is_unseen && !text.is_empty() && Drafts::is_words(slot) {
                        self.revisions.insert(slot.to_owned(), there.revision);
                        return Came::Other(there.text);
                    }
                    base = there.revision;
                }
                Err(_) => return Came::Lost,
            }
        }
        Came::Lost
    }
}

/// Writes one letter in place of what the outbox or an earlier job has put there.
fn file(store: &mut Store, op: &str, text: &str) -> Came {
    if text.is_empty() {
        let done = store.forget_draft(LETTERS, op);
        return done.map_or(Came::Lost, |()| Came::Kept);
    }
    let mut base = 0;
    for _ in 0..2 {
        match store.save_draft(LETTERS, op, base, text) {
            Ok(DraftSave::Saved(_)) => return Came::Kept,
            Ok(DraftSave::Conflict(there)) => base = there.revision,
            Err(_) => return Came::Lost,
        }
    }
    Came::Lost
}
