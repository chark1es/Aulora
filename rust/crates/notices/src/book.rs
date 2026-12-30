//! What a device remembers of an account's notices, sealed in the account's store: what was
//! decided already, and what the system shows.

use aulora_api::Id;
use aulora_storage::{DraftSave, Error, Store};
use serde::{Deserialize, Serialize};

use crate::{
    Place,
    short::{self, Read, object},
    table::sort,
    waits::Kept,
};

/// Under the person's own stream, so it goes away with everything else of the account.
const SLOT: &str = ":notices";
const LIST: &str = ":for-you";
/// Where this keeps something of its own among the drafts of a person. Nobody has written that.
pub const SLOTS: [&str; 2] = [SLOT, LIST];
/// How the IDs of notices from the app itself begin.
pub(crate) const OWN: &str = "own:";
const DECIDED: usize = 600;
const SHOWN: usize = 64;
/// The same card can have news again after this time. A phone hears of one change twice, in
/// a push and on its connection, with less between them.
const CARD_AGAIN: i64 = 60_000;

/// A notice that the system still shows, as far as this device knows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shown {
    pub id: String,
    pub place: Place,
    pub at: i64,
    /// For a message, its place in the channel or thread.
    #[serde(default)]
    pub seq: i64,
    /// Over by itself then, such as a call that rings.
    #[serde(default)]
    pub until: Option<i64>,
}
object!(Shown {
    id: "id",
    place: "place",
    at: "at",
    seq: "seq" or 0,
    until: "until",
});

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Book {
    /// When this device began. Nothing from before is announced.
    pub since: i64,
    /// The last event of the person's own stream.
    pub cursor: Option<i64>,
    /// Each thing is decided once, whether it was shown or not. With the time.
    pub decided: Vec<(String, i64)>,
    pub shown: Vec<Shown>,
}
object!(Book default {
    since: "since",
    cursor: "cursor",
    decided: "decided",
    shown: "shown",
});

fn set(list: &mut Vec<(String, i64)>, id: &str, at: i64) {
    match list.iter_mut().find(|(own, _)| own == id) {
        Some((_, own)) => *own = (*own).max(at),
        None => list.push((id.to_owned(), at)),
    }
}

/// Keeps the newest.
fn cut(list: &mut Vec<(String, i64)>) {
    if list.len() > DECIDED {
        sort(list, |a, b| a.1 < b.1);
        list.drain(..list.len() - DECIDED);
    }
}

impl Book {
    pub fn is_decided(&self, id: &str, now: i64) -> bool {
        let found = self.decided.iter().find(|(own, _)| own == id);
        found.is_some_and(|(_, at)| !id.starts_with("card:") || now - at < CARD_AGAIN)
    }

    pub fn decide(&mut self, id: &str, now: i64) {
        // Each of these is news, also about the same place. Nobody else tells of it.
        if id.starts_with(OWN) {
            return;
        }
        set(&mut self.decided, id, now);
        cut(&mut self.decided);
    }

    pub fn show(&mut self, shown: Shown) {
        self.shown.retain(|one| one.id != shown.id);
        self.shown.push(shown);
        if self.shown.len() > SHOWN {
            self.shown.remove(0);
        }
    }

    /// Takes those away that `gone` names. Returns their IDs.
    pub fn hide(&mut self, gone: impl Fn(&Shown) -> bool) -> Vec<String> {
        let all = std::mem::take(&mut self.shown);
        let (gone, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(gone);
        self.shown = rest;
        gone.into_iter().map(|one| one.id).collect()
    }

    /// What another process of this app decided stays decided, and what it shows can be taken
    /// away.
    pub fn join(&mut self, other: Self) {
        for one in other.shown {
            let known = self.decided.iter().any(|(id, _)| *id == one.id);
            if !known {
                self.show(one);
            }
        }
        for (id, at) in other.decided {
            set(&mut self.decided, &id, at);
        }
        cut(&mut self.decided);
        self.since = self.since.max(other.since);
    }

    /// For another process: IDs and times, and neither content nor who wrote what. What the app
    /// said itself isn't in it, because a process that starts takes that away.
    fn ledger(&self) -> String {
        let shown = self.shown.iter().filter(|one| !one.id.starts_with(OWN));
        let ledger = Self {
            cursor: None,
            shown: shown.cloned().collect(),
            ..self.clone()
        };
        written(&ledger).unwrap_or_default()
    }

    /// Nothing in it if this version can't read it.
    pub fn of_ledger(text: &str) -> Self {
        short::read(text).unwrap_or_default()
    }
}

/// Work on an account's store, in the thread that has it. Do it in order.
#[derive(Debug, PartialEq)]
pub struct Job {
    pub account: u64,
    pub(crate) me: Id,
    pub(crate) work: Work,
    /// The book has something in it that another process left.
    pub(crate) takes_in: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Work {
    Open,
    Keep(Box<Book>),
    KeepList(Box<Kept>),
}

/// What came of a [`Job`], for [`Notices::back`](crate::Notices::back).
#[derive(Debug, PartialEq)]
pub struct Back {
    pub(crate) account: u64,
    pub(crate) what: Came,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Came {
    Opened {
        /// Nothing if the store can't be read now. Then the list says nothing either.
        book: Option<Box<Book>>,
        list: Box<Kept>,
    },
    /// What another process left is saved.
    TookIn,
}

/// Always through a value, so that the code of each type is there once.
fn written(what: &impl Serialize) -> Option<String> {
    Some(serde_json::to_value(what).ok()?.to_string())
}

/// Nothing if the store can't say now what it has. That isn't the same as an empty one, so nothing
/// may be written there before it was read.
fn read<T: Default + Read>(store: &mut Store, stream: &str, slot: &str) -> Option<T> {
    let text = match store.draft(stream, slot) {
        Ok(draft) => draft.text,
        // Waiting doesn't help, and nobody has written any of it.
        Err(Error::Damaged(_)) => {
            let _ = store.give_up_draft(stream, slot);
            String::new()
        }
        Err(_) => return None,
    };
    // Without an older one, or with one that this version can't read, it starts anew.
    Some(short::read(&text).unwrap_or_default())
}

/// If it can't be saved, everything still works until the app ends. Then something may be
/// announced once more, or an older list is there for a moment. Returns whether it is saved.
fn keep(store: &mut Store, stream: &str, slot: &str, what: &impl Serialize) -> bool {
    let Ok(draft) = store.draft(stream, slot) else {
        return false;
    };
    let Some(text) = written(what) else {
        return false;
    };
    let saved = store.save_draft(stream, slot, draft.revision, &text);
    debug_assert!(!matches!(saved, Ok(DraftSave::Conflict(_))));
    matches!(saved, Ok(DraftSave::Saved(_)))
}

impl Job {
    /// What to hand to [`Notices::back`](crate::Notices::back) if there is no store to run it on.
    /// It is tried again then, and until there is one nothing is remembered.
    pub fn lost(self) -> Option<Back> {
        let what = Came::Opened {
            book: None,
            list: Box::default(),
        };
        matches!(self.work, Work::Open).then_some(Back {
            account: self.account,
            what,
        })
    }

    /// Hand what it returns to [`Notices::back`](crate::Notices::back).
    pub fn run(self, store: &mut Store) -> Option<Back> {
        let stream = format!("user:{}", self.me);
        let account = self.account;
        match self.work {
            Work::Open => {
                let book = read(store, &stream, SLOT);
                let list = read(store, &stream, LIST);
                let what = match (book, list) {
                    (Some(book), Some(list)) => Came::Opened {
                        book: Some(Box::new(book)),
                        list: Box::new(list),
                    },
                    _ => Came::Opened {
                        book: None,
                        list: Box::default(),
                    },
                };
                return Some(Back { account, what });
            }
            Work::Keep(book) => {
                let is_kept = keep(store, &stream, SLOT, &*book);
                return (is_kept && self.takes_in).then_some(Back {
                    account,
                    what: Came::TookIn,
                });
            }
            Work::KeepList(list) => {
                keep(store, &stream, LIST, &*list);
            }
        }
        None
    }

    /// The same for a process that can't have the store, because the app has it: the one that
    /// a push wakes on an iPhone. `ledgers` are what the app and earlier ones of these
    /// processes wrote.
    pub fn run_apart(self, ledgers: &[&str]) -> Apart {
        match self.work {
            Work::Open => {
                let mut book = Book::default();
                for text in ledgers {
                    book.join(Book::of_ledger(text));
                }
                Apart::Back(Back {
                    account: self.account,
                    what: Came::Opened {
                        book: Some(Box::new(book)),
                        list: Box::default(),
                    },
                })
            }
            Work::Keep(book) => Apart::Write(book.ledger()),
            Work::KeepList(_) => Apart::Nothing,
        }
    }

    /// What the app writes for such a process, whenever there is something. It has no content,
    /// but it says which messages there were, so protect the file like the app's others.
    pub fn ledger(&self) -> Option<String> {
        match &self.work {
            Work::Open | Work::KeepList(_) => None,
            Work::Keep(book) => Some(book.ledger()),
        }
    }
}

/// What came of [`Job::run_apart`].
#[derive(Debug)]
pub enum Apart {
    /// For [`Notices::back`](crate::Notices::back).
    Back(Back),
    /// Put this into the process's own file, in place of what was there. The app hands it to
    /// [`Notices::reopened`](crate::Notices::reopened).
    Write(String),
    /// This is only for a store.
    Nothing,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn shown(id: &str) -> Shown {
        Shown {
            id: id.into(),
            place: Place::Card {
                board: None,
                card: self::id("k"),
            },
            at: 0,
            seq: 0,
            until: None,
        }
    }

    #[test]
    fn it_is_read_as_serde_reads_it() {
        use crate::short::tests::agree;
        let shown = shown("card:k");
        let one = serde_json::to_value(&shown).unwrap();
        assert!(agree::<Shown>(&[one]) > 3);
        let book = Book {
            since: 3,
            cursor: Some(4),
            decided: vec![("message:a".into(), 5)],
            shown: vec![shown],
        };
        let whole = serde_json::to_value(&book).unwrap();
        assert!(agree::<Book>(&[whole, serde_json::json!({})]) > 5);
        assert_eq!(short::read(&written(&book).unwrap()), Some(book));
    }

    #[test]
    fn a_message_is_decided_for_good_and_a_card_for_a_minute() {
        let mut book = Book::default();
        book.decide("message:a", 0);
        book.decide("card:k", 0);
        assert!(book.is_decided("message:a", i64::MAX));
        assert!(book.is_decided("card:k", CARD_AGAIN - 1));
        assert!(!book.is_decided("card:k", CARD_AGAIN));
        assert!(!book.is_decided("message:b", 0));
    }

    #[test]
    fn only_the_oldest_is_forgotten() {
        let mut book = Book::default();
        for at in 0..=DECIDED as i64 {
            book.decide(&format!("message:{at}"), at);
        }
        assert!(!book.is_decided("message:0", 0));
        assert!(book.is_decided("message:1", 0));
        for at in 0..=SHOWN {
            book.show(shown(&at.to_string()));
        }
        assert_eq!(book.shown.len(), SHOWN);
        assert_eq!(book.hide(|one| one.id == "1"), ["1"]);
        assert!(book.hide(|one| one.id == "1").is_empty());
    }

    #[test]
    fn what_another_process_decided_stays_decided() {
        let mut book = Book::default();
        book.decide("message:a", 1);
        let mut other = Book::default();
        other.decide("message:b", 2);
        // Of the two, only the first is news. The other was hidden here meanwhile.
        other.show(shown("message:b"));
        other.show(shown("message:a"));
        other.show(shown("own:board/card/c1"));
        book.join(Book::of_ledger(&other.ledger()));
        assert_eq!(book.shown.len(), 1);
        assert_eq!(book.shown[0].id, "message:b");
        assert!(book.is_decided("message:a", 9) && book.is_decided("message:b", 9));
    }
}
