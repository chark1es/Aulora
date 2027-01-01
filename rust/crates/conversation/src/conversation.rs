use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Code, Failure, Id, Query,
    access::{Cursor, Readers},
    chat::{
        Anchor, ChannelSnapshot, Correct, Delete, FollowThread, GetThread, History, Locate,
        MAX_MESSAGES, MarkRead, Message, MessagesById, Pin, Pins, Quote, React, ReadMark,
        SeeThread, SendMessage, Typing, Typist, UnreadCounts, Window,
    },
};
use aulora_api_client::{Link, News};
use aulora_client_chat::{
    Announcer, Names, Pinned, Typists, Unsent,
    mentions::READERS_STAY,
    merge::both,
    text::{Unsendable, check},
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    Act, Now, Out, Place, Question, Rescued, Slot, Want,
    line::{Change, Line, Page},
    shelf::{Edge, Keep, Unfinished, missing_quotes},
};

/// Reading for this long counts. Scrolling past doesn't.
const READING: u64 = 500;
/// A little later than the moment itself, so that it is over then.
const AFTER: u64 = 50;

/// The replies to one message.
pub struct Thread {
    pub line: Line,
    /// What the thread is about, once it is known.
    pub root: Option<Message>,
    /// Whether it is in the reader's list of threads.
    pub following: bool,
    /// Why it can't be shown.
    pub problem: Option<String>,
    /// An event brought the first message, which is as new as any answer or newer.
    heard: bool,
    /// The same for whether it is followed: what was heard of that since the question.
    followed: Option<bool>,
    seen: i64,
}

/// What a question was for.
enum Purpose {
    /// A page that joins what is there. The device keeps an older one of the channel.
    Page(Place, Option<Older>),
    /// Messages that take the place of all others.
    Jump(Place, Anchor),
    /// A thread, and the reply that a link leads to.
    Thread(Id, Option<Target>),
    Locate(Id),
    /// Where a reply is, for a thread that is open already.
    Reply,
    /// With the messages that events have brought since. Those are newer.
    Quotes(BTreeSet<Id>),
    /// The messages that drafts from before a restart reply to.
    Quoted,
    /// What a message says that had another text than this one was for, and why the server refused.
    Theirs(Correct, String),
    LeftOff,
    Readers,
    /// Whether it begins the list anew.
    Pins(bool),
}

/// A reply that a link leads to: which one, and its seq.
type Target = (Id, i64);

/// What another text for a message goes over.
#[derive(Default)]
struct Base {
    /// The [`Message::revision`] that the person saw last.
    seen: i64,
    /// What left for the server from here. If the message says that, nobody else changed it.
    sent: BTreeSet<String>,
}

/// An older page that the device keeps.
struct Older {
    /// How far the stream was. The page is at least as new.
    as_of: Option<i64>,
    /// The seq of the message that it has to join.
    before: i64,
}

/// A view, and how long it has shown what it shows.
struct View {
    place: Place,
    /// The last message that is in view with its end.
    last: Option<i64>,
    since: u64,
    counted: bool,
}

/// One channel or conversation of one account. All views of it share this.
pub struct Conversation {
    channel: Id,
    me: Id,
    main: Line,
    /// The device has said what it kept.
    looked: bool,
    threads: BTreeMap<Id, Thread>,
    pinned: Pinned,
    /// Up to where this account has read. Nothing until that is known: messages of this
    /// device can be on screen before the server says it.
    read: Option<i64>,
    /// The furthest that the server has said of another device, also before that.
    elsewhere: i64,
    /// The last event of the stream that is in here.
    cursor: Option<i64>,
    /// The stream has caught up. What came before that was missed, and didn't arrive while
    /// someone was reading.
    caught_up: bool,
    /// The message to go to once everything is here, and its thread if it is a reply in one that is
    /// open. A snapshot would replace it.
    target: Option<(Option<Id>, Id)>,
    delayed: bool,
    closed: bool,
    /// The server was asked whether that is still so.
    asks_again: bool,
    /// What the views showed beside the messages when it was closed: threads, and the pins.
    /// They show it again if access comes back.
    left_threads: BTreeSet<Id>,
    left_pins: bool,
    /// The places whose words the person got back then. What the store has of them is older.
    left_slots: BTreeSet<Slot>,
    typists: Typists,
    views: BTreeMap<u32, View>,
    asks: BTreeMap<u64, Purpose>,
    acts: BTreeMap<u64, Act>,
    last: u64,
    drafts: BTreeMap<Slot, String>,
    /// Of the drafts that are edits.
    bases: BTreeMap<Id, Base>,
    /// The slots whose earlier draft was asked for, and those where the store has answered.
    asked: BTreeSet<Slot>,
    answered: BTreeSet<Slot>,
    /// Text that goes behind an earlier draft, until that is here.
    waiting: BTreeMap<Slot, String>,
    quoting: BTreeMap<Slot, Message>,
    /// The same from before a restart, until the messages themselves are here.
    awaited: BTreeMap<Slot, Id>,
    /// Where files are attached. Then no words are needed.
    attached: BTreeSet<Slot>,
    announcers: BTreeMap<Slot, Announcer>,
    /// On their way into the store, with what to give back if that fails.
    saving: BTreeMap<Id, (Slot, String, Option<Message>)>,
    unsent: Vec<Unsent>,
    /// Who can read this, for the names to choose from.
    readers: Option<Vec<Id>>,
    /// When that was asked for last, in ticks. Nothing after a failure or a break.
    readers_at: Option<u64>,
}

fn parse<Q: Query>(answer: &str) -> Option<Q::Output> {
    serde_json::from_str(answer).ok()
}

fn take<T: DeserializeOwned>(data: &Value) -> Option<T> {
    T::deserialize(data).ok()
}

/// Text on lines of its own below what is there.
pub(crate) fn below(above: &str, text: &str) -> String {
    if above.is_empty() {
        text.to_owned()
    } else {
        format!("{above}\n{text}")
    }
}

/// An answer that nobody here can read is as good as none.
fn unreadable() -> Failure {
    Failure {
        code: aulora_api::Code::Unavailable,
        message: "This app is too old to read the server’s answer.".into(),
        retry_after_ms: None,
    }
}

/// Somebody else changed the message that this person is changing.
fn changed(says: &str) -> String {
    let mut words: String = says.chars().take(Quote::EXCERPT).collect();
    if words.len() < says.len() {
        words.push('…');
    }
    let now = if words.is_empty() {
        "It has no text any more.".to_owned()
    } else {
        format!("It says now: “{words}”.")
    };
    format!(
        "This message was changed somewhere else meanwhile. {now} What you wrote is kept. Save it \
         again to replace that."
    )
}

fn nothing() -> Window {
    Window {
        messages: vec![],
        older: false,
        newer: false,
    }
}

impl Conversation {
    /// `me` is whose account it is.
    pub fn new(channel: Id, me: Id) -> (Self, Out) {
        let this = Self {
            channel,
            me,
            main: Line::default(),
            looked: false,
            threads: BTreeMap::new(),
            pinned: Pinned::default(),
            read: None,
            elsewhere: 0,
            cursor: None,
            caught_up: false,
            target: None,
            delayed: false,
            closed: false,
            asks_again: false,
            left_threads: BTreeSet::new(),
            left_pins: false,
            left_slots: BTreeSet::new(),
            typists: Typists::default(),
            views: BTreeMap::new(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
            last: 0,
            drafts: BTreeMap::new(),
            bases: BTreeMap::new(),
            asked: BTreeSet::from([Slot::Channel]),
            answered: BTreeSet::new(),
            waiting: BTreeMap::new(),
            quoting: BTreeMap::new(),
            awaited: BTreeMap::new(),
            attached: BTreeSet::new(),
            announcers: BTreeMap::new(),
            saving: BTreeMap::new(),
            unsent: vec![],
            readers: None,
            readers_at: None,
        };
        let out = Out {
            wants: vec![Want::Draft(Slot::Channel), Want::Open, Want::Unfinished],
            ..Out::default()
        };
        (this, out)
    }

    pub fn channel(&self) -> &Id {
        &self.channel
    }

    pub fn stream(&self) -> String {
        format!("chat:{}", self.channel)
    }

    pub fn messages(&self) -> &Line {
        &self.main
    }

    /// The device has looked and kept nothing of it, and the server hasn't said anything yet. So
    /// it needs a connection. It asks by itself as soon as there is one.
    pub fn is_missing(&self) -> bool {
        self.looked && !self.closed && !self.main.is_loaded()
    }

    pub fn thread(&self, root: &Id) -> Option<&Thread> {
        self.threads.get(root)
    }

    fn line(&self, place: &Place) -> Option<&Line> {
        match place {
            Place::Channel => Some(&self.main),
            Place::Thread(root) => self.threads.get(root).map(|thread| &thread.line),
        }
    }

    fn line_mut(&mut self, place: &Place) -> Option<&mut Line> {
        match place {
            Place::Channel => Some(&mut self.main),
            Place::Thread(root) => self.threads.get_mut(root).map(|thread| &mut thread.line),
        }
    }

    pub fn pinned(&self) -> &Pinned {
        &self.pinned
    }

    /// Whether an answer to [`Conversation::ask_readers`] is on its way.
    pub fn awaits_readers(&self) -> bool {
        let mut asks = self.asks.values();
        asks.any(|purpose| matches!(purpose, Purpose::Readers))
    }

    /// Everyone who can read this, once [`Conversation::ask_readers`] has the answer. The last
    /// one stays while another is on its way.
    pub fn readers(&self) -> Option<&[Id]> {
        self.readers.as_deref()
    }

    /// The server can't serve this now, so newer messages may exist. Nothing is lost.
    pub fn is_delayed(&self) -> bool {
        self.delayed
    }

    /// Access has ended, and nothing is left here. It is over once the server sends a snapshot
    /// again: see [`Talks`](crate::Talks), which asks for one.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn typing(&self, place: &Place, now: Now) -> Vec<Id> {
        let thread = match place {
            Place::Channel => None,
            Place::Thread(root) => Some(root),
        };
        self.typists.now(thread, now.server)
    }

    /// What someone is writing there.
    pub fn draft(&self, slot: &Slot) -> &str {
        self.drafts.get(slot).map_or("", String::as_str)
    }

    /// Everything that someone has written here and not sent.
    pub(crate) fn written(&self) -> impl Iterator<Item = &str> {
        let texts = self.drafts.values().map(String::as_str);
        texts.filter(|text| !text.trim().is_empty())
    }

    /// The places of which this has everything that was written there.
    pub(crate) fn known_slots(&self) -> BTreeSet<Slot> {
        // One that the store hasn't said yet can be another than what was typed since.
        let edits = self.edits().cloned().map(Slot::Edit);
        self.answered.iter().cloned().chain(edits).collect()
    }

    /// The same of a closed conversation: the person has it.
    pub(crate) fn left_slots(&self) -> &BTreeSet<Slot> {
        &self.left_slots
    }

    /// Whether something is written there, or was. Before the store has answered nobody knows.
    pub(crate) fn has_draft(&self, slot: &Slot) -> bool {
        // Also once the store has answered that there is none.
        self.drafts.contains_key(slot) || self.answered.contains(slot)
    }

    /// The messages that are being changed. After a restart too, so open their editors again.
    pub fn edits(&self) -> impl Iterator<Item = &Id> {
        self.drafts.keys().filter_map(|slot| match slot {
            Slot::Edit(message) => Some(message),
            _ => None,
        })
    }

    /// Whether the next message replies to one that isn't here yet. It does so all the same.
    pub fn awaits_quote(&self, slot: &Slot) -> bool {
        self.awaited.contains_key(slot)
    }

    /// The message that the next one replies to.
    pub fn quoted(&self, slot: &Slot) -> Option<&Message> {
        self.quoting.get(slot)
    }

    /// What the server hasn't confirmed yet, in the order of sending.
    pub fn unsent(&self, place: &Place) -> impl Iterator<Item = &Unsent> {
        let thread = match place {
            Place::Channel => None,
            Place::Thread(root) => Some(root.clone()),
        };
        self.unsent
            .iter()
            .filter(move |unsent| unsent.message.thread == thread)
    }

    // What this device keeps.

    /// What [`Want::Open`] found: messages that can be shown at once, and the last event
    /// that they know.
    pub fn opened(&mut self, kept: Option<(i64, Window)>, now: Now) -> Out {
        let mut out = Out::default();
        self.looked = true;
        // Access can be gone by now, and the server's own list can't come before `Follow`.
        if !self.closed {
            if let Some((cursor, window)) = kept {
                self.cursor = Some(cursor);
                self.replace(&Place::Channel, window, &mut out);
            }
            out.wants.push(Want::Follow(self.cursor));
        }
        self.finish(out, now)
    }

    /// The answer to [`Want::Draft`], also if there is none.
    pub fn found_draft(&mut self, slot: Slot, text: String, now: Now) -> Out {
        if self.closed {
            return self.finish(Out::default(), now);
        }
        let mut out = Out::default();
        // Once it is known what was there, whatever is written takes that into account.
        if self.answered.insert(slot.clone()) {
            match self.drafts.get(&slot) {
                None if text.is_empty() => {}
                None => drop(self.drafts.insert(slot.clone(), text)),
                Some(typed) => {
                    // Somebody was quicker than the store, or it couldn't be read for a while.
                    let whole = both("", typed, &text);
                    out.wants.push(Want::Keep(Keep::Draft {
                        slot: slot.clone(),
                        text: whole.clone(),
                    }));
                    self.drafts.insert(slot.clone(), whole);
                }
            }
        }
        match self.waiting.remove(&slot) {
            Some(added) => {
                let more = self.add_text(slot, added, now);
                out.wants.extend(more.wants);
                out.rows.extend(more.rows);
                self.finish(out, now)
            }
            None => self.finish(out, now),
        }
    }

    /// What someone was in the middle of when the app ended.
    pub fn found_unfinished(&mut self, found: &Unfinished, now: Now) -> Out {
        let mut out = Out::default();
        if !self.closed {
            // What was begun meanwhile was written down without knowing of these.
            let has_begun = self.has_begun();
            for (message, text) in &found.edits {
                let base = self.body(message).unwrap_or_default();
                let slot = Slot::Edit(message.clone());
                let begun = self.drafts.get(&slot);
                let whole = begun.map_or_else(|| text.clone(), |now| both(&base, now, text));
                // Parts of it can be as old as what was kept.
                let seen = found.seen(message);
                let begun = begun.and_then(|_| self.bases.remove(message));
                let mut base = begun.unwrap_or_else(|| Base {
                    seen,
                    ..Base::default()
                });
                base.seen = base.seen.min(seen);
                self.bases.insert(message.clone(), base);
                self.drafts.insert(slot, whole);
            }
            for (slot, id) in found.quotes() {
                // What someone has chosen since is newer.
                if !self.quoting.contains_key(&slot) {
                    self.awaited.insert(slot, id);
                }
            }
            if has_begun {
                self.keep_unfinished(&mut out);
            }
            self.drop_deleted(None, &mut out);
            self.find_awaited(&mut out);
        }
        self.finish(out, now)
    }

    /// Whether an edit is open, or a draft replies to a message.
    pub(crate) fn has_begun(&self) -> bool {
        self.edits().next().is_some() || !self.quoting.is_empty()
    }

    /// What a message says that is here and isn't deleted.
    fn body(&self, message: &Id) -> Option<String> {
        self.text(message).map(|(_, body)| body)
    }

    /// The same with its [`Message::revision`]. A reply can be in two lists.
    fn text(&self, message: &Id) -> Option<(i64, String)> {
        let lines = std::iter::once(&self.main).chain(self.threads.values().map(|t| &t.line));
        let found = lines.filter_map(|line| Some(line.row(line.position(message)?)?.message));
        let found = found.max_by_key(|found| (found.deleted_at.is_some(), found.revision()))?;
        let body = found.body.as_ref().filter(|_| found.deleted_at.is_none())?;
        Some((found.revision(), body.clone()))
    }

    /// Looks here for the messages that drafts reply to, and asks the server for the others
    /// once the stream has caught up.
    fn find_awaited(&mut self, out: &mut Out) {
        let lines = || std::iter::once(&self.main).chain(self.threads.values().map(|t| &t.line));
        let here =
            |id: &Id| lines().find_map(|line| Some(line.row(line.position(id)?)?.message.clone()));
        let found: Vec<(Slot, Message)> = self
            .awaited
            .iter()
            .filter_map(|(slot, id)| Some((slot.clone(), here(id)?)))
            .collect();
        for (slot, message) in found {
            self.awaited.remove(&slot);
            if message.deleted_at.is_none() {
                self.quoting.insert(slot, message);
            }
        }
        let mut asks = self.asks.values();
        let asked = asks.any(|purpose| matches!(purpose, Purpose::Quoted));
        if self.caught_up && !asked && !self.awaited.is_empty() {
            let messages = self.awaited.values().take(MAX_MESSAGES).cloned().collect();
            let question = Question::MessagesById(MessagesById { messages });
            self.ask(Purpose::Quoted, question, out);
        }
    }

    /// An edit or a quote of a message that is deleted leads nowhere. What was written goes
    /// back to the person.
    /// `deleted` is one that need not be loaded.
    fn drop_deleted(&mut self, deleted: Option<&Id>, out: &mut Out) {
        self.awaited.retain(|_, id| deleted != Some(&*id));
        let gone = |id: &Id| {
            if deleted == Some(id) {
                return true;
            }
            let at = |line: &Line| Some(line.row(line.position(id)?)?.message.deleted_at.is_some());
            let mut lines =
                std::iter::once(&self.main).chain(self.threads.values().map(|t| &t.line));
            lines.any(|line| at(line) == Some(true))
        };
        let edits: Vec<Slot> = self
            .edits()
            .filter(|id| gone(id))
            .cloned()
            .map(Slot::Edit)
            .collect();
        let quotes: Vec<Slot> = self
            .quoting
            .iter()
            .filter(|(_, message)| gone(&message.id))
            .map(|(slot, _)| slot.clone())
            .collect();
        if edits.is_empty() && quotes.is_empty() {
            return;
        }
        for slot in quotes {
            self.quoting.remove(&slot);
        }
        let mut rescued = vec![];
        for slot in edits {
            if let Some(text) = self.drafts.remove(&slot).filter(|text| !text.is_empty()) {
                rescued.push(Rescued { slot, text });
            }
        }
        if !rescued.is_empty() {
            out.wants.push(Want::Rescue(rescued));
        }
        self.keep_unfinished(out);
    }

    fn keep_unfinished(&self, out: &mut Out) {
        let edits = self.drafts.iter().filter_map(|(slot, text)| match slot {
            Slot::Edit(message) => Some((message.clone(), text.clone())),
            _ => None,
        });
        let quoting = self.quoting.iter().map(|(slot, one)| (slot, &one.id));
        let quotes = quoting
            .chain(self.awaited.iter())
            .map(|(slot, id)| (slot.clone(), id.clone()));
        let seen = self.bases.iter().map(|(id, base)| (id.clone(), base.seen));
        let is_open = |id: &Id| self.drafts.contains_key(&Slot::Edit(id.clone()));
        let seen = seen.filter(|(id, seen)| *seen > 0 && is_open(id));
        let unfinished = Unfinished::new(edits.collect(), quotes).over(seen.collect());
        out.wants.push(Want::Keep(Keep::Unfinished(unfinished)));
    }

    /// What [`Want::Older`] found, or nothing. Then the server is asked.
    pub fn found_older(&mut self, ask: u64, found: Option<Window>, now: Now) -> Out {
        let mut out = Out::default();
        let Some(Purpose::Page(Place::Channel, Some(Older { before, .. }))) = self.asks.get(&ask)
        else {
            return self.finish(out, now);
        };
        if let Some(window) = found {
            self.asks.remove(&ask);
            self.fill_quotes(&window, &mut out);
            let changes = self.main.end(ask, Some(window), &self.me);
            self.rows(&Place::Channel, changes, &mut out);
        } else {
            let from = Anchor::Before(*before);
            let question = self.window(&Place::Channel, from);
            out.wants.push(Want::Ask { ask, question });
        }
        self.finish(out, now)
    }

    // What the connection says.

    pub fn hear(&mut self, news: &News, now: Now) -> Out {
        let mut out = Out::default();
        let own = self.stream();
        let was_closed = self.closed;
        if was_closed {
            match news {
                // Nobody gets one without the right to read here.
                News::Snapshot { stream, .. } if *stream == own && self.asks_again => {}
                News::Closed { stream, .. } if *stream == own => {
                    self.asks_again = false;
                    return out;
                }
                _ => return out,
            }
            self.begin_again(now);
        }
        match news {
            // What comes after a break was missed.
            News::Link(link) if *link != Link::Online => {
                self.caught_up = false;
                self.readers_at = None;
            }
            News::Snapshot { stream, head, data } if *stream == own => {
                if let Some(found) = take::<ChannelSnapshot>(data) {
                    self.snapshot(*head, found, &mut out);
                }
            }
            News::Event {
                stream,
                seq,
                kind,
                data,
            } if *stream == own => {
                // It can be sent again for another view of the stream.
                if self.cursor.is_none_or(|cursor| cursor < *seq) {
                    self.cursor = Some(*seq);
                    let data = data.as_ref().filter(|_| kind == "message");
                    let message = data.and_then(take::<Message>);
                    out.wants.push(Want::Keep(Keep::Event {
                        seq: *seq,
                        message: message.clone().map(Box::new),
                    }));
                    if let Some(message) = message {
                        self.receive(message, &mut out);
                    }
                }
            }
            News::Signal { stream, kind, data } if *stream == own && kind == "typing" => {
                if let Some(typist) = take::<Typist>(data) {
                    self.typists.received(typist, now.server);
                }
            }
            News::Delayed { stream, .. } if *stream == own => {
                self.delayed = true;
                self.caught_up = false;
            }
            News::Ready { stream } if *stream == own => {
                self.caught_up = true;
                self.delayed = false;
                self.find_awaited(&mut out);
                self.ask_threads_again(&mut out);
                match self.target.take() {
                    Some((Some(root), message)) => self.seek_reply(root, message, &mut out),
                    Some((None, message)) => self.seek(message, &mut out),
                    None => {}
                }
                // It says so only in a snapshot, and not when it goes on from an event.
                if self.read.is_none() {
                    self.ask_left_off(&mut out);
                }
            }
            News::Closed { stream, .. } if *stream == own => self.close(&mut out),
            News::Event {
                stream,
                kind,
                data: Some(data),
                ..
            } if kind == "read" && self.is_mine(stream) => {
                if let Some(mark) = take::<ReadMark>(data).filter(|mark| mark.id == self.channel) {
                    self.read_elsewhere(mark.seq);
                }
            }
            // Such an event can be missing.
            News::Snapshot { stream, .. } if self.is_mine(stream) && self.read.is_some() => {
                self.ask_left_off(&mut out);
            }
            _ => {}
        }
        if was_closed {
            self.go_on_again(&mut out);
        }
        self.finish(out, now)
    }

    /// Asks for a snapshot, if this is closed. It stays closed until that comes.
    pub(crate) fn ask_again(&mut self) -> Out {
        let mut out = Out::default();
        if self.closed {
            self.asks_again = true;
            out.wants.push(Want::Follow(None));
        }
        out
    }

    /// Access is back. Everything is as with a conversation that nobody has opened yet, except
    /// for what the views show.
    fn begin_again(&mut self, now: Now) {
        (self.closed, self.asks_again) = (false, false);
        self.delayed = false;
        self.caught_up = false;
        self.main.forget();
        (self.read, self.cursor, self.target) = (None, None, None);
        self.readers_at = None;
        self.asked = BTreeSet::from([Slot::Channel]);
        self.answered.clear();
        self.attached.clear();
        for view in self.views.values_mut() {
            view.since = now.ticks;
            view.counted = false;
        }
    }

    /// After the snapshot.
    fn go_on_again(&mut self, out: &mut Out) {
        out.wants.push(Want::Draft(Slot::Channel));
        for root in std::mem::take(&mut self.left_threads) {
            self.open_at(root, None, out);
        }
        if std::mem::take(&mut self.left_pins) {
            self.ask_pins(None, out);
        }
    }

    /// Whether this is the stream of the account itself.
    fn is_mine(&self, stream: &str) -> bool {
        stream.strip_prefix("user:") == Some(self.me.as_str())
    }

    fn ask_left_off(&mut self, out: &mut Out) {
        let channels = vec![self.channel.clone()];
        let question = Question::UnreadCounts(UnreadCounts { channels });
        self.ask(Purpose::LeftOff, question, out);
    }

    fn snapshot(&mut self, head: i64, found: ChannelSnapshot, out: &mut Out) {
        self.cursor = Some(head);
        out.wants.push(Want::Keep(Keep::Snapshot {
            head,
            snapshot: found.clone(),
        }));
        let known = self.read.is_some() && self.main.is_loaded();
        // What was read here can be on its way to the server.
        let read = found.read.max(self.elsewhere).max(self.read.unwrap_or(0));
        self.read = Some(read);
        if !known {
            self.main.mark = Some(read);
        }
        // What is on its way was read before this, and nothing says what came in between.
        self.asks
            .retain(|_, purpose| !matches!(purpose, Purpose::Quotes(_) | Purpose::Quoted));
        let awaited = self.main.awaited();
        let awaited = awaited.and_then(|ask| self.asks.remove(&ask));
        if let Some(Purpose::Locate(message)) = awaited {
            self.target.get_or_insert((None, message));
        }
        self.replace(&Place::Channel, found.window, out);
        // Events of the threads can be missing too.
        for root in self.threads.keys().cloned().collect::<Vec<_>>() {
            self.load_thread(root, None, out);
        }
        if self.shows_pins() {
            self.ask_pins(None, out);
        }
    }

    fn receive(&mut self, message: Message, out: &mut Out) {
        let looking = self.caught_up && self.is_seen(&Place::Channel);
        let last = self.main.last().map_or(i64::MIN, |last| last.seq);
        let all_read = self.read.is_some_and(|read| last <= read);
        if self.main.is_next(&message) && all_read && looking {
            // The line shows where someone left off, not where they are.
            let changes = self.main.set_mark(Some(message.seq), &self.me);
            self.rows(&Place::Channel, changes, out);
        }
        for purpose in self.asks.values_mut() {
            if let Purpose::Quotes(heard) = purpose {
                heard.insert(message.id.clone());
            }
        }
        let (new, changes) = self.main.receive(&message, &self.me);
        self.rows(&Place::Channel, changes, out);
        let mut is_heard = new && looking;
        for (root, thread) in &mut self.threads {
            let (is_next, changes) = thread.line.receive(&message, &self.me);
            // Whoever replies, or is named in a reply, follows it from then on. The server does
            // that by itself, also if they had left it.
            if is_next && (message.author == self.me || message.mentions_me) {
                (thread.following, thread.followed) = (true, Some(true));
            }
            let place = Place::Thread(root.clone());
            let is_seen = self.views.values().any(|view| view.place == place);
            is_heard |= is_next && self.caught_up && is_seen;
            out.rows
                .extend(changes.into_iter().map(|one| (place.clone(), one)));
            if *root == message.id {
                thread.root = Some(message.clone());
                thread.heard = true;
            }
        }
        for quoted in self.quoting.values_mut() {
            if quoted.id == message.id {
                quoted.clone_from(&message);
            }
        }
        // The answer about one that was asked for can be older than this.
        let here = self.awaited.extract_if(.., |_, id| *id == message.id);
        let here: Vec<Slot> = here.map(|(slot, _)| slot).collect();
        if message.deleted_at.is_none() {
            let quotes = here.into_iter().map(|slot| (slot, message.clone()));
            self.quoting.extend(quotes);
        }
        self.pinned.receive(&message);
        self.typists.wrote(&message.author);
        if message.deleted_at.is_some() {
            self.drop_deleted(Some(&message.id), out);
        }
        if is_heard && message.author != self.me && message.system.is_none() {
            out.wants.push(Want::Speak(Box::new(message)));
        }
    }

    /// Everything goes at once: on screen, in here and on the device. Only what the person
    /// wrote is handed over.
    fn close(&mut self, out: &mut Out) {
        // A draft that the store hasn't said yet isn't among them, nor one of a closed thread.
        self.left_slots = self.known_slots();
        self.bases.clear();
        let mut rescued: Vec<Rescued> = std::mem::take(&mut self.drafts)
            .into_iter()
            .chain(std::mem::take(&mut self.waiting))
            .chain(
                std::mem::take(&mut self.saving)
                    .into_values()
                    .map(|(slot, text, _)| (slot, text)),
            )
            .filter(|(_, text)| !text.trim().is_empty())
            .map(|(slot, text)| Rescued { slot, text })
            .collect();
        let unsent = self.unsent.drain(..);
        rescued.extend(unsent.map(|unsent| Rescued::from(&unsent.message)));
        self.closed = true;
        self.replace(&Place::Channel, nothing(), out);
        for (root, mut thread) in std::mem::take(&mut self.threads) {
            let changes = thread.line.show(nothing(), &self.me);
            self.left_threads.insert(root.clone());
            self.rows(&Place::Thread(root), changes, out);
        }
        self.left_pins = self.shows_pins();
        self.pinned = Pinned::default();
        self.typists = Typists::default();
        self.readers = None;
        self.quoting.clear();
        self.awaited.clear();
        self.announcers.clear();
        self.asks.clear();
        self.acts.clear();
        // First what the person sees, and then the rest.
        if !rescued.is_empty() {
            out.wants.push(Want::Rescue(rescued));
        }
        out.wants.push(Want::Keep(Keep::Purge));
    }

    // Questions.

    fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn ask(&mut self, purpose: Purpose, question: Question, out: &mut Out) -> u64 {
        let ask = self.number();
        self.asks.insert(ask, purpose);
        out.wants.push(Want::Ask { ask, question });
        ask
    }

    /// Whether the answer still takes the place of this list.
    fn is_awaited(&self, place: &Place, ask: u64) -> bool {
        self.line(place).and_then(Line::awaited) == Some(ask)
    }

    fn window(&self, place: &Place, from: Anchor) -> Question {
        match place {
            Place::Channel => Question::History(History {
                channel: self.channel.clone(),
                from,
                limit: None,
            }),
            Place::Thread(root) => Question::GetThread(GetThread {
                thread: root.clone(),
                from,
                limit: None,
            }),
        }
    }

    /// The answer to [`Want::Ask`], or why there is none.
    pub fn answered(&mut self, ask: u64, answer: Result<String, Failure>, now: Now) -> Out {
        let mut out = Out::default();
        // Without one, it was for something that isn't here any more.
        if let Some(purpose) = self.asks.remove(&ask) {
            self.take_answer(ask, purpose, answer, &mut out);
        }
        self.finish(out, now)
    }

    fn take_answer(
        &mut self,
        ask: u64,
        purpose: Purpose,
        answer: Result<String, Failure>,
        out: &mut Out,
    ) {
        fn read<Q: Query>(answer: Result<String, Failure>) -> Result<Q::Output, Failure> {
            parse::<Q>(&answer?).ok_or_else(unreadable)
        }
        match purpose {
            Purpose::Page(place, older) => {
                let found = match &place {
                    Place::Channel => read::<History>(answer),
                    Place::Thread(_) => read::<GetThread>(answer).map(|found| found.replies),
                };
                // A failure is quiet: the view asks again when it is near the end.
                let found = found.ok();
                if let (Some(older), Some(window)) = (older, &found)
                    && let Some(as_of) = older.as_of
                {
                    out.wants.push(Want::Keep(Keep::Page {
                        as_of,
                        before: older.before,
                        window: window.clone(),
                    }));
                }
                let me = self.me.clone();
                if let Some(line) = self.line_mut(&place) {
                    let changes = line.end(ask, found, &me);
                    self.rows(&place, changes, out);
                }
            }
            Purpose::Jump(place, _) if !self.is_awaited(&place, ask) => {}
            Purpose::Jump(place, anchor) => {
                let found = match &place {
                    Place::Channel => read::<History>(answer),
                    Place::Thread(_) => read::<GetThread>(answer).map(|found| found.replies),
                };
                match found {
                    Ok(window) => {
                        self.replace(&place, window, out);
                        match (anchor, self.first_fresh(&place)) {
                            (Anchor::Around(_), Some(message)) => {
                                out.wants.push(Want::Show { place, message });
                            }
                            (Anchor::Newest, _) => out.wants.push(Want::End(place)),
                            _ => {}
                        }
                    }
                    Err(failure) => self.gave_up(&place, failure, out),
                }
            }
            Purpose::Thread(root, target) => {
                let found = read::<GetThread>(answer);
                // Someone can have gone elsewhere in it meanwhile.
                let is_awaited = self.is_awaited(&Place::Thread(root.clone()), ask);
                let Some(thread) = self.threads.get_mut(&root) else {
                    return;
                };
                match found {
                    Ok(found) => {
                        thread.following = thread.followed.unwrap_or(found.following);
                        thread.problem = None;
                        if !thread.heard {
                            thread.root = Some(found.root);
                        }
                        if !is_awaited {
                            return;
                        }
                        let place = Place::Thread(root);
                        self.replace(&place, found.replies, out);
                        let there = |id: &Id| self.line(&place)?.position(id);
                        let message = target.map(|(message, _)| message);
                        if let Some(message) = message.filter(|id| there(id).is_some()) {
                            out.wants.push(Want::Show { place, message });
                        }
                    }
                    Err(_) if !is_awaited => {}
                    Err(failure) => {
                        thread.line.gave_up();
                        // What is here stays, and is only not the newest.
                        if thread.line.is_loaded() {
                            out.wants.push(Want::Tell(failure.message));
                        } else {
                            thread.problem = Some(failure.message);
                        }
                    }
                }
            }
            Purpose::Locate(_) if !self.is_awaited(&Place::Channel, ask) => {}
            Purpose::Locate(message) => match read::<Locate>(answer) {
                Ok(found) => {
                    let anchor = found
                        .root
                        .as_ref()
                        .map_or(&message, |root| &root.id)
                        .clone();
                    if self.main.position(&anchor).is_none() {
                        self.replace(&Place::Channel, found.window, out);
                    } else {
                        self.main.gave_up();
                    }
                    if self.main.position(&anchor).is_some() {
                        let place = Place::Channel;
                        out.wants.push(Want::Show {
                            place,
                            message: anchor,
                        });
                    }
                    if let Some(root) = found.root {
                        self.open_at(root.id, Some(found.message), out);
                    }
                }
                Err(failure) => self.gave_up(&Place::Channel, failure, out),
            },
            Purpose::Reply => match read::<Locate>(answer) {
                Ok(found) => {
                    if let Some(root) = found.root {
                        self.open_at(root.id, Some(found.message), out);
                    }
                }
                Err(failure) => out.wants.push(Want::Tell(failure.message)),
            },
            Purpose::Quotes(heard) => {
                let found = read::<MessagesById>(answer).unwrap_or_default();
                for message in found.into_iter().filter(|one| !heard.contains(&one.id)) {
                    let (_, changes) = self.main.receive(&message, &self.me);
                    self.rows(&Place::Channel, changes, out);
                }
            }
            Purpose::Theirs(edit, why) => {
                let found = read::<MessagesById>(answer).unwrap_or_default();
                let found = found.into_iter().find(|one| one.id == edit.message);
                match found {
                    Some(there) if there.deleted_at.is_none() => self.meet(edit, &there, out),
                    found => {
                        out.wants.push(Want::Tell(why));
                        if found.is_some() {
                            self.drop_deleted(Some(&edit.message), out);
                        }
                    }
                }
            }
            // Without an answer it is asked again once the stream has caught up anew.
            Purpose::Quoted => {
                if let Ok(found) = read::<MessagesById>(answer) {
                    // Whatever isn't among them can't be read any more.
                    for (slot, id) in std::mem::take(&mut self.awaited) {
                        let message = found.iter().find(|one| one.id == id);
                        if let Some(message) = message.filter(|one| one.deleted_at.is_none()) {
                            self.quoting.insert(slot, message.clone());
                        }
                    }
                    self.keep_unfinished(out);
                }
            }
            Purpose::LeftOff => {
                let found = read::<UnreadCounts>(answer).ok();
                let read = found.and_then(|found| Some(found.first()?.read));
                if self.read.is_some() {
                    self.read_elsewhere(read.unwrap_or(0));
                } else if let Some(read) = read {
                    let read = read.max(self.elsewhere);
                    self.read = Some(read);
                    let changes = self.main.set_mark(Some(read), &self.me);
                    self.rows(&Place::Channel, changes, out);
                }
            }
            Purpose::Readers => match read::<Readers>(answer) {
                Ok(found) => self.readers = Some(found),
                // What is known stays.
                Err(_) => self.readers_at = None,
            },
            Purpose::Pins(anew) => match read::<Pins>(answer) {
                Ok(page) => self.pinned.add(page, anew),
                Err(failure) => {
                    self.pinned.gave_up();
                    out.wants.push(Want::Tell(failure.message));
                }
            },
        }
    }

    fn gave_up(&mut self, place: &Place, failure: Failure, out: &mut Out) {
        if let Some(line) = self.line_mut(place) {
            line.gave_up();
        }
        out.wants.push(Want::Tell(failure.message));
    }

    fn rows(&self, place: &Place, changes: Vec<Change>, out: &mut Out) {
        out.rows
            .extend(changes.into_iter().map(|one| (place.clone(), one)));
    }

    fn replace(&mut self, place: &Place, window: Window, out: &mut Out) {
        if *place == Place::Channel {
            self.fill_quotes(&window, out);
        }
        let me = self.me.clone();
        if let Some(line) = self.line_mut(place) {
            let changes = line.show(window, &me);
            self.rows(place, changes, out);
        }
        if !self.closed {
            // Someone can have deleted a message while this was away.
            self.drop_deleted(None, out);
        }
    }

    /// Messages that this device kept can quote others that it didn't.
    fn fill_quotes(&mut self, window: &Window, out: &mut Out) {
        for some in missing_quotes(&window.messages).chunks(MAX_MESSAGES) {
            let messages = some.to_vec();
            let question = Question::MessagesById(MessagesById { messages });
            self.ask(Purpose::Quotes(BTreeSet::new()), question, out);
        }
    }

    // Places in the lists.

    /// The top of a list is near. Call it after each layout and scroll while that is so.
    pub fn near_start(&mut self, place: &Place, now: Now) -> Out {
        self.page(place, Page::Older, now)
    }

    /// The end is near, in the same way.
    pub fn near_end(&mut self, place: &Place, now: Now) -> Out {
        self.page(place, Page::Newer, now)
    }

    fn page(&mut self, place: &Place, page: Page, now: Now) -> Out {
        let mut out = Out::default();
        let ask = self.number();
        let edge = self.line_mut(place).and_then(|line| line.begin(page, ask));
        if let Some(edge) = edge {
            let older = page == Page::Older;
            let is_kept = older && *place == Place::Channel;
            let kept = is_kept.then_some(Older {
                as_of: self.cursor,
                before: edge.seq,
            });
            self.asks.insert(ask, Purpose::Page(place.clone(), kept));
            out.wants.push(if is_kept {
                let before = Edge {
                    id: edge.id,
                    seq: edge.seq,
                };
                Want::Older { ask, before }
            } else {
                let from = if older {
                    Anchor::Before(edge.seq)
                } else {
                    Anchor::After(edge.seq)
                };
                let question = self.window(place, from);
                Want::Ask { ask, question }
            });
        }
        self.finish(out, now)
    }

    /// Goes to where a list ends now, and loads that if it isn't here.
    pub fn newest(&mut self, place: &Place, now: Now) -> Out {
        let mut out = Out::default();
        if self.line(place).is_some_and(Line::has_newer) {
            self.jump(place, Anchor::Newest, &mut out);
        } else {
            out.wants.push(Want::End(place.clone()));
        }
        self.finish(out, now)
    }

    /// Goes to where the unread messages begin.
    pub fn first_unread(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        match self.first_fresh(&Place::Channel) {
            Some(message) if !self.main.unread_before() => {
                let place = Place::Channel;
                out.wants.push(Want::Show { place, message });
            }
            _ => {
                let mark = self.main.mark.unwrap_or(0);
                self.jump(&Place::Channel, Anchor::Around(mark), &mut out);
            }
        }
        self.finish(out, now)
    }

    fn first_fresh(&self, place: &Place) -> Option<Id> {
        let line = self.line(place)?;
        let mut rows = (0..line.len()).filter_map(|at| line.row(at));
        Some(rows.find(|row| row.fresh)?.message.id.clone())
    }

    fn jump(&mut self, place: &Place, anchor: Anchor, out: &mut Out) {
        if self.closed {
            return;
        }
        if self.line(place).is_none() {
            return;
        }
        let question = self.window(place, anchor);
        let ask = self.ask(Purpose::Jump(place.clone(), anchor), question, out);
        if let Some(line) = self.line_mut(place) {
            line.expect(ask);
        }
    }

    /// Shows a message with what surrounds it, or the thread that it is in: for a link, a
    /// pin, or a result of the search.
    pub fn go_to(&mut self, message: Id, now: Now) -> Out {
        let mut out = Out::default();
        if self.caught_up || self.main.position(&message).is_some() {
            self.seek(message.clone(), &mut out);
        }
        self.target = (!self.caught_up && !self.closed).then_some((None, message));
        self.finish(out, now)
    }

    /// Shows a reply with what surrounds it, in a thread that a view has open already. Nothing else
    /// moves. If the reply can't be found, the thread stays as it is.
    pub fn go_to_reply(&mut self, root: Id, message: Id, now: Now) -> Out {
        let mut out = Out::default();
        if self.caught_up || self.has_reply(&root, &message) {
            self.seek_reply(root.clone(), message.clone(), &mut out);
        }
        let waits = !self.caught_up && !self.closed;
        self.target = waits.then_some((Some(root), message));
        self.finish(out, now)
    }

    fn has_reply(&self, root: &Id, message: &Id) -> bool {
        let thread = self.threads.get(root);
        thread.is_some_and(|thread| thread.line.position(message).is_some())
    }

    fn seek_reply(&mut self, root: Id, message: Id, out: &mut Out) {
        if self.has_reply(&root, &message) {
            let place = Place::Thread(root);
            out.wants.push(Want::Show { place, message });
        } else if !self.closed {
            // Only the server knows how far up it is. Whoever chose another one before wants this.
            self.asks
                .retain(|_, purpose| !matches!(purpose, Purpose::Reply));
            let question = Question::Locate(Locate { message });
            self.ask(Purpose::Reply, question, out);
        }
    }

    fn seek(&mut self, message: Id, out: &mut Out) {
        if self.main.position(&message).is_some() {
            let place = Place::Channel;
            out.wants.push(Want::Show { place, message });
        } else if !self.closed {
            let question = Question::Locate(Locate {
                message: message.clone(),
            });
            let ask = self.ask(Purpose::Locate(message), question, out);
            self.main.expect(ask);
        }
    }

    // Threads.

    pub fn open_thread(&mut self, root: Id, now: Now) -> Out {
        let mut out = Out::default();
        self.open_at(root, None, &mut out);
        self.finish(out, now)
    }

    fn open_at(&mut self, root: Id, target: Option<Message>, out: &mut Out) {
        if self.closed {
            self.left_threads.insert(root);
            return;
        }
        if !self.threads.contains_key(&root) {
            let known = self.main.position(&root).and_then(|at| self.main.row(at));
            let thread = Thread {
                line: Line::of_thread(root.clone()),
                root: known.map(|row| row.message.clone()),
                following: false,
                problem: None,
                heard: false,
                followed: None,
                seen: 0,
            };
            self.threads.insert(root.clone(), thread);
            let slot = Slot::Thread(root.clone());
            self.asked.insert(slot.clone());
            out.wants.push(Want::Draft(slot));
        } else if let (Some(message), Some(thread)) = (&target, self.threads.get(&root))
            && thread.line.position(&message.id).is_some()
        {
            out.wants.push(Want::Show {
                place: Place::Thread(root),
                message: message.id.clone(),
            });
            return;
        }
        self.load_thread(root, target, out);
    }

    fn load_thread(&mut self, root: Id, target: Option<Message>, out: &mut Out) {
        let Some(thread) = self.threads.get_mut(&root) else {
            return;
        };
        (thread.heard, thread.followed) = (false, None);
        // This takes the place of the same question from before, and leads to the same reply.
        let mut target: Option<Target> = target.map(|message| (message.id, message.seq));
        self.asks.retain(|_, own| match own {
            Purpose::Thread(asked, before) if *asked == root => {
                target = target.take().or_else(|| before.take());
                false
            }
            _ => true,
        });
        let from = match (&target, thread.line.first()) {
            (Some((_, seq)), _) => Anchor::Around(*seq),
            // Someone reads further up.
            (None, Some(first)) if thread.line.has_newer() => Anchor::Around(first.seq),
            _ => Anchor::Newest,
        };
        let place = Place::Thread(root.clone());
        let question = self.window(&place, from);
        let ask = self.ask(Purpose::Thread(root, target), question, out);
        if let Some(line) = self.line_mut(&place) {
            line.expect(ask);
        }
    }

    /// Those that couldn't be loaded, such as without a connection.
    fn ask_threads_again(&mut self, out: &mut Out) {
        let lost = self.threads.iter_mut().filter_map(|(root, thread)| {
            let is_lost = !thread.line.is_loaded() && thread.problem.take().is_some();
            is_lost.then(|| root.clone())
        });
        for root in lost.collect::<Vec<_>>() {
            // A snapshot can just have asked for it.
            let mut asks = self.asks.values();
            if !asks.any(|own| matches!(own, Purpose::Thread(asked, _) if *asked == root)) {
                self.load_thread(root, None, out);
            }
        }
    }

    /// No view shows this thread any more. What someone wrote in it stays.
    pub fn close_thread(&mut self, root: &Id) {
        self.threads.remove(root);
        self.left_threads.remove(root);
        self.asks
            .retain(|_, own| !matches!(own, Purpose::Thread(asked, _) if asked == root));
    }

    /// Puts it into the reader's list of threads, or takes it out.
    pub fn follow_thread(&mut self, root: Id, following: bool, now: Now) -> Out {
        let thread = root;
        self.change(Act::FollowThread(FollowThread { thread, following }), now)
    }

    // Reading.

    /// What a view shows now: the place, and the last message whose end is in view, by its
    /// [`Message::seq`]. Call it whenever either changes, and [`Conversation::hide`] when
    /// nobody sees the view any more, also because the window is covered or the phone is
    /// locked.
    pub fn look(&mut self, view: u32, place: Place, last: Option<i64>, now: Now) -> Out {
        let mut out = Out::default();
        let is_back = place == Place::Channel && !self.is_seen(&place);
        if !self.closed && is_back && self.main.mark.is_some() {
            // Coming back, the line stands over what arrived meanwhile.
            let changes = self.main.set_mark(self.read, &self.me);
            self.rows(&place, changes, &mut out);
        }
        let same = |view: &View| view.place == place && view.last == last;
        if !self.views.get(&view).is_some_and(same) {
            let new = View {
                place,
                last,
                since: now.ticks,
                counted: false,
            };
            self.views.insert(view, new);
        }
        self.finish(out, now)
    }

    pub fn hide(&mut self, view: u32, now: Now) -> Out {
        self.views.remove(&view);
        self.finish(Out::default(), now)
    }

    fn is_seen(&self, place: &Place) -> bool {
        self.views.values().any(|view| view.place == *place)
    }

    /// Marking anything before it is known where someone left off would lose the place for
    /// good.
    fn counts(&self, view: &View) -> bool {
        let known = view.place != Place::Channel || self.read.is_some();
        known && !self.closed && !view.counted && view.last.is_some()
    }

    /// The time that [`Out::wake`] gave is over.
    pub fn tick(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        let over = |view: &View| view.since + READING <= now.ticks;
        let read: Vec<(u32, Place, i64)> = self
            .views
            .iter()
            .filter(|(_, view)| self.counts(view) && over(view))
            .filter_map(|(number, view)| Some((*number, view.place.clone(), view.last?)))
            .collect();
        for (number, place, seq) in read {
            if let Some(view) = self.views.get_mut(&number) {
                view.counted = true;
            }
            self.mark_read(&place, seq, &mut out);
        }
        self.finish(out, now)
    }

    fn mark_read(&mut self, place: &Place, seq: i64, out: &mut Out) {
        let act = match place {
            Place::Channel => {
                if self.read.is_none_or(|read| seq <= read) {
                    return;
                }
                self.read = Some(seq);
                let channel = self.channel.clone();
                Act::MarkRead(MarkRead { channel, seq })
            }
            // What was mentioned in it is seen once its end is on screen.
            Place::Thread(root) => {
                let Some(thread) = self.threads.get_mut(root).filter(|t| t.seen < seq) else {
                    return;
                };
                thread.seen = seq;
                let thread = root.clone();
                Act::SeeThread(SeeThread { thread, seq })
            }
        };
        // If it fails, the next message that is read repeats it.
        self.act(act, out);
    }

    /// The same account has read up to here on another device, or in another view. The line
    /// stays where it is until someone comes back to the list, as with what they read here.
    fn read_elsewhere(&mut self, seq: i64) {
        self.elsewhere = self.elsewhere.max(seq);
        self.read = self.read.map(|read| read.max(seq));
    }

    // Changes.

    fn act(&mut self, act_on: Act, out: &mut Out) {
        let act = self.number();
        self.acts.insert(act, act_on.clone());
        out.wants.push(Want::Change { act, act_on });
    }

    fn change(&mut self, act: Act, now: Now) -> Out {
        let mut out = Out::default();
        if !self.closed {
            self.act(act, &mut out);
        }
        self.finish(out, now)
    }

    /// Adds or removes the reader's own reaction.
    pub fn react(&mut self, message: Id, emoji: String, on: bool, now: Now) -> Out {
        self.change(Act::React(React { message, emoji, on }), now)
    }

    pub fn pin(&mut self, message: Id, pinned: bool, now: Now) -> Out {
        self.change(Act::Pin(Pin { message, pinned }), now)
    }

    /// Ask the person first. Nobody can bring it back.
    pub fn delete(&mut self, message: Id, now: Now) -> Out {
        self.change(Act::Delete(Delete { message }), now)
    }

    /// What came of [`Want::Change`]. The message itself comes in an event.
    pub fn done(&mut self, act: u64, result: Result<(), Failure>, now: Now) -> Out {
        let mut out = Out::default();
        match (self.acts.remove(&act), result) {
            (Some(Act::Correct(edit)), Ok(())) => {
                // Unless they went on writing meanwhile.
                let slot = Slot::Edit(edit.message.clone());
                if self.draft(&slot).trim_end() == edit.body {
                    self.drafts.remove(&slot);
                    self.bases.remove(&edit.message);
                    self.keep_unfinished(&mut out);
                }
            }
            // The event about the other text can be later than this, or missing.
            (Some(Act::Correct(edit)), Err(failure))
                if failure.code == Code::Conflict
                    && self.has_draft(&Slot::Edit(edit.message.clone())) =>
            {
                let messages = vec![edit.message.clone()];
                let question = Question::MessagesById(MessagesById { messages });
                self.ask(Purpose::Theirs(edit, failure.message), question, &mut out);
            }
            (Some(Act::FollowThread(follow)), Ok(())) => {
                if let Some(thread) = self.threads.get_mut(&follow.thread) {
                    thread.following = follow.following;
                    thread.followed = Some(follow.following);
                }
            }
            (None | Some(Act::MarkRead(_) | Act::SeeThread(_)), _) | (_, Ok(())) => {}
            (_, Err(failure)) => out.wants.push(Want::Tell(failure.message)),
        }
        self.finish(out, now)
    }

    /// Asks for the pinned messages, or for more of them.
    pub fn pins(&mut self, more: bool, now: Now) -> Out {
        let mut out = Out::default();
        let before = self.pinned.next.clone().filter(|_| more);
        if !self.closed && (!more || before.is_some()) {
            self.ask_pins(before, &mut out);
        }
        self.finish(out, now)
    }

    /// Whether somebody looks at them, or waits for the first ones.
    fn shows_pins(&self) -> bool {
        let mut asks = self.asks.values();
        self.pinned.is_loaded || asks.any(|purpose| matches!(purpose, Purpose::Pins(_)))
    }

    /// The first page, or the one that begins at `before`.
    fn ask_pins(&mut self, before: Option<Cursor>, out: &mut Out) {
        // One click after the other must not add a page twice.
        self.asks
            .retain(|_, purpose| !matches!(purpose, Purpose::Pins(_)));
        self.pinned.asked();
        let (channel, anew) = (self.channel.clone(), before.is_none());
        let question = Question::Pins(Pins { channel, before });
        self.ask(Purpose::Pins(anew), question, out);
    }

    /// Asks who can read this, for the names to choose from while someone writes. Call it whenever
    /// they write one: it only asks if the last answer is older than [`READERS_STAY`].
    pub fn ask_readers(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        let at = self.readers_at;
        let is_new = at.is_some_and(|at| now.ticks.saturating_sub(at) < READERS_STAY);
        if !self.closed && !is_new && !self.awaits_readers() {
            self.readers_at = Some(now.ticks);
            let channel = self.channel.clone();
            let question = Question::Readers(Readers { channel });
            self.ask(Purpose::Readers, question, &mut out);
        }
        self.finish(out, now)
    }

    // Writing.

    /// Call it with every change of a text field.
    pub fn typed(&mut self, slot: Slot, text: String, now: Now) -> Out {
        let mut out = Out::default();
        if self.closed || self.draft(&slot) == text {
            return self.finish(out, now);
        }
        // What someone has written now is newer than the store, so nothing waits for that.
        let text = match self.waiting.remove(&slot) {
            Some(added) => below(&text, &added),
            None => text,
        };
        let is_edit = matches!(slot, Slot::Edit(_));
        if !is_edit {
            let announcer = self.announcers.entry(slot.clone()).or_default();
            let typing = announcer.changed(text.is_empty(), now.server);
            signal(&slot, typing, &mut out);
            out.wants.push(Want::Keep(Keep::Draft {
                slot: slot.clone(),
                text: text.clone(),
            }));
        }
        if let Slot::Edit(message) = &slot {
            self.begin_edit(message);
        }
        // Empty is different from never written: a draft that comes from the store late
        // must not bring back what someone has just deleted.
        self.drafts.insert(slot, text);
        if is_edit {
            self.keep_unfinished(&mut out);
        }
        self.finish(out, now)
    }

    /// Puts text below whatever is written in a slot, such as what another app shares. An
    /// earlier draft can still be on its way from the store. Then the text waits for that.
    pub fn add_text(&mut self, slot: Slot, text: String, now: Now) -> Out {
        let mut out = Out::default();
        if text.is_empty() {
            return self.finish(out, now);
        }
        if self.closed {
            out.wants.push(Want::Rescue(vec![Rescued { slot, text }]));
            return self.finish(out, now);
        }
        // Nobody asks the store for an edit: those come all at once.
        let is_known = matches!(slot, Slot::Edit(_))
            || self.answered.contains(&slot)
            || self.drafts.contains_key(&slot);
        if is_known {
            let text = below(self.draft(&slot), &text);
            return self.typed(slot, text, now);
        }
        // A thread's draft is only asked for when that is opened.
        if self.asked.insert(slot.clone()) {
            out.wants.push(Want::Draft(slot.clone()));
        }
        let waiting = self.waiting.entry(slot).or_default();
        *waiting = below(waiting, &text);
        self.finish(out, now)
    }

    /// Words that wait for the store to say what is there. Nothing has written them down.
    pub(crate) fn waiting_words(&self) -> impl Iterator<Item = (&Slot, &String)> {
        self.waiting.iter()
    }

    /// The last view goes, and this with it. What still waits for an answer of the store has
    /// to be kept until that comes.
    pub(crate) fn leave_waiting(&mut self) -> BTreeMap<Slot, String> {
        std::mem::take(&mut self.waiting)
    }

    /// The same text, for the next view. The store has been asked for these slots.
    pub(crate) fn wait_again(&mut self, waiting: BTreeMap<Slot, String>) {
        self.asked.extend(waiting.keys().cloned());
        self.waiting = waiting;
    }

    /// The field is gone, or its view is hidden.
    pub fn stopped_typing(&mut self, slot: &Slot, now: Now) -> Out {
        let mut out = Out::default();
        let stopped = self.announcers.get_mut(slot).and_then(Announcer::stopped);
        signal(slot, stopped, &mut out);
        self.finish(out, now)
    }

    /// The next message from this slot replies to that one. Nothing takes it back.
    pub fn quote(&mut self, slot: Slot, message: Option<&Id>, now: Now) -> Out {
        let mut out = Out::default();
        if self.closed {
            return out;
        }
        let place = match &slot {
            Slot::Thread(root) => Place::Thread(root.clone()),
            Slot::Channel | Slot::Edit(_) => Place::Channel,
        };
        let found = message.and_then(|id| {
            let line = self.line(&place)?;
            Some(line.row(line.position(id)?)?.message.clone())
        });
        match found.filter(|message| message.deleted_at.is_none()) {
            Some(message) => self.quoting.insert(slot.clone(), message),
            None => self.quoting.remove(&slot),
        };
        self.awaited.remove(&slot);
        self.keep_unfinished(&mut out);
        self.finish(out, now)
    }

    /// Where files are attached now, from [`Talks`](crate::Talks), which has them.
    pub(crate) fn attached(&mut self, slots: BTreeSet<Slot>) {
        self.attached = slots;
    }

    /// Sends what is written in a slot, and empties it. Files that are attached there go with
    /// it, and blanks at the end don't: completing a name leaves one. `id` is a new one, and
    /// `copy` another if a reply goes to the channel too, once the server has it. `names` are those that can be named
    /// here.
    ///
    /// # Errors
    ///
    /// If it is empty or too long. Then everything stays as it is.
    pub fn send(
        &mut self,
        slot: &Slot,
        id: Id,
        copy: Option<Id>,
        names: &Names,
        now: Now,
    ) -> Result<Out, Unsendable> {
        let thread = match slot {
            Slot::Channel => None,
            Slot::Thread(root) => Some(root.clone()),
            Slot::Edit(_) => return Err(Unsendable::Empty),
        };
        let draft = self.draft(slot).to_owned();
        // Those at the start can mean code.
        let body = draft.trim_end();
        match check(body) {
            Err(Unsendable::Empty) if self.attached.contains(slot) => {}
            checked => checked?,
        }
        if self.closed {
            return Err(Unsendable::Empty);
        }
        let mut out = self.stopped_typing(slot, now);
        let quoted = self.quoting.remove(slot);
        let awaited = self.awaited.remove(slot);
        let quotes = quoted.is_some() || awaited.is_some();
        let message = SendMessage {
            channel: self.channel.clone(),
            mentions: names.resolve(body),
            body: body.to_owned(),
            reply_to: quoted.as_ref().map(|quoted| quoted.id.clone()).or(awaited),
            attachments: vec![],
            thread,
        };
        let place = message.thread.clone().map_or(Place::Channel, Place::Thread);
        self.saving
            .insert(id.clone(), (slot.clone(), draft, quoted));
        self.drafts.insert(slot.clone(), String::new());
        out.wants.push(Want::Send {
            id,
            copy: copy.filter(|_| message.thread.is_some()),
            message: Box::new(message),
            slot: Some(slot.clone()),
        });
        // Only now, so that a crash can't leave the draft without what it replies to.
        if quotes {
            self.keep_unfinished(&mut out);
        }
        let end = self.newest(&place, now);
        out.wants.extend(end.wants);
        Ok(self.finish(out, now))
    }

    /// The store has the message of [`Want::Send`], or says why it doesn't. Then the words
    /// are back where they were written.
    pub fn saved(&mut self, id: &Id, result: Result<(), String>, now: Now) -> Out {
        let mut out = Out::default();
        let words = self.saving.remove(id);
        if let Err(why) = result {
            if let Some((slot, text, quoted)) = words {
                let since = self.draft(&slot).to_owned();
                let text = if since.is_empty() {
                    text
                } else {
                    format!("{text}\n{since}")
                };
                out = self.typed(slot.clone(), text, now);
                if let Some(quoted) = quoted.filter(|_| !self.closed) {
                    self.quoting.entry(slot).or_insert(quoted);
                    self.keep_unfinished(&mut out);
                }
            }
            if !self.closed {
                out.wants.push(Want::Tell(why));
            }
        }
        self.finish(out, now)
    }

    /// Whether this still has the words of a message, to put them back.
    pub(crate) fn is_saving(&self, id: &Id) -> bool {
        self.saving.contains_key(id)
    }

    /// Everything of this account that waits to be sent, from [`Post::unsent`].
    ///
    /// [`Post::unsent`]: crate::Post::unsent
    pub fn waits(&mut self, unsent: &[Unsent]) {
        if self.closed {
            return;
        }
        let own = unsent
            .iter()
            .filter(|unsent| unsent.message.channel == self.channel);
        self.unsent = own.cloned().collect();
    }

    /// Begins to change a message. [`Conversation::draft`] has its text then.
    pub fn start_edit(&mut self, message: &Id, now: Now) -> Out {
        let mut out = Out::default();
        let body = self.body(message);
        if let Some(body) = body {
            self.begin_edit(message);
            let slot = Slot::Edit(message.clone());
            self.drafts.entry(slot).or_insert(body);
            self.keep_unfinished(&mut out);
        }
        self.finish(out, now)
    }

    pub fn cancel_edit(&mut self, message: &Id, now: Now) -> Out {
        let mut out = Out::default();
        let slot = Slot::Edit(message.clone());
        if self.drafts.remove(&slot).is_some() {
            self.bases.remove(message);
            self.keep_unfinished(&mut out);
        }
        self.finish(out, now)
    }

    /// Remembers what a new edit goes over. One that is open already keeps what it began with.
    fn begin_edit(&mut self, message: &Id) {
        if !self.drafts.contains_key(&Slot::Edit(message.clone())) {
            let seen = self.text(message).map_or(0, |(revision, _)| revision);
            let sent = BTreeSet::new();
            self.bases.insert(message.clone(), Base { seen, sent });
        }
    }

    /// Whether the message says something that somebody else wrote since the person saw it. From
    /// now on they have seen that, so tell them.
    fn is_contested(&mut self, message: &Id, (revision, says): (i64, &str)) -> bool {
        let own = self.draft(&Slot::Edit(message.clone())).trim_end() == says;
        let base = self.bases.entry(message.clone()).or_default();
        if revision <= base.seen {
            return false;
        }
        base.seen = revision;
        !own && !base.sent.contains(says)
    }

    /// The server refused an edit because the message says this by now.
    fn meet(&mut self, edit: Correct, there: &Message, out: &mut Out) {
        let message = &edit.message;
        // Somebody can have given it up meanwhile.
        if !self.drafts.contains_key(&Slot::Edit(message.clone())) {
            return;
        }
        let says = there.body.as_deref().unwrap_or_default();
        if self.is_contested(message, (there.revision(), says)) {
            out.wants.push(Want::Tell(changed(says)));
        } else if self
            .bases
            .get(message)
            .is_some_and(|base| base.sent.contains(says))
        {
            // It was their own from a moment ago, and this one came after that.
            self.correct(message, edit.body, out);
        }
        // Otherwise they were told already.
        self.keep_unfinished(out);
    }

    fn correct(&mut self, message: &Id, body: String, out: &mut Out) {
        let base = self.bases.entry(message.clone()).or_default();
        base.sent.insert(body.clone());
        let (message, seen) = (message.clone(), Some(base.seen));
        self.act(
            Act::Correct(Correct {
                message,
                body,
                seen,
            }),
            out,
        );
    }

    /// Sends the new text, without blanks at its end. It stays in its slot until the server
    /// has it. If somebody else has changed the message since, this only says so, and the next
    /// call sends it.
    ///
    /// # Errors
    ///
    /// If it is empty or too long.
    pub fn save_edit(&mut self, message: &Id, now: Now) -> Result<Out, Unsendable> {
        let draft = self.draft(&Slot::Edit(message.clone()));
        let body = draft.trim_end().to_owned();
        let mut lines = std::iter::once(&self.main).chain(self.threads.values().map(|t| &t.line));
        let has_files = lines.any(|line| {
            let row = line.position(message).and_then(|at| line.row(at));
            row.is_some_and(|row| !row.message.attachments.is_empty())
        });
        match check(&body) {
            Err(Unsendable::Empty) if has_files => {}
            checked => checked?,
        }
        let mut out = Out::default();
        if !self.closed {
            let there = self.text(message);
            let says = there.filter(|(revision, says)| {
                let now = (*revision, says.as_str());
                self.is_contested(message, now)
            });
            match says {
                Some((_, says)) => {
                    out.wants.push(Want::Tell(changed(&says)));
                    self.keep_unfinished(&mut out);
                }
                None => self.correct(message, body, &mut out),
            }
        }
        Ok(self.finish(out, now))
    }

    /// Adds when to call [`Conversation::tick`].
    fn finish(&self, mut out: Out, now: Now) -> Out {
        let reading = self
            .views
            .values()
            .filter(|view| self.counts(view))
            .map(|view| (view.since + READING).saturating_sub(now.ticks));
        let typing = self.typists.next_change(now.server);
        let typing = typing.map(|at| (at - now.server).unsigned_abs() + AFTER);
        out.wake = reading.chain(typing).min();
        out
    }
}

fn signal(slot: &Slot, typing: Option<bool>, out: &mut Out) {
    let Some(typing) = typing else { return };
    let thread = match slot {
        Slot::Thread(root) => Some(root.clone()),
        Slot::Channel | Slot::Edit(_) => None,
    };
    out.wants.push(Want::Signal(Typing { typing, thread }));
}
