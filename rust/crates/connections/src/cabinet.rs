//! What a device keeps: everything that was read last, what someone is writing, and a visit
//! to the browser. All of it is in the person's own stream of the sealed store, so it goes
//! with the account.

use std::collections::BTreeMap;

use aulora_api::Id;
use aulora_storage::{DraftSave, Store};

/// Work for [`Cabinet::run`], in the order in which it was handed out.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    slot: String,
    /// What to write, or nothing to read.
    text: Option<String>,
}

impl Job {
    pub(crate) fn read(slot: impl Into<String>) -> Self {
        Self {
            slot: slot.into(),
            text: None,
        }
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
        }
    }
}

/// What came of a [`Job`].
#[derive(Clone, Debug, PartialEq)]
pub struct Back {
    pub(crate) slot: String,
    pub(crate) came: Came,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Came {
    Found(String),
    Kept,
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
        let Job { slot, text } = job;
        let came = match text {
            None => {
                let found = store.draft(&self.stream, &slot).unwrap_or_default();
                self.revisions.insert(slot.clone(), found.revision);
                Came::Found(found.text)
            }
            Some(text) => self.write(store, &slot, &text),
        };
        Back { slot, came }
    }

    fn write(&mut self, store: &mut Store, slot: &str, text: &str) -> Came {
        let mut base = self.revisions.get(slot).copied().unwrap_or_default();
        // Nobody else writes here, so another revision is only one that nobody read yet, or
        // the outbox that took a draft with it.
        for _ in 0..2 {
            match store.save_draft(&self.stream, slot, base, text) {
                Ok(DraftSave::Saved(revision)) => {
                    self.revisions.insert(slot.to_owned(), revision);
                    return Came::Kept;
                }
                Ok(DraftSave::Conflict(there)) => base = there.revision,
                Err(_) => return Came::Lost,
            }
        }
        Came::Lost
    }
}
