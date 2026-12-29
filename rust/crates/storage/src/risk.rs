//! What is lost if the app ends now. The store answers that by itself, so nobody who writes into it
//! has to report anything, and no view that has closed can be forgotten.
use crate::{DraftSave, Error, Persistence, Result, Store};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Why the disk doesn't have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// It couldn't be written the last time, such as on a full disk. An older text may be there.
    Refused,
    /// A draft in a store that is only in memory.
    InMemory,
    /// The same for something that waits for the server.
    Unsent,
}

/// Something that only the memory has. Two are equal only if it is the same text in the same place,
/// so an answer about one says nothing about another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Risk {
    pub why: Why,
    pub stream: String,
    /// The slot of a draft, or the ID of an operation.
    pub place: String,
    /// Stands for the text.
    pub mark: u64,
}

fn mark(what: &[u8]) -> u64 {
    let mut mark = DefaultHasher::new();
    what.hash(&mut mark);
    mark.finish()
}

impl Store {
    /// Notes how it went. Without words there is nothing to lose. Where access has ended, the app
    /// that purges the stream offers them for copying.
    pub(crate) fn note_draft(
        &mut self,
        stream: &str,
        slot: &str,
        text: &str,
        saved: &Result<DraftSave>,
    ) {
        let place = (stream.to_owned(), slot.to_owned());
        let is_empty = text.trim().is_empty();
        match saved {
            // Whoever merges it saves it once more.
            Ok(DraftSave::Conflict(_)) => {}
            Ok(DraftSave::Saved(_)) => {
                self.refused.remove(&place);
                if is_empty || self.is_durable() {
                    self.held.remove(&place);
                } else {
                    self.held.insert(place, mark(text.as_bytes()));
                }
            }
            Err(error) if is_empty || *error == Error::Denied => {
                self.refused.remove(&place);
            }
            Err(_) => {
                self.refused.insert(place, mark(text.as_bytes()));
            }
        }
    }

    /// Nothing is left in this slot, or an empty draft, whatever was before.
    pub(crate) fn forget_risk(&mut self, stream: &str, slot: &str) {
        let place = (stream.to_owned(), slot.to_owned());
        self.refused.remove(&place);
        self.held.remove(&place);
    }

    pub(crate) fn forget_risks(&mut self, stream: &str) {
        self.refused.retain(|(of, _), _| of != stream);
        self.held.retain(|(of, _), _| of != stream);
    }

    fn is_durable(&self) -> bool {
        matches!(self.persistence(), Persistence::Durable)
    }

    /// Everything that is lost if the app ends now, in an order that stays the same. Ask before that,
    /// and ask again if there is anything in it then that wasn't in it before.
    pub fn risks(&self) -> Vec<Risk> {
        let draft = |why, (stream, place): &(String, String), mark: u64| Risk {
            why,
            stream: stream.clone(),
            place: place.clone(),
            mark,
        };
        let refused = self.refused.iter();
        let refused = refused.map(|(place, mark)| draft(Why::Refused, place, *mark));
        let held = self.held.iter();
        let held = held.map(|(place, mark)| draft(Why::InMemory, place, *mark));
        let mut all: Vec<Risk> = refused.chain(held).collect();
        if !self.is_durable() {
            // An operation never changes its content.
            all.extend(self.outbox.all().map(|operation| Risk {
                why: Why::Unsent,
                stream: operation.stream.clone(),
                place: operation.id.clone(),
                mark: 0,
            }));
        }
        all
    }
}
