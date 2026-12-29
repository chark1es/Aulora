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
}

impl Job {
    pub(crate) fn read(slot: impl Into<String>) -> Self {
        Self {
            slot: slot.into(),
            text: None,
            gives_up: false,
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
        }
    }
}

/// What came of a [`Job`].
#[derive(Clone, Debug, PartialEq)]
pub struct Back {
    pub(crate) slot: String,
    pub(crate) came: Came,
    /// Of what is there now, for the outbox, which takes a draft with it.
    pub(crate) revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Came {
    Found(String),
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
        let Job {
            slot,
            text,
            gives_up,
        } = job;
        if gives_up {
            // If that doesn't work, reading it says so.
            let _ = store.give_up_draft(&self.stream, &slot);
        }
        let (came, revision) = match text {
            None => match store.draft(&self.stream, &slot) {
                Ok(found) => {
                    self.revisions.insert(slot.clone(), found.revision);
                    (Came::Found(found.text), found.revision)
                }
                Err(error) => {
                    let damaged = matches!(error, Error::Damaged(_));
                    (Came::Unread { damaged }, 0)
                }
            },
            Some(text) => self.write(store, &slot, &text),
        };
        Back {
            slot,
            came,
            revision,
        }
    }

    fn write(&mut self, store: &mut Store, slot: &str, text: &str) -> (Came, u64) {
        let known = self.revisions.get(slot).copied();
        let mut base = known.unwrap_or_default();
        // Nobody else writes here, so another revision is only one that nobody read yet, or
        // the outbox that took a draft with it.
        for _ in 0..2 {
            match store.save_draft(&self.stream, slot, base, text) {
                Ok(DraftSave::Saved(revision)) => {
                    self.revisions.insert(slot.to_owned(), revision);
                    return (Came::Kept, revision);
                }
                Ok(DraftSave::Conflict(there)) => {
                    let is_unseen = known.is_none() && !there.text.is_empty();
                    if is_unseen && !text.is_empty() && Drafts::is_words(slot) {
                        self.revisions.insert(slot.to_owned(), there.revision);
                        return (Came::Other(there.text), there.revision);
                    }
                    base = there.revision;
                }
                Err(_) => return (Came::Lost, 0),
            }
        }
        (Came::Lost, 0)
    }
}
