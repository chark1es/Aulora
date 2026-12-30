//! What a device keeps of notes, sealed by the store: the library, the notes that someone
//! read last, and everything that isn't saved. An app calls this where its store lives,
//! which can be a thread of its own.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    access::Me,
    notes::{FolderChange, Library, Note, NoteChange, NotePage, TagChange},
};
use aulora_client_notes::{Editing, Order, edit::draft_slot};
use aulora_storage::{
    Change, Collection, Draft, DraftSave, Edge, Error, Event, Record, Result, Store,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::STREAM;

/// Boards have the numbers before these.
const ABOUT: Collection = number(24);
const FOLDERS: Collection = number(25);
const TAGS: Collection = number(26);
const NOTES: Collection = number(27);
const BODIES: Collection = number(28);

/// The only record of [`ABOUT`].
const LIBRARY: &str = "library";
/// The notes with unsaved text, among the drafts. No ID has a colon.
const OPEN: &str = ":open";
/// The order of the lists, among the drafts too, because a new snapshot leaves those alone.
const ORDER: &str = ":order";
/// Where this crate keeps something of its own among the drafts. Nobody has written that.
pub const OWN_SLOTS: [&str; 2] = [OPEN, ORDER];
/// More than a workspace can have of anything.
const ALL: usize = 4096;
/// So many notes can be read without a connection: those that were read last.
const READ: usize = 100;

const fn number(number: u8) -> Collection {
    match Collection::custom(number) {
        Some(collection) => collection,
        None => panic!("a custom number"),
    }
}

/// Work for [`Keeper::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq)]
pub struct Job(pub(crate) Work);

impl Job {
    /// What comes back if this account has no store: nothing was in it, and it keeps nothing.
    pub fn without_store(&self) -> Option<Back> {
        let came = match &self.0 {
            Work::Open => Came::Opened {
                unsaved: vec![],
                order: None,
                whole: true,
            },
            Work::Library => Came::Library(None),
            Work::Read(note) => Came::Read(note.clone(), None),
            Work::Draft { note, mark, .. } => Came::Drafted {
                note: note.clone(),
                mark: *mark,
                kept: false,
            },
            _ => return None,
        };
        Some(Back(came))
    }
}

/// What came of a [`Job`], for [`Notebook::back`](crate::Notebook::back).
#[derive(Debug, PartialEq)]
pub struct Back(pub(crate) Came);

/// What is known about the kept library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct About {
    /// When it was as the server had it, in the server's time.
    pub at: i64,
    /// Whether every note is in it.
    pub whole: bool,
    /// What the person could do then.
    pub me: Option<Me>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Changed {
    Folder(FolderChange),
    Tag(TagChange),
    Note(NoteChange),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Work {
    /// Finds what an earlier start couldn't save, and nothing else. Again for what couldn't be
    /// read the last time.
    Open,
    Library,
    /// Takes the place of everything that was kept, except for what isn't saved.
    Snapshot {
        head: i64,
        library: Box<Library>,
        about: Box<About>,
    },
    /// An event of the stream. Nothing if it changes nothing here.
    Event {
        seq: i64,
        change: Option<Box<Changed>>,
    },
    /// More of the library, which the server read after the snapshot at `head`.
    Rest {
        head: i64,
        page: Box<NotePage>,
    },
    About(Box<About>),
    Read(Id),
    Body(Box<Note>),
    /// Empty if there is nothing unsaved any more.
    Draft {
        note: Id,
        text: String,
        /// Comes back with [`Came::Drafted`].
        mark: u64,
        /// The notebook has taken in what was found of this note. Before that, this is about
        /// something else, and nothing is written over what was found.
        knows: bool,
    },
    /// What comes first in the lists on this device from now on.
    Order(Order),
    Purge,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Came {
    Opened {
        unsaved: Vec<(Id, Editing)>,
        /// Nothing if nobody has ever chosen one here.
        order: Option<Order>,
        /// There is nothing else that couldn't be read.
        whole: bool,
    },
    Library(Option<Box<Kept>>),
    Read(Id, Option<Box<Note>>),
    Drafted {
        note: Id,
        mark: u64,
        kept: bool,
    },
}

/// The library as this device had it last.
#[derive(Debug, PartialEq)]
pub(crate) struct Kept {
    /// The last event that is in it.
    pub cursor: i64,
    pub about: About,
    pub library: Library,
}

/// Lives beside the store of one account.
#[derive(Debug, Default)]
pub struct Keeper {
    /// Notes with unsaved text, and the revision of each draft.
    drafts: BTreeMap<Id, u64>,
    /// [`OPEN`] was read. Before that nobody may write it: it can name drafts that would never be
    /// found again.
    is_listed: bool,
    /// Notes that it names and whose drafts couldn't be read. They stay in it, and nothing is
    /// written over them.
    unread: BTreeSet<Id>,
    /// Notes with a draft that the notebook was told of, and that it hasn't written since.
    offered: BTreeSet<Id>,
    /// It doesn't name the notes that it should.
    is_stale: bool,
    /// The revision of [`OPEN`].
    open: u64,
    /// That of [`ORDER`].
    order: u64,
}

/// Whether this device has text of notes that nobody has saved, also if nobody has looked at any
/// since the start. Ask before all of it is deleted. Can wait for the disk.
///
/// # Errors
///
/// The store can't be read. Then there can be some.
pub fn has_unsaved(store: &Store) -> Result<bool> {
    let open = names(&store.draft(STREAM, OPEN)?.text)?;
    let mut trouble = None;
    for note in open {
        match store.draft(STREAM, &draft_slot(&note)).and_then(restored) {
            Ok(Some((_, editing))) if editing.is_changed() => return Ok(true),
            Ok(_) => {}
            Err(error) => trouble = Some(error),
        }
    }
    trouble.map_or(Ok(false), Err)
}

/// The notes in [`OPEN`]. A list that this version can't read isn't an empty one.
fn names(text: &str) -> Result<Vec<Id>> {
    if text.is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str(text).map_err(|_| Error::Damaged("the list of drafts"))
}

/// The same for a draft, with its revision. Nothing if it is empty.
fn restored(draft: Draft) -> Result<Option<(u64, Editing)>> {
    if draft.text.is_empty() {
        return Ok(None);
    }
    let editing = Editing::restored(&draft.text).ok_or(Error::Damaged("a draft"))?;
    Ok(Some((draft.revision, editing)))
}

impl Keeper {
    /// Can wait for the disk, so never call it where something is drawn.
    pub fn run(&mut self, store: &mut Store, job: Job) -> Vec<Back> {
        let mut backs = vec![];
        let came = match job.0 {
            Work::Open => {
                let order = store.draft(STREAM, ORDER).unwrap_or_default();
                self.order = order.revision;
                Some(Came::Opened {
                    unsaved: self.look(store),
                    order: serde_json::from_str(&order.text).ok(),
                    whole: self.is_whole(),
                })
            }
            Work::Library => Some(Came::Library(library(store).map(Box::new))),
            Work::Read(note) => {
                let found = store.record(STREAM, BODIES, note.as_str()).ok().flatten();
                let found = found.and_then(|record| read(&record));
                Some(Came::Read(note, found.map(Box::new)))
            }
            Work::Draft {
                note,
                text,
                mark,
                knows,
            } => {
                if knows {
                    self.offered.remove(&note);
                }
                let was_whole = self.is_whole();
                let mut unsaved = if was_whole { vec![] } else { self.look(store) };
                // The notebook puts both together first.
                let mut kept = unsaved.iter().all(|(own, _)| *own != note);
                if kept {
                    match self.draft(store, &note, &text) {
                        Ok(None) => {}
                        Ok(Some(other)) => {
                            unsaved.push((note.clone(), other));
                            kept = false;
                        }
                        Err(_) => kept = false,
                    }
                }
                let whole = self.is_whole();
                if !unsaved.is_empty() || whole != was_whole {
                    backs.push(Back(Came::Opened {
                        unsaved,
                        order: None,
                        whole,
                    }));
                }
                Some(Came::Drafted { note, mark, kept })
            }
            Work::Order(order) => {
                let text = serde_json::to_string(&order).unwrap_or_default();
                // Without it, the next start has the order of before.
                if let Ok(revision) = write(store, ORDER, self.order, &text) {
                    self.order = revision;
                }
                None
            }
            Work::Purge => {
                // It is hidden at once, and the store tries again by itself to erase it.
                let _ = store.purge(&[STREAM]);
                *self = Self::default();
                None
            }
            // Without any of these, the next start asks the server for more.
            Work::Snapshot {
                head,
                library,
                about,
            } => {
                let _ = snapshot(store, head, &library, &about);
                None
            }
            Work::Event { seq, change } => {
                let changes = change.map(|change| changes(&change, seq));
                let changes = changes.unwrap_or_default();
                let _ = store.apply(STREAM, &[Event { seq, changes }]);
                None
            }
            Work::Rest { head, page } => {
                let notes = page.notes.iter();
                let notes: Vec<Change> = notes.map(|n| put(NOTES, &n.id, n, head)).collect();
                let _ = store.history(STREAM, head, &notes);
                None
            }
            Work::About(about) => {
                let _ = tell(store, &about);
                None
            }
            Work::Body(note) => {
                let _ = body(store, &note);
                None
            }
        };
        backs.extend(came.map(Back));
        backs
    }

    fn is_whole(&self) -> bool {
        self.is_listed && self.unread.is_empty()
    }

    /// Reads whatever couldn't be read until now, and returns what is new.
    fn look(&mut self, store: &Store) -> Vec<(Id, Editing)> {
        if !self.is_listed {
            let open = store.draft(STREAM, OPEN);
            let Ok((revision, notes)) =
                open.and_then(|open| Ok((open.revision, names(&open.text)?)))
            else {
                return vec![];
            };
            (self.is_listed, self.open) = (true, revision);
            let new = notes.into_iter();
            self.unread
                .extend(new.filter(|note| !self.drafts.contains_key(note)));
        }
        let mut found = vec![];
        for note in std::mem::take(&mut self.unread) {
            match store.draft(STREAM, &draft_slot(&note)).and_then(restored) {
                Ok(Some((revision, editing))) => {
                    self.drafts.insert(note.clone(), revision);
                    self.offered.insert(note.clone());
                    found.push((note, editing));
                }
                // Access to notes has ended meanwhile, or only its name was there.
                Ok(None) | Err(Error::Denied) => self.is_stale = true,
                Err(_) => {
                    self.unread.insert(note);
                }
            }
        }
        found
    }

    /// The list of drafts names one before it is there, and until it is gone. So a crash
    /// can leave a name without a draft, but never a draft that nobody finds.
    ///
    /// Returns what somebody else has left there. Then nothing is written over it.
    fn draft(&mut self, store: &mut Store, note: &Id, text: &str) -> Result<Option<Editing>> {
        let slot = draft_slot(note);
        if self.unread.contains(note) || self.offered.contains(note) {
            return Err(Error::Damaged("a draft"));
        }
        if !self.drafts.contains_key(note) {
            if text.is_empty() && self.is_whole() {
                return Ok(None);
            }
            let there = store.draft(STREAM, &slot)?;
            let revision = there.revision;
            let other = restored(there)?;
            if other.is_none() && text.is_empty() {
                return Ok(None);
            }
            self.drafts.insert(note.clone(), revision);
            self.is_stale = true;
            if let Some((_, editing)) = other {
                self.offered.insert(note.clone());
                return Ok(Some(editing));
            }
        }
        // Without the list, the text can still be written, but nobody may rely on it.
        let listed = self.list(store);
        let base = self.drafts.get(note).copied().unwrap_or_default();
        let revision = write(store, &slot, base, text)?;
        if text.is_empty() {
            self.drafts.remove(note);
            self.is_stale = true;
            self.list(store)?;
        } else {
            self.drafts.insert(note.clone(), revision);
            listed?;
        }
        Ok(None)
    }

    fn list(&mut self, store: &mut Store) -> Result<()> {
        if !self.is_stale {
            return Ok(());
        }
        if !self.is_listed {
            return Err(Error::Damaged("the list of drafts"));
        }
        let open: BTreeSet<&Id> = self.drafts.keys().chain(&self.unread).collect();
        let text = if open.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&open).unwrap_or_default()
        };
        self.open = write(store, OPEN, self.open, &text)?;
        self.is_stale = false;
        Ok(())
    }
}

/// Saves a draft over the one with this revision, and says which it has then.
fn write(store: &mut Store, slot: &str, base: u64, text: &str) -> Result<u64> {
    let mut saved = store.save_draft(STREAM, slot, base, text)?;
    if let DraftSave::Conflict(other) = saved {
        // Something else saved this place first. What is being typed wins.
        saved = store.save_draft(STREAM, slot, other.revision, text)?;
    }
    Ok(match saved {
        DraftSave::Saved(revision) => revision,
        DraftSave::Conflict(other) => other.revision,
    })
}

fn read<T: DeserializeOwned>(record: &Record) -> Option<T> {
    serde_json::from_slice(&record.body).ok()
}

fn all<T: DeserializeOwned>(store: &Store, collection: Collection) -> Option<Vec<T>> {
    let found = store.records(STREAM, collection, Edge::Oldest, ALL).ok()?;
    Some(found.iter().filter_map(read).collect())
}

/// Nothing if this device has none, or can't read it.
fn library(store: &Store) -> Option<Kept> {
    let cursor = store.cursor(STREAM).ok()??;
    let about = store.record(STREAM, ABOUT, LIBRARY).ok()??;
    let mut library = Library {
        folders: all(store, FOLDERS)?,
        tags: all(store, TAGS)?,
        notes: all(store, NOTES)?,
        next: None,
    };
    // A deleted tag leaves every note without an event about them.
    let tags: BTreeSet<&Id> = library.tags.iter().map(|tag| &tag.id).collect();
    for note in &mut library.notes {
        note.tags.retain(|tag| tags.contains(tag));
    }
    Some(Kept {
        cursor,
        about: read(&about)?,
        library,
    })
}

/// Positions can be seen without the key, so all of these are the same.
fn put<T: Serialize>(collection: Collection, key: &Id, value: &T, revision: i64) -> Change {
    record(collection, key.as_str(), value, revision, 0)
}

fn record<T: Serialize>(
    collection: Collection,
    key: &str,
    value: &T,
    revision: i64,
    position: i64,
) -> Change {
    Change::Put {
        collection,
        record: Record {
            key: key.to_owned(),
            revision,
            position,
            body: serde_json::to_vec(value).unwrap_or_default(),
        },
        search: None,
    }
}

fn delete(collection: Collection, key: &Id, revision: i64) -> Change {
    Change::Delete {
        collection,
        key: key.to_string(),
        revision,
    }
}

fn changes(change: &Changed, seq: i64) -> Vec<Change> {
    let one = |put: Option<Change>, collection, id: &Id| {
        vec![put.unwrap_or_else(|| delete(collection, id, seq))]
    };
    match change {
        Changed::Folder(FolderChange { id, folder }) => {
            let folder = folder.as_ref();
            one(folder.map(|it| put(FOLDERS, id, it, seq)), FOLDERS, id)
        }
        Changed::Tag(TagChange { id, tag }) => {
            let tag = tag.as_ref();
            one(tag.map(|it| put(TAGS, id, it, seq)), TAGS, id)
        }
        Changed::Note(NoteChange { id, note }) => match note {
            Some(note) => vec![put(NOTES, id, note, seq)],
            // Its text goes with it. A deleted note never comes back.
            None => vec![delete(NOTES, id, seq), delete(BODIES, id, i64::MAX)],
        },
    }
}

fn snapshot(store: &mut Store, head: i64, library: &Library, about: &About) -> Result<()> {
    let mut changes = vec![record(ABOUT, LIBRARY, about, 1, 0)];
    changes.extend(library.folders.iter().map(|f| put(FOLDERS, &f.id, f, head)));
    changes.extend(library.tags.iter().map(|t| put(TAGS, &t.id, t, head)));
    changes.extend(library.notes.iter().map(|n| put(NOTES, &n.id, n, head)));
    // The snapshot clears everything, and the texts that are still right would be asked for
    // again, or be missing without a connection.
    let kept = store.records(STREAM, BODIES, Edge::Oldest, READ + 1);
    let right = |record: &Record| {
        let note: Option<Note> = read(record);
        note.is_some_and(|kept| {
            let mut notes = library.notes.iter();
            notes.any(|n| n.id == kept.summary.id && n.revision == kept.summary.revision)
        })
    };
    let kept = kept.unwrap_or_default().into_iter().filter(right);
    changes.extend(kept.map(|record| Change::Put {
        collection: BODIES,
        record,
        search: None,
    }));
    store.snapshot(STREAM, head, &changes)
}

fn tell(store: &mut Store, about: &About) -> Result<()> {
    let Some(head) = store.cursor(STREAM)? else {
        return Ok(());
    };
    let known = store.record(STREAM, ABOUT, LIBRARY)?;
    let revision = known.map_or(0, |record| record.revision) + 1;
    store.history(STREAM, head, &[record(ABOUT, LIBRARY, about, revision, 0)])
}

/// The one that was read last has the highest number, and the lowest ones go.
fn body(store: &mut Store, note: &Note) -> Result<()> {
    let Some(head) = store.cursor(STREAM)? else {
        return Ok(());
    };
    let last = store.records(STREAM, BODIES, Edge::Newest, 1)?;
    let next = last.first().map_or(0, |record| record.position) + 1;
    let key = note.summary.id.as_str();
    store.history(STREAM, head, &[record(BODIES, key, note, next, next)])?;
    let kept = store.records(STREAM, BODIES, Edge::Oldest, READ + 1)?;
    let Some(oldest) = kept.first().filter(|_| kept.len() > READ) else {
        return Ok(());
    };
    let gone = Change::Delete {
        collection: BODIES,
        key: oldest.key.clone(),
        revision: next,
    };
    store.history(STREAM, head, &[gone])
}
