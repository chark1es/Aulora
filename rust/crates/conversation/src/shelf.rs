//! What a device keeps of a conversation: messages for the next start, the index of the
//! search, and drafts. The store seals all of it. An app calls this where its store lives,
//! which can be a thread of its own.
//!
//! The messages between the *floor* and the end have no gaps, so they can be shown as they
//! are. Older ones get here through an event about them, or after a jump into the past, and only
//! the search uses those.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    chat::{ChannelSnapshot, Message, Quote, Window},
};
use aulora_client_chat::{
    Floor,
    merge::both,
    track::{quote_of, searchable},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use aulora_storage::{
    Change, Collection, Document, DraftSave, Error, Event, Record, Result, SearchText, Store,
};

use crate::{Rescued, Slot, files::Waiting};

/// Its records' positions are the places where complete history begins. The web client uses
/// the same number.
const FLOOR: Collection = match Collection::custom(16) {
    Some(collection) => collection,
    None => panic!("a custom number"),
};
/// Messages on one page, also the first.
const PAGE: usize = 100;

/// Something to write down.
#[derive(Clone, Debug, PartialEq)]
pub enum Keep {
    /// Takes the place of everything that was kept.
    Snapshot {
        head: i64,
        snapshot: ChannelSnapshot,
    },
    /// An event of the stream, with its message if it is about one.
    Event {
        seq: i64,
        message: Option<Box<Message>>,
    },
    /// The page before the message with the seq `before`. The server read it when the stream was
    /// at `as_of`, or later. It joins what is kept only if it touches that.
    Page {
        as_of: i64,
        before: i64,
        window: Window,
    },
    /// Empty if there is none any more.
    Draft { slot: Slot, text: String },
    /// Takes the place of what was kept of this before.
    Unfinished(Unfinished),
    /// Nothing of the conversation may stay, also not what waits to be sent.
    Purge,
}

impl Keep {
    /// Where something is that only this device has: the name of its draft.
    pub(crate) fn own(&self) -> Option<String> {
        match self {
            Self::Draft { slot, .. } => Some(slot.name()),
            Self::Unfinished(_) => Some(UNFINISHED.to_owned()),
            Self::Snapshot { .. } | Self::Event { .. } | Self::Page { .. } | Self::Purge => None,
        }
    }
}

/// What someone is in the middle of, beside the drafts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unfinished {
    /// Messages that are being changed, with their new text.
    pub edits: Vec<(Id, String)>,
    /// What those go over: the [`Message::revision`] that the person saw last. One that isn't here
    /// counts as the text that was sent, so that nobody replaces another one without a question.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    seen: Vec<(Id, i64)>,
    /// The messages that drafts reply to, by the name of the draft's slot. Only their IDs:
    /// a message can be deleted meanwhile, and then its words must not stay in here.
    quotes: Vec<(String, Id)>,
}

impl Unfinished {
    pub(crate) fn new(edits: Vec<(Id, String)>, quotes: impl Iterator<Item = (Slot, Id)>) -> Self {
        let quotes = quotes.map(|(slot, id)| (slot.name(), id)).collect();
        Self {
            edits,
            seen: vec![],
            quotes,
        }
    }

    /// With the revision that each edit goes over.
    pub(crate) fn over(self, seen: Vec<(Id, i64)>) -> Self {
        Self { seen, ..self }
    }

    pub(crate) fn seen(&self, message: &Id) -> i64 {
        let found = self.seen.iter().find(|(own, _)| own == message);
        found.map_or(0, |(_, seen)| *seen)
    }

    pub(crate) fn quotes(&self) -> impl Iterator<Item = (Slot, Id)> {
        let named = |(name, id): &(String, Id)| Some((Slot::named(name)?, id.clone()));
        self.quotes.iter().filter_map(named)
    }

    fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.quotes.is_empty()
    }

    /// With what somebody has begun since, without knowing of this.
    pub(crate) fn and(mut self, since: &Self) -> Self {
        for (message, text) in &since.edits {
            let mut seen = since.seen(message);
            match self.edits.iter_mut().find(|(own, _)| own == message) {
                Some((_, old)) => {
                    *old = both("", text, old);
                    // Both are in there, so it is as old as the older one.
                    seen = seen.min(self.seen(message));
                }
                None => self.edits.push((message.clone(), text.clone())),
            }
            self.seen.retain(|(own, _)| own != message);
            self.seen.push((message.clone(), seen));
        }
        self.quotes
            .retain(|(slot, _)| since.quotes.iter().all(|(own, _)| own != slot));
        self.quotes.extend(since.quotes.iter().cloned());
        self
    }
}

/// Where [`Unfinished`] is among the drafts. No ID has a colon.
pub(crate) const UNFINISHED: &str = ":unfinished";

/// Where the files are that aren't sent, among the drafts of the person's own stream.
const FILES: &str = ":files";

/// The message that a page has to join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub id: Id,
    pub seq: i64,
}

/// The last event that is kept, and the newest messages.
pub type Kept = (i64, Window);

/// What there is to remember beside the store. One for each account.
#[derive(Default)]
pub struct Shelf {
    /// The revision of each draft, by channel and slot.
    drafts: BTreeMap<(Id, String), u64>,
    /// Those that couldn't be read when somebody asked. Nothing is written over what they have.
    unread: BTreeSet<(Id, String)>,
    /// The same of [`FILES`].
    files: u64,
    /// The drafts of messages that wait for their files, each as it was when it was sent.
    submitted: BTreeMap<Id, (Id, String, u64)>,
}

pub(crate) fn stream(channel: &Id) -> String {
    format!("chat:{channel}")
}

impl Slot {
    /// The name of its draft in the store. The web client uses the same.
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Channel => String::new(),
            Self::Thread(root) => root.to_string(),
            Self::Edit(message) => format!("edit:{message}"),
        }
    }

    pub(crate) fn named(name: &str) -> Option<Self> {
        if name.is_empty() {
            return Some(Self::Channel);
        }
        match name.strip_prefix("edit:") {
            Some(message) => Id::new(message).map(Self::Edit),
            None => Id::new(name).map(Self::Thread),
        }
    }
}

/// Whether someone has written something here and not sent it: a message, a reply, another text
/// for a message, or files. `own` is the person's own stream. Ask before all of it is deleted.
/// Can wait for the disk.
///
/// # Errors
///
/// The store can't be read, such as after a long time offline. Then there can be something.
pub fn has_unsent_words(store: &Store, own: &str, channels: &[Id]) -> Result<bool> {
    let files: Waiting = parsed(&store.draft(own, FILES)?.text)?;
    if !files.is_empty() {
        return Ok(true);
    }
    let mut is_damaged = false;
    for channel in channels {
        let found = written(store, channel, &BTreeSet::new())?;
        if found.words.iter().any(|one| !one.text.trim().is_empty()) {
            return Ok(true);
        }
        is_damaged |= found.is_damaged;
    }
    if is_damaged {
        return Err(Error::Damaged("draft"));
    }
    Ok(false)
}

/// The text of a draft that isn't words. An error if nobody can say what it was.
fn parsed<T: DeserializeOwned + Default>(text: &str) -> Result<T> {
    if text.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(text).map_err(|_| Error::Damaged("draft"))
}

/// What someone has written in a channel and not sent.
pub(crate) struct Written {
    pub words: Vec<Rescued>,
    /// There was more, and nobody can read it any more.
    pub is_damaged: bool,
}

/// Everything that someone has written in a channel and that isn't sent, for them to copy before it
/// goes. Without what is in `known`: whoever asks has newer words of those.
///
/// # Errors
///
/// The store can't be read now, so nobody knows whether there is something. That can be over a
/// moment later.
pub(crate) fn written(store: &Store, channel: &Id, known: &BTreeSet<Slot>) -> Result<Written> {
    let stream = stream(channel);
    let mut found = store.drafts(&stream)?;
    // Which place a text is from isn't said there.
    let mut take = |slot: &str| match store.draft(&stream, slot) {
        Ok(draft) => {
            if let Some(at) = found.texts.iter().position(|text| *text == draft.text) {
                found.texts.remove(at);
            }
            Ok(draft.text)
        }
        // It counts already.
        Err(Error::Damaged(_)) => Ok(String::new()),
        Err(error) => Err(error),
    };
    let unfinished = take(UNFINISHED)?;
    for slot in known.iter().filter(|slot| !matches!(slot, Slot::Edit(_))) {
        take(&slot.name())?;
    }
    let unfinished = parsed::<Unfinished>(&unfinished);
    let is_damaged = found.damaged || unfinished.is_err();
    let edits = unfinished.unwrap_or_default().edits.into_iter();
    let edits = edits.map(|(message, text)| Rescued {
        slot: Slot::Edit(message),
        text,
    });
    // Which reply it was isn't stored.
    let texts = found.texts.into_iter().map(|text| Rescued {
        slot: Slot::Channel,
        text,
    });
    Ok(Written {
        words: texts
            .chain(edits.filter(|edit| !known.contains(&edit.slot)))
            .collect(),
        is_damaged,
    })
}

/// Whether somebody has written what is in this draft, for an app that asks before it goes. Nothing
/// if it isn't one of a conversation.
pub fn is_written(store: &Store, stream: &str, slot: &str) -> Option<bool> {
    // If nobody can read it, there can be something.
    let has = |is_empty: Result<bool>| is_empty.map_or(true, |is_empty| !is_empty);
    if slot == FILES {
        let waiting = store.draft(stream, slot);
        let waiting = waiting.and_then(|draft| parsed::<Waiting>(&draft.text));
        return Some(has(waiting.map(|waiting| waiting.is_empty())));
    }
    if !stream.starts_with("chat:") {
        return None;
    }
    // This one names what is quoted, too, which nobody has written.
    Some(
        slot != UNFINISHED || {
            let unfinished = store.draft(stream, slot);
            let unfinished = unfinished.and_then(|draft| parsed::<Unfinished>(&draft.text));
            has(unfinished.map(|unfinished| unfinished.edits.is_empty()))
        },
    )
}

impl Shelf {
    /// The last event of the stream that is kept.
    pub fn cursor(&self, store: &Store, channel: &Id) -> Option<i64> {
        store.cursor(&stream(channel)).ok().flatten()
    }

    /// What to show before the server answers. Nothing if this device has nothing, or can't
    /// read it.
    pub fn open(&self, store: &Store, channel: &Id) -> Option<Kept> {
        let stream = stream(channel);
        let cursor = store.cursor(&stream).ok()??;
        Some((cursor, read(store, &stream, None, PAGE)?))
    }

    /// The kept page before a message.
    pub fn older(&self, store: &Store, channel: &Id, before: &Edge) -> Option<Window> {
        let edge = Record {
            key: before.id.to_string(),
            revision: 0,
            position: before.seq,
            body: vec![],
        };
        read(store, &stream(channel), Some(edge), PAGE)
    }

    /// Empty if there is none.
    ///
    /// # Errors
    ///
    /// Nobody knows whether there is one, such as after the store's lease has ended. Ask
    /// again once it can be read. After [`Error::Damaged`] it never can, and nothing is saved there
    /// until somebody has [given it up](Self::give_up).
    pub fn draft(&mut self, store: &Store, channel: &Id, slot: &Slot) -> Result<String> {
        self.text(store, channel, slot.name())
    }

    /// The edits and quotes that someone hadn't finished.
    ///
    /// # Errors
    ///
    /// The same as for [`Shelf::draft`].
    pub fn unfinished(&mut self, store: &Store, channel: &Id) -> Result<Unfinished> {
        parsed(&self.text(store, channel, UNFINISHED.to_owned())?)
    }

    /// Empties a draft that is damaged, so that something new can take its place. Tell the person:
    /// they had written something there. `slot` is nothing for [`Shelf::unfinished`].
    ///
    /// # Errors
    ///
    /// It is as it was.
    pub fn give_up(&mut self, store: &mut Store, channel: &Id, slot: Option<&Slot>) -> Result<()> {
        let name = slot.map_or_else(|| UNFINISHED.to_owned(), Slot::name);
        store.give_up_draft(&stream(channel), &name)
    }

    fn text(&mut self, store: &Store, channel: &Id, name: String) -> Result<String> {
        let found = store.draft(&stream(channel), &name);
        let key = (channel.clone(), name);
        match found {
            Ok(found) => {
                self.unread.remove(&key);
                self.drafts.insert(key, found.revision);
                Ok(found.text)
            }
            Err(error) => {
                self.unread.insert(key);
                Err(error)
            }
        }
    }

    /// The files and messages that wait, of all channels. `own` is the person's own stream.
    pub(crate) fn files(&mut self, store: &Store, own: &str) -> Result<Waiting> {
        let found = store.draft(own, FILES)?;
        self.files = found.revision;
        parsed(&found.text)
    }

    /// The same as [`Shelf::give_up`] for these.
    pub(crate) fn give_up_files(&mut self, store: &mut Store, own: &str) -> Result<()> {
        store.give_up_draft(own, FILES)
    }

    /// The channel is purged.
    pub(crate) fn forget(&mut self, channel: &Id) {
        self.drafts.retain(|(other, _), _| other != channel);
        self.unread.retain(|(other, _)| other != channel);
        self.submitted.retain(|_, (other, ..)| other != channel);
    }

    /// This message was sent from there, and waits for its files. Its draft stays as it is
    /// until [`Shelf::sent`].
    pub(crate) fn submit(&mut self, message: Id, channel: Id, slot: &Slot) {
        let (name, revision) = self.source(&channel, slot);
        self.submitted.insert(message, (channel, name, revision));
    }

    /// The message is stored elsewhere, so its draft can go, unless someone has written
    /// another one there since. Without that, a crash can leave the words twice, but never
    /// not at all.
    pub(crate) fn sent(&mut self, store: &mut Store, message: &Id) {
        let Some((channel, name, revision)) = self.submitted.remove(message) else {
            return;
        };
        let stream = stream(&channel);
        let key = (channel, name);
        if self.drafts.get(&key).copied().unwrap_or_default() != revision {
            return;
        }
        if let Ok(DraftSave::Saved(cleared)) = store.save_draft(&stream, &key.1, revision, "") {
            self.drafts.insert(key, cleared);
        }
    }

    /// The message isn't stored, so it is a draft again.
    pub(crate) fn unsubmit(&mut self, message: &Id) {
        self.submitted.remove(message);
    }

    pub(crate) fn keep_files(
        &mut self,
        store: &mut Store,
        own: &str,
        waiting: &Waiting,
    ) -> Result<()> {
        let text = if waiting.is_empty() {
            String::new()
        } else {
            serde_json::to_string(waiting).unwrap_or_default()
        };
        self.files = put(store, own, FILES, self.files, &text)?.unwrap_or(self.files);
        Ok(())
    }

    /// The draft that a message comes from, for the outbox, which clears it in the same step.
    pub(crate) fn source(&self, channel: &Id, slot: &Slot) -> (String, u64) {
        let name = slot.name();
        let revision = self.drafts.get(&(channel.clone(), name.clone()));
        (name, revision.copied().unwrap_or_default())
    }

    /// Writes something down.
    ///
    /// # Errors
    ///
    /// Without any harm for what the server has: the next start asks for it again. But of a
    /// draft and of what is unfinished there is nothing else, so keep it, and try again.
    pub fn keep(&mut self, store: &mut Store, channel: &Id, keep: &Keep) -> Result<()> {
        let stream = stream(channel);
        match keep {
            Keep::Snapshot { head, snapshot } => {
                let window = &snapshot.window;
                store.snapshot(&stream, *head, &changes(window, Floor::of(window), *head))
            }
            Keep::Event { seq, message } => {
                let changes = message.iter().map(|m| change(m, *seq)).collect();
                // After a gap, the connection brings a new snapshot by itself.
                let _ = store.apply(&stream, &[Event { seq: *seq, changes }])?;
                Ok(())
            }
            Keep::Page {
                as_of,
                before,
                window,
            } => {
                let floor = floor(store, &stream).and_then(|old| old.lowered(*before, window));
                store.history(&stream, *as_of, &changes(window, floor, *as_of))
            }
            Keep::Draft { slot, text } => self.write(store, channel, slot.name(), text),
            Keep::Unfinished(unfinished) => {
                let text = if unfinished.is_empty() {
                    String::new()
                } else {
                    serde_json::to_string(unfinished).unwrap_or_default()
                };
                self.write(store, channel, UNFINISHED.to_owned(), &text)
            }
            Keep::Purge => {
                // It is hidden at once, and the store tries again by itself to erase it.
                let _ = store.purge(&[&stream]);
                self.forget(channel);
                Ok(())
            }
        }
    }

    fn write(&mut self, store: &mut Store, channel: &Id, name: String, text: &str) -> Result<()> {
        let stream = stream(channel);
        let key = (channel.clone(), name);
        if self.unread.contains(&key) {
            let there = store.draft(&stream, &key.1)?;
            if !there.text.is_empty() && there.text != text {
                // The disk answers again. Whoever asked reads this first, and joins both.
                return Err(Error::Storage("older words are there".into()));
            }
        }
        let base = self.drafts.get(&key).copied().unwrap_or_default();
        if let Some(revision) = put(store, &stream, &key.1, base, text)? {
            self.drafts.insert(key, revision);
        }
        Ok(())
    }
}

/// Saves a draft over the one with this revision, and says which it has then.
fn put(store: &mut Store, stream: &str, name: &str, base: u64, text: &str) -> Result<Option<u64>> {
    let mut saved = store.save_draft(stream, name, base, text)?;
    if let DraftSave::Conflict(other) = saved {
        // Something else saved this place first. What is being typed wins.
        saved = store.save_draft(stream, name, other.revision, text)?;
    }
    Ok(match saved {
        DraftSave::Saved(revision) => Some(revision),
        DraftSave::Conflict(_) => None,
    })
}

fn searched(message: &Message) -> Option<SearchText> {
    Some(SearchText {
        text: searchable(message)?.to_owned(),
        order: message.at,
        thread: message.thread.as_ref().map(ToString::to_string),
    })
}

fn change(message: &Message, revision: i64) -> Change {
    let collection = Collection::MESSAGES;
    if message.deleted_at.is_some() && message.replies.is_none() {
        return Change::Delete {
            collection,
            key: message.id.to_string(),
            revision,
        };
    }
    let mut kept = message.clone();
    if let Some(quote) = &mut kept.reply_to {
        // The quoted message can be deleted without an event about this one, so its words
        // must not stay in here.
        quote.excerpt = None;
    }
    Change::Put {
        collection,
        record: Record {
            key: message.id.to_string(),
            revision,
            position: message.seq,
            body: serde_json::to_vec(&kept).unwrap_or_default(),
        },
        search: searched(message),
    }
}

/// Each floor has a key of its own. The lowest one counts.
fn put_floor(floor: Floor, revision: i64) -> Change {
    Change::Put {
        collection: FLOOR,
        record: Record {
            key: floor.at.to_string(),
            revision,
            position: floor.at,
            body: vec![u8::from(floor.whole)],
        },
        search: None,
    }
}

fn floor(store: &Store, stream: &str) -> Option<Floor> {
    let lowest = store
        .records(stream, FLOOR, aulora_storage::Edge::Oldest, 1)
        .ok()?;
    let lowest = lowest.first()?;
    Some(Floor {
        at: lowest.position,
        whole: lowest.body.first() == Some(&1),
    })
}

/// The messages of a window, and where complete history begins with them, if that changes.
fn changes(window: &Window, floor: Option<Floor>, revision: i64) -> Vec<Change> {
    let messages = window.messages.iter().map(|m| change(m, revision));
    let floor = floor.map(|floor| put_floor(floor, revision));
    messages.chain(floor).collect()
}

/// Up to `limit` messages outside of threads, before `end` or up to the newest. Nothing if
/// there are none.
fn read(store: &Store, stream: &str, mut end: Option<Record>, limit: usize) -> Option<Window> {
    use aulora_storage::Edge;

    let floor = floor(store, stream)?;
    let mut found: Vec<Message> = vec![];
    let mut start = false;
    while found.len() < limit && !start {
        let edge = end.as_ref().map_or(Edge::Newest, Edge::Before);
        let page = store
            .records(stream, Collection::MESSAGES, edge, PAGE)
            .ok()?;
        start = page.len() < PAGE || page[0].position <= floor.at;
        for record in page.iter().rev().filter(|r| r.position >= floor.at) {
            let message: Option<Message> = serde_json::from_slice(&record.body).ok();
            found.extend(message.filter(|m| m.thread.is_none()));
        }
        end = page.into_iter().next().or(end);
    }
    found.truncate(limit);
    found.reverse();
    for message in &mut found {
        if let Some(quote) = &message.reply_to {
            let quoted = store
                .record(stream, Collection::MESSAGES, quote.id.as_str())
                .ok()
                .flatten()
                .and_then(|r| serde_json::from_slice::<Message>(&r.body).ok());
            let quote = quoted.map_or_else(|| unknown(quote), |m| quote_of(&m));
            message.reply_to = Some(quote);
        }
    }
    let first = found.first()?.seq;
    let whole = floor.whole && first <= floor.at;
    Some(Window {
        messages: found,
        older: !whole,
        newer: false,
    })
}

/// A quote whose message isn't here. An empty excerpt means "ask for it".
fn unknown(quote: &Quote) -> Quote {
    Quote {
        excerpt: Some(String::new()),
        ..quote.clone()
    }
}

/// The quotes that [`read`] couldn't fill in.
pub(crate) fn missing_quotes(messages: &[Message]) -> Vec<Id> {
    let mut missing: Vec<Id> = messages
        .iter()
        .filter_map(|m| m.reply_to.as_ref())
        .filter(|q| q.excerpt.as_deref() == Some(""))
        .map(|q| q.id.clone())
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// A message for the index only.
pub(crate) fn document(message: &Message, revision: i64) -> Document {
    Document {
        id: message.id.to_string(),
        revision,
        text: searched(message),
    }
}
