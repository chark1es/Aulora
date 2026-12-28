//! What a leaving page still had to store.
//!
//! A browser can drop an IndexedDB transaction when its page goes away, and a
//! page can't wait there. It can write to `localStorage`, which is synchronous.
//! So it leaves its unconfirmed writes there, and the next start applies them.
//! They are the store's own cells, already encrypted.
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]
use crate::cells;
use aulora_storage::backend::{Batch, Write};

const FORMAT: u8 = 1;
const PUT: u8 = 0;
const DELETE: u8 = 1;
const DELETE_SCOPE: u8 = 2;

/// Names the last write that the database holds: the session, and its number.
pub fn mark(session: &str, number: u64) -> String {
    format!("{session}:{number}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    /// The database's mark when this session began.
    pub start: String,
    pub session: String,
    /// The wrapping secret was destroyed too, as when signing out.
    pub forget: bool,
    pub batch: Batch,
}

impl Journal {
    /// Whether the database still lacks this. Anything newer in it wins.
    pub fn applies(&self, mark: &str) -> bool {
        let newest = mark
            .rsplit_once(':')
            .filter(|(session, _)| *session == self.session)
            .and_then(|(_, number)| number.parse::<u64>().ok());
        match newest {
            Some(number) => number < self.batch.number,
            None => mark == self.start,
        }
    }

    pub fn mark(&self) -> String {
        mark(&self.session, self.batch.number)
    }

    /// One character for each byte, which is all that `localStorage` takes.
    pub fn encode(&self) -> String {
        let mut out = vec![FORMAT, u8::from(self.forget), u8::from(self.batch.clear)];
        out.extend(self.batch.number.to_be_bytes());
        let mut field = |bytes: &[u8]| {
            out.extend((bytes.len() as u64).to_be_bytes());
            out.extend(bytes);
        };
        field(self.start.as_bytes());
        field(self.session.as_bytes());
        for write in &self.batch.writes {
            match write {
                Write::Put {
                    at,
                    position,
                    value,
                } => {
                    field(&[PUT]);
                    field(&cells::key(at));
                    field(&cells::value(*position, value));
                }
                Write::Delete(at) => {
                    field(&[DELETE]);
                    field(&cells::key(at));
                }
                Write::DeleteScope(scope) => {
                    field(&[DELETE_SCOPE]);
                    field(scope);
                }
            }
        }
        out.into_iter().map(char::from).collect()
    }

    /// `None` for anything that isn't whole. A part of a batch must not apply.
    pub fn decode(text: &str) -> Option<Self> {
        let bytes: Vec<u8> = text
            .chars()
            .map(|c| u8::try_from(c).ok())
            .collect::<Option<_>>()?;
        let ([format, forget, clear], rest) = bytes.split_first_chunk::<3>()?;
        let (number, mut rest) = rest.split_first_chunk::<8>()?;
        if *format != FORMAT {
            return None;
        }
        let mut fields = vec![];
        while !rest.is_empty() {
            let (length, after) = rest.split_first_chunk::<8>()?;
            let length = usize::try_from(u64::from_be_bytes(*length)).ok()?;
            let (field, after) = after.split_at_checked(length)?;
            fields.push(field);
            rest = after;
        }
        let mut fields = fields.into_iter();
        let mut name = || String::from_utf8(fields.next()?.to_vec()).ok();
        let (start, session) = (name()?, name()?);
        let mut writes = vec![];
        while let Some(kind) = fields.next() {
            let key = fields.next()?;
            writes.push(match *kind {
                [PUT] => {
                    let (at, cell) = cells::parse(key, fields.next()?)?;
                    Write::Put {
                        at,
                        position: cell.position,
                        value: cell.value,
                    }
                }
                [DELETE] => Write::Delete(cells::parse(key, &[0; 8])?.0),
                [DELETE_SCOPE] => Write::DeleteScope(key.try_into().ok()?),
                _ => return None,
            });
        }
        Some(Self {
            start,
            session,
            forget: *forget == 1,
            batch: Batch {
                number: u64::from_be_bytes(*number),
                clear: *clear == 1,
                writes,
            },
        })
    }
}

#[cfg(target_family = "wasm")]
mod kept {
    use super::Journal;

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    fn key(account: &str) -> String {
        format!("aulora-journal-{account}")
    }

    /// Fails when there is no room. Then only IndexedDB can save it.
    pub fn leave(account: &str, journal: &Journal) -> bool {
        storage().is_some_and(|s| s.set_item(&key(account), &journal.encode()).is_ok())
    }

    pub fn find(account: &str) -> Option<Journal> {
        Journal::decode(&storage()?.get_item(&key(account)).ok()??)
    }

    pub fn remove(account: &str) {
        if let Some(storage) = storage() {
            let _ = storage.remove_item(&key(account));
        }
    }
}
#[cfg(target_family = "wasm")]
pub use kept::{find, leave, remove};

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_storage::backend::{Address, Table};

    fn journal() -> Journal {
        let at = Address {
            table: Table(4),
            scope: [7; 16],
            key: [255; 16],
        };
        Journal {
            start: "earlier:9".into(),
            session: "this".into(),
            forget: false,
            batch: Batch {
                number: 5,
                clear: true,
                writes: vec![
                    Write::Put {
                        at,
                        position: -3,
                        value: (0..=255).collect(),
                    },
                    Write::Delete(at),
                    Write::DeleteScope([1; 16]),
                ],
            },
        }
    }

    #[test]
    fn a_journal_reads_back_whole_or_not_at_all() {
        let journal = journal();
        let text = journal.encode();
        assert_eq!(Journal::decode(&text), Some(journal.clone()));
        let empty = Journal {
            batch: Batch {
                writes: vec![],
                ..journal.batch.clone()
            },
            ..journal
        };
        assert_eq!(Journal::decode(&empty.encode()), Some(empty));
        for bad in ["", "\u{1}", "é€", &text[1..]] {
            assert_eq!(Journal::decode(bad), None);
        }
        let mut cut: Vec<char> = text.chars().collect();
        cut.pop();
        assert_eq!(Journal::decode(&cut.into_iter().collect::<String>()), None);
    }

    #[test]
    fn only_what_the_database_lacks_is_applied() {
        let journal = journal();
        // Nothing of this session arrived, or only an earlier part of it.
        assert!(journal.applies("earlier:9"));
        assert!(journal.applies("this:4"));
        // It arrived after all, or something newer did.
        for mark in ["this:5", "this:6", "later:1", "earlier:10", ""] {
            assert!(!journal.applies(mark), "{mark}");
        }
        let first = Journal {
            start: String::new(),
            ..journal
        };
        assert!(first.applies(""));
    }
}
