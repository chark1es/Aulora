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

impl Risk {
    fn is_at(&self, stream: &str, place: &str) -> bool {
        self.stream == stream && self.place == place
    }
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
        let is_empty = text.trim().is_empty();
        let why = match saved {
            // Whoever merges it saves it once more.
            Ok(DraftSave::Conflict(_)) => return,
            Ok(DraftSave::Saved(_)) => {
                self.forget_risk(stream, slot);
                if !is_empty {
                    let mark = mark(text.as_bytes());
                    self.typed.push((stream.to_owned(), slot.to_owned(), mark));
                }
                if is_empty || self.is_durable() {
                    return;
                }
                Why::InMemory
            }
            Err(error) => {
                self.risky
                    .retain(|risk| risk.why != Why::Refused || !risk.is_at(stream, slot));
                if is_empty || *error == Error::Denied {
                    return;
                }
                Why::Refused
            }
        };
        self.risky.push(Risk {
            why,
            stream: stream.to_owned(),
            place: slot.to_owned(),
            mark: mark(text.as_bytes()),
        });
    }

    /// Nothing is left in this slot, or an empty draft, whatever was before.
    pub(crate) fn forget_risk(&mut self, stream: &str, slot: &str) {
        self.risky.retain(|risk| !risk.is_at(stream, slot));
        self.typed
            .retain(|(of, place, _)| of != stream || place != slot);
    }

    pub(crate) fn forget_risks(&mut self, stream: &str) {
        self.risky.retain(|risk| risk.stream != stream);
        self.typed.retain(|(of, _, _)| of != stream);
    }

    /// Every draft that was saved since this store was opened and is still there: its stream, its slot,
    /// and what stands for its text. If somebody has agreed to lose all of it, whatever is in here
    /// then and wasn't before was written after that.
    pub fn typed(&self) -> impl Iterator<Item = (&str, &str, u64)> {
        let all = self.typed.iter();
        all.map(|(stream, slot, mark)| (stream.as_str(), slot.as_str(), *mark))
    }

    fn is_durable(&self) -> bool {
        matches!(self.persistence(), Persistence::Durable)
    }

    /// Everything that is lost if the app ends now, in an order that stays the same. Ask before that,
    /// and ask again if there is anything in it then that wasn't in it before.
    pub fn risks(&self) -> Vec<Risk> {
        let mut all = self.risky.clone();
        all.sort_unstable();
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
