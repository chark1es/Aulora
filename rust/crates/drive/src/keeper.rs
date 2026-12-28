//! What a device keeps of files, and everything that works on its store, for an app that keeps
//! the store in a thread of its own.
//!
//! All of it is text in a slot of a stream: what is kept of a file is under the file's own
//! stream, and a list under the list's. So it goes at once when access to that ends, and all of
//! it goes with the account.

use std::collections::BTreeMap;

use aulora_storage::{DraftSave, MAX_DRAFT, Store};

/// Work for [`Keeper::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq, Eq)]
pub struct Job(pub(crate) Work);

#[derive(PartialEq, Eq)]
pub(crate) enum Work {
    Load(Slot),
    /// Without any text it is forgotten.
    Save(Slot, String),
    /// Nobody may see these streams any more.
    Purge(Vec<String>),
}

// What is kept has names and content in it.
impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(slot) => write!(f, "Load({slot:?})"),
            Self::Save(slot, text) => write!(f, "Save({slot:?}, {} bytes)", text.len()),
            Self::Purge(streams) => write!(f, "Purge({} streams)", streams.len()),
        }
    }
}

/// Where a text is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Slot {
    pub stream: String,
    pub name: &'static str,
}

impl Slot {
    pub(crate) fn new(stream: impl Into<String>, name: &'static str) -> Self {
        Self {
            stream: stream.into(),
            name,
        }
    }
}

/// What came of a [`Job`], for [`Drive::back`](crate::Drive::back).
#[derive(PartialEq, Eq)]
pub struct Back {
    pub(crate) slot: Slot,
    /// Empty if nothing is kept there.
    pub(crate) text: String,
}

impl std::fmt::Debug for Back {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Back({:?}, {} bytes)", self.slot, self.text.len())
    }
}

/// Lives beside the store of one account.
#[derive(Default)]
pub struct Keeper {
    /// The revision of each text that was read or written.
    known: BTreeMap<Slot, u64>,
}

impl Keeper {
    /// Can wait for the disk, so never call it where something is drawn.
    pub fn run(&mut self, store: &mut Store, job: Job) -> Option<Back> {
        match job.0 {
            Work::Load(slot) => {
                // Without it, the server is asked for everything.
                let found = store.draft(&slot.stream, slot.name).unwrap_or_default();
                self.known.insert(slot.clone(), found.revision);
                Some(Back {
                    slot,
                    text: found.text,
                })
            }
            Work::Save(slot, text) => {
                self.save(store, slot, &text);
                None
            }
            Work::Purge(streams) => {
                let all: Vec<&str> = streams.iter().map(String::as_str).collect();
                // It is hidden at once, and the store tries again by itself to erase it.
                let _ = store.purge(&all);
                self.known.retain(|slot, _| !streams.contains(&slot.stream));
                None
            }
        }
    }

    fn save(&mut self, store: &mut Store, slot: Slot, text: &str) {
        // Something older would be taken for the whole.
        let text = if text.len() > MAX_DRAFT { "" } else { text };
        let mut base = self.known.get(&slot).copied().unwrap_or_default();
        // Nobody else writes here, but it may not have been read yet.
        for _ in 0..2 {
            match store.save_draft(&slot.stream, slot.name, base, text) {
                Ok(DraftSave::Saved(revision)) => {
                    self.known.insert(slot, revision);
                    return;
                }
                Ok(DraftSave::Conflict(other)) => base = other.revision,
                Err(_) => return,
            }
        }
    }
}
