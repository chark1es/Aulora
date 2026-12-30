//! What a device keeps of files, and everything that works on its store, for an app that keeps
//! the store in a thread of its own.
//!
//! All of it is text in a slot of a stream: what is kept of a file is under the file's own
//! stream, and a list under the list's. So it goes at once when access to that ends, and all of
//! it goes with the account.

use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use aulora_storage::{DraftSave, Error, MAX_DRAFT, Result, Store};

/// The stream of everything that is on its way, with one text for each. No server has it.
pub(crate) const WORK: &str = "drive:work";
/// Stands in front of a text that was too long for one record. No JSON begins like this.
const SPLIT: char = '\u{1}';
/// More than anybody can change in a file that the server takes.
const MOST_PARTS: usize = 128;

/// Work for [`Keeper::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq, Eq)]
pub struct Job(pub(crate) Work);

impl Job {
    /// What to give to [`Drive::back`](crate::Drive::back) if the store couldn't even run it,
    /// because it is closed. Ask before you hand the job over.
    pub fn lost(&self) -> Option<Back> {
        match &self.0 {
            Work::Save { write, .. } => Some(Back(Came::Wrote {
                write: *write,
                done: false,
            })),
            Work::Load(slot) => Some(Back(Came::Unread {
                slot: slot.clone(),
                damaged: false,
            })),
            Work::Scan => Some(Back(Came::Unscanned)),
            Work::GiveUp(_) | Work::Purge(_) => None,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(crate) enum Work {
    Load(Slot),
    /// Everything of [`WORK`].
    Scan,
    /// Without any text it is forgotten.
    Save {
        slot: Slot,
        text: Arc<str>,
        write: u64,
    },
    /// Somebody goes on without what is there, although nobody can read it.
    GiveUp(Slot),
    /// Nobody may see these streams any more.
    Purge(Vec<String>),
}

// What is kept has names and content in it.
impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(slot) => write!(f, "Load({slot:?})"),
            Self::Scan => f.write_str("Scan"),
            Self::GiveUp(slot) => write!(f, "GiveUp({slot:?})"),
            Self::Save { slot, text, .. } => write!(f, "Save({slot:?}, {} bytes)", text.len()),
            Self::Purge(streams) => write!(f, "Purge({} streams)", streams.len()),
        }
    }
}

/// Where a text is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Slot {
    pub stream: String,
    pub name: Cow<'static, str>,
}

impl Slot {
    pub(crate) fn new(stream: impl Into<String>, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            stream: stream.into(),
            name: name.into(),
        }
    }

    /// One part of a long text. The two sides take turns.
    fn part(&self, side: u8, at: usize) -> Self {
        Self::new(self.stream.clone(), format!("{}/{side}/{at}", self.name))
    }
}

/// What came of a [`Job`], for [`Drive::back`](crate::Drive::back).
#[derive(PartialEq, Eq)]
pub struct Back(pub(crate) Came);

#[derive(PartialEq, Eq)]
pub(crate) enum Came {
    Loaded {
        slot: Slot,
        /// Empty if nothing is kept there.
        text: String,
    },
    /// Nobody can say what is kept there, or whether anything is. It isn't the same as nothing.
    Unread {
        slot: Slot,
        /// Waiting doesn't help, as far as anybody can say.
        damaged: bool,
    },
    /// The same for everything of [`WORK`].
    Unscanned,
    Scanned {
        texts: Vec<String>,
        /// Some of it can't be read any more.
        damaged: bool,
    },
    Wrote {
        write: u64,
        /// It is on the disk.
        done: bool,
    },
}

impl std::fmt::Debug for Back {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Came::Loaded { slot, text } => write!(f, "Loaded({slot:?}, {} bytes)", text.len()),
            Came::Unread { slot, damaged } => write!(f, "Unread({slot:?}, {damaged})"),
            Came::Unscanned => f.write_str("Unscanned"),
            Came::Scanned { texts, damaged } => {
                write!(f, "Scanned({}, damaged: {damaged})", texts.len())
            }
            Came::Wrote { write, done } => write!(f, "Wrote({write}, {done})"),
        }
    }
}

/// A text in parts. The parts are written first, beside those of the text before, and then this
/// takes the place of the old one. So there is always one that is whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Split {
    side: u8,
    parts: usize,
}

impl Split {
    fn of(text: &str) -> Option<Self> {
        let (side, parts) = text.strip_prefix(SPLIT)?.split_once(' ')?;
        Some(Self {
            side: side.parse().ok()?,
            parts: parts.parse().ok()?,
        })
    }

    fn text(self) -> String {
        format!("{SPLIT}{} {}", self.side, self.parts)
    }
}

fn pieces(mut text: &str) -> Vec<&str> {
    let mut all = vec![];
    while !text.is_empty() {
        let (one, rest) = text.split_at(text.floor_char_boundary(MAX_DRAFT));
        all.push(one);
        text = rest;
    }
    all
}

/// What is kept in a slot, for whoever only looks. Empty if nothing is.
pub(crate) fn whole(store: &Store, slot: &Slot) -> Result<String> {
    let text = store.draft(&slot.stream, &slot.name)?.text;
    let Some(split) = Split::of(&text) else {
        return Ok(text);
    };
    let mut all = String::new();
    for at in 0..split.parts {
        let part = slot.part(split.side, at);
        let part = store.draft(&part.stream, &part.name)?.text;
        if part.is_empty() {
            return Err(Error::Damaged("a part of a long text"));
        }
        all.push_str(&part);
    }
    Ok(all)
}

/// Lives beside the store of one account.
#[derive(Default)]
pub struct Keeper {
    /// The revision of each text that was read or written.
    known: BTreeMap<Slot, u64>,
    /// How each long one is split.
    split: BTreeMap<Slot, Split>,
}

impl Keeper {
    /// Can wait for the disk, so never call it where something is drawn. Pass on what comes
    /// back in any case: **nothing leaves for the server before it.**
    pub fn run(&mut self, store: &mut Store, job: Job) -> Option<Back> {
        Some(Back(match job.0 {
            Work::Load(slot) => match self.load(store, &slot) {
                Ok(text) => Came::Loaded { slot, text },
                Err(error) => {
                    let damaged = matches!(error, Error::Damaged(_));
                    Came::Unread { slot, damaged }
                }
            },
            Work::Scan => match store.drafts(WORK) {
                Ok(found) => Came::Scanned {
                    texts: found.texts,
                    damaged: found.damaged,
                },
                Err(_) => Came::Unscanned,
            },
            Work::GiveUp(slot) => {
                self.give_up(store, &slot);
                return None;
            }
            Work::Save { slot, text, write } => {
                let done = self.save(store, &slot, &text);
                Came::Wrote { write, done }
            }
            Work::Purge(streams) => {
                let all: Vec<&str> = streams.iter().map(String::as_str).collect();
                // It is hidden at once, and the store tries again by itself to erase it.
                let _ = store.purge(&all);
                self.known.retain(|slot, _| !streams.contains(&slot.stream));
                self.split.retain(|slot, _| !streams.contains(&slot.stream));
                return None;
            }
        }))
    }

    fn read(&mut self, store: &Store, slot: &Slot) -> Result<String> {
        let found = store.draft(&slot.stream, &slot.name)?;
        self.known.insert(slot.clone(), found.revision);
        Ok(found.text)
    }

    fn load(&mut self, store: &Store, slot: &Slot) -> Result<String> {
        let text = self.read(store, slot)?;
        let Some(split) = Split::of(&text) else {
            self.split.remove(slot);
            return Ok(text);
        };
        self.split.insert(slot.clone(), split);
        let parts = (0..split.parts).map(|at| self.read(store, &slot.part(split.side, at)));
        parts.collect()
    }

    /// If the disk refuses it, the next text isn't written either, and that is said.
    fn give_up(&mut self, store: &mut Store, slot: &Slot) {
        // The parts of a long one that is there, as far as anybody can say.
        let head = self.read(store, slot).ok();
        if let Some(split) = head.as_deref().and_then(Split::of) {
            for at in 0..split.parts.min(MOST_PARTS) {
                let part = slot.part(split.side, at);
                let _ = store.give_up_draft(&part.stream, &part.name);
                self.known.remove(&part);
            }
        }
        let _ = store.give_up_draft(&slot.stream, &slot.name);
        self.known.remove(slot);
        self.split.remove(slot);
    }

    /// Whether it is on the disk. If not, the text from before still is.
    fn save(&mut self, store: &mut Store, slot: &Slot, text: &str) -> bool {
        if !self.known.contains_key(slot) {
            // The parts of a long one that is there must not be written over before the new one is
            // whole. So nothing is written until it is known.
            let Ok(old) = self.read(store, slot) else {
                return false;
            };
            if let Some(split) = Split::of(&old) {
                self.split.insert(slot.clone(), split);
            }
        }
        let old = self.split.get(slot).copied();
        if text.len() <= MAX_DRAFT {
            if !self.write(store, slot, text) {
                return false;
            }
            self.split.remove(slot);
        } else {
            let parts = pieces(text);
            // Those of `WORK` are found by looking through all of them, so each is whole.
            if parts.len() > MOST_PARTS || slot.stream == WORK {
                return false;
            }
            let split = Split {
                side: old.map_or(0, |old| 1 - old.side.min(1)),
                parts: parts.len(),
            };
            let mut all = parts.iter().enumerate();
            let there = all.all(|(at, one)| self.write(store, &slot.part(split.side, at), one));
            if !there || !self.write(store, slot, &split.text()) {
                return false;
            }
            self.split.insert(slot.clone(), split);
        }
        // Nobody finds these any more. At worst they stay until the next long text.
        if let Some(old) = old {
            for at in 0..old.parts {
                self.write(store, &slot.part(old.side, at), "");
            }
        }
        true
    }

    fn write(&mut self, store: &mut Store, slot: &Slot, text: &str) -> bool {
        let mut base = self.known.get(slot).copied().unwrap_or_default();
        // Nobody else writes here, but it may not have been read yet.
        for _ in 0..2 {
            match store.save_draft(&slot.stream, &slot.name, base, text) {
                Ok(DraftSave::Saved(revision)) => {
                    self.known.insert(slot.clone(), revision);
                    return true;
                }
                Ok(DraftSave::Conflict(other)) => base = other.revision,
                Err(_) => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::store;

    fn save(keeper: &mut Keeper, store: &mut Store, slot: &Slot, text: &str) -> bool {
        let job = Job(Work::Save {
            slot: slot.clone(),
            text: text.into(),
            write: 7,
        });
        match keeper.run(store, job) {
            Some(Back(Came::Wrote { write: 7, done })) => done,
            other => panic!("{other:?}"),
        }
    }

    fn load(keeper: &mut Keeper, store: &mut Store, slot: &Slot) -> String {
        match keeper.run(store, Job(Work::Load(slot.clone()))) {
            Some(Back(Came::Loaded { text, .. })) => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_long_text_is_kept_as_a_whole_also_after_a_restart() {
        let (mut keeper, mut store) = (Keeper::default(), store());
        let slot = Slot::new("file:a", "drive/edits");
        assert!(save(&mut keeper, &mut store, &slot, "short"));
        let long = "ä".repeat(MAX_DRAFT);
        assert!(save(&mut keeper, &mut store, &slot, &long));
        assert!(load(&mut Keeper::default(), &mut store, &slot) == long);
        // A keeper that knows nothing doesn't write over the parts that count.
        let longer = format!("{long}ö");
        let mut keeper = Keeper::default();
        assert!(save(&mut keeper, &mut store, &slot, &longer));
        assert!(load(&mut keeper, &mut store, &slot) == longer);
        assert!(save(&mut keeper, &mut store, &slot, "short again"));
        assert_eq!(load(&mut keeper, &mut store, &slot), "short again");
        let left = store.drafts("file:a").unwrap().texts;
        assert_eq!(left, ["short again"], "no part stays behind");
    }

    /// The app could end in the middle of it, and then neither of the two would be whole.
    #[test]
    fn nothing_is_written_over_a_text_that_could_not_be_read() {
        let owner = aulora_storage::Account::new("https://chat.example.org", "mira").unwrap();
        let (mut store, misses) = aulora_storage::fixtures::on_tired_disk(owner);
        store.authorize().unwrap();
        let slot = Slot::new("file:a", "drive/edits");
        let long = "a".repeat(MAX_DRAFT + 1);
        assert!(save(&mut Keeper::default(), &mut store, &slot, &long));
        let mut keeper = Keeper::default();
        let longer = "b".repeat(MAX_DRAFT + 1);
        misses.store(1, std::sync::atomic::Ordering::Relaxed);
        assert!(!save(&mut keeper, &mut store, &slot, &longer));
        assert!(load(&mut Keeper::default(), &mut store, &slot) == long);
        // It is tried again, and beside the old one then.
        assert!(save(&mut keeper, &mut store, &slot, &longer));
        assert!(load(&mut Keeper::default(), &mut store, &slot) == longer);
    }

    #[test]
    fn what_cannot_be_written_is_said_and_the_old_text_stays() {
        let (mut keeper, mut store) = (Keeper::default(), store());
        let slot = Slot::new(WORK, "1");
        assert!(save(&mut keeper, &mut store, &slot, "one"));
        let long = "a".repeat(MAX_DRAFT + 1);
        assert!(!save(&mut keeper, &mut store, &slot, &long));
        match keeper.run(&mut store, Job(Work::Scan)) {
            Some(Back(Came::Scanned { texts, damaged })) => {
                assert_eq!((texts, damaged), (vec!["one".into()], false));
            }
            other => panic!("{other:?}"),
        }
    }
}
