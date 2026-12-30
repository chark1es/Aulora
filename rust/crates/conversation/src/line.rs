//! A list of messages as a view shows it: those of a channel, or of one of its threads.
//! Whatever changes in it comes out as rows that were inserted, changed or removed, so that
//! a view can keep the heights and the focus of all others.

use std::collections::BTreeSet;

use aulora_api::{
    Id,
    chat::{Message, Window},
};
use aulora_client_chat::{Track, track::together};

/// Names a row for as long as its message is in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub id: Id,
    /// Its place in the channel, which never changes and is no other message's.
    pub seq: i64,
    /// Another one whenever the row looks different. Never less than before.
    pub revision: u64,
}

/// What to do with the rows of a view. Several come in order, and each counts from the
/// list as the ones before it have left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Inserted { at: usize, rows: Vec<Key> },
    Changed { at: usize, row: Key },
    Removed { at: usize, rows: Vec<Id> },
}

/// A message with what depends on those around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row<'a> {
    pub message: &'a Message,
    pub revision: u64,
    /// Can stand under the name that is over the message before. Compare the days too, in
    /// the reader's time zone.
    pub joined: bool,
    /// The unread messages begin here.
    pub fresh: bool,
}

struct Shown {
    key: Key,
    joined: bool,
    fresh: bool,
}

/// Which page is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Older,
    Newer,
}

#[derive(Default)]
pub struct Line {
    /// The first message of the thread that this shows. Nothing for a channel.
    thread: Option<Id>,
    track: Track,
    shown: Vec<Shown>,
    revision: u64,
    /// Something is here to show, even if it is nothing.
    loaded: bool,
    /// With the question that asked for it. An answer to an earlier one is for a list that
    /// is gone.
    loading: Option<(Page, u64)>,
    /// Events since the question whose answer will replace everything.
    pending: Option<Vec<Message>>,
    /// That question. The answers to the ones before it are for nobody any more.
    awaited: Option<u64>,
    /// Up to where the reader had read when they came. The line of the unread messages
    /// stays there while they read on.
    pub(crate) mark: Option<i64>,
}

impl Line {
    pub(crate) fn of_thread(root: Id) -> Self {
        let nothing = Window {
            messages: vec![],
            older: false,
            newer: false,
        };
        Self {
            track: Track::new(Some(root.clone()), nothing),
            thread: Some(root),
            ..Self::default()
        }
    }

    /// Whether something is here to show, even if it is nothing.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn row(&self, at: usize) -> Option<Row<'_>> {
        let (shown, message) = (self.shown.get(at)?, self.track.messages().get(at)?);
        Some(Row {
            message,
            revision: shown.key.revision,
            joined: shown.joined,
            fresh: shown.fresh,
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.shown.iter().map(|shown| &shown.key)
    }

    pub fn position(&self, message: &Id) -> Option<usize> {
        self.track.position(message)
    }

    pub fn first(&self) -> Option<&Message> {
        self.track.first()
    }

    pub fn last(&self) -> Option<&Message> {
        self.track.last()
    }

    /// Whether older messages exist that aren't loaded.
    pub fn has_older(&self) -> bool {
        self.track.older
    }

    /// Whether newer messages exist that aren't loaded. New ones don't show up then.
    pub fn has_newer(&self) -> bool {
        self.track.newer
    }

    /// Whether something unread is older than what is loaded.
    pub fn unread_before(&self) -> bool {
        self.track.older
            && self
                .first()
                .zip(self.mark)
                .is_some_and(|(first, mark)| mark > 0 && first.seq > mark + 1)
    }

    /// Call with the question for what [`Line::show`] gets. The answer can be older than an
    /// event that comes first, and even a deletion would be lost.
    pub(crate) fn expect(&mut self, ask: u64) {
        self.awaited = Some(ask);
        self.pending = Some(vec![]);
    }

    /// The question whose answer will replace everything.
    pub(crate) fn awaited(&self) -> Option<u64> {
        self.awaited
    }

    /// The answer after [`Line::expect`] didn't come, or isn't needed.
    pub(crate) fn gave_up(&mut self) {
        self.awaited = None;
        self.pending = None;
    }

    /// Nothing is known any more, not even that there is nothing. The rows have to be gone.
    pub(crate) fn forget(&mut self) {
        self.loaded = false;
        self.mark = None;
    }

    /// Takes the place of everything. Messages that were here already and are the same keep
    /// their rows. Whatever was asked for before is older than this.
    pub(crate) fn show(&mut self, window: Window, reader: &Id) -> Vec<Change> {
        let thread = self.thread.clone();
        let old = std::mem::replace(&mut self.track, Track::new(thread, window));
        // A page that is on its way belongs to the old list.
        self.loading = None;
        self.awaited = None;
        self.loaded = true;
        for message in self.pending.take().into_iter().flatten() {
            self.track.receive(&message);
        }
        // Both are in order, so one walk finds every message in both.
        let mut before = old.messages().iter().peekable();
        let mut touched = BTreeSet::new();
        for message in self.track.messages() {
            while before.next_if(|old| old.seq < message.seq).is_some() {}
            if before.peek().is_some_and(|old| **old != *message) {
                touched.insert(message.seq);
            }
        }
        self.settle(&touched, reader)
    }

    /// Whether this message would be a new one at the end.
    pub(crate) fn is_next(&self, message: &Message) -> bool {
        message.thread == self.thread
            && !self.track.newer
            && self.last().is_none_or(|last| last.seq < message.seq)
    }

    /// Takes a message from an event. Also says whether it is new here.
    pub(crate) fn receive(&mut self, message: &Message, reader: &Id) -> (bool, Vec<Change>) {
        if let Some(pending) = &mut self.pending {
            pending.push(message.clone());
        }
        let changed = self.track.receive(message);
        let messages = self.track.messages();
        let touched = changed.messages.iter().map(|&at| messages[at].seq);
        let touched = touched.collect();
        (changed.appended, self.settle(&touched, reader))
    }

    /// Marks a page as on its way. Nothing if there is none, or one is on its way already.
    /// Otherwise the message that it has to join.
    pub(crate) fn begin(&mut self, page: Page, ask: u64) -> Option<Message> {
        let (there, edge) = match page {
            Page::Older => (self.track.older, self.track.first()),
            Page::Newer => (self.track.newer, self.track.last()),
        };
        let edge = edge.filter(|_| there && self.loading.is_none())?.clone();
        self.loading = Some((page, ask));
        self.track.asked();
        Some(edge)
    }

    /// The page that `ask` wanted came, or it didn't.
    pub(crate) fn end(&mut self, ask: u64, found: Option<Window>, reader: &Id) -> Vec<Change> {
        let Some((page, _)) = self.loading.take_if(|(_, own)| *own == ask) else {
            return vec![];
        };
        match (page, found) {
            (_, None) => self.track.gave_up(),
            (Page::Older, Some(found)) => {
                self.track.add_older(found);
            }
            (Page::Newer, Some(found)) => {
                self.track.add_newer(found);
            }
        }
        self.settle(&BTreeSet::new(), reader)
    }

    pub(crate) fn set_mark(&mut self, mark: Option<i64>, reader: &Id) -> Vec<Change> {
        self.mark = mark;
        self.settle(&BTreeSet::new(), reader)
    }

    /// Brings the rows in line with the messages. `touched` are the messages that were here
    /// and are different now.
    fn settle(&mut self, touched: &BTreeSet<i64>, reader: &Id) -> Vec<Change> {
        let messages = self.track.messages();
        let first_unread = self
            .mark
            .and_then(|mark| self.track.first_unread(mark, reader));
        let mut old = std::mem::take(&mut self.shown).into_iter().peekable();
        let mut out = vec![];
        let mut previous: Option<&Message> = None;
        for (at, message) in messages.iter().enumerate() {
            let mut gone = vec![];
            while let Some(shown) = old.next_if(|shown| shown.key.seq < message.seq) {
                gone.push(shown.key.id);
            }
            if !gone.is_empty() {
                out.push(Change::Removed { at, rows: gone });
            }
            let joined = previous.is_some_and(|previous| together(previous, message));
            let fresh = first_unread == Some(at);
            previous = Some(message);
            let mut shown = match old.next_if(|shown| shown.key.seq == message.seq) {
                Some(shown) => shown,
                None => {
                    self.revision += 1;
                    let key = Key {
                        id: message.id.clone(),
                        seq: message.seq,
                        revision: self.revision,
                    };
                    match out.last_mut() {
                        Some(Change::Inserted { at: first, rows }) if *first + rows.len() == at => {
                            rows.push(key.clone());
                        }
                        _ => out.push(Change::Inserted {
                            at,
                            rows: vec![key.clone()],
                        }),
                    }
                    self.shown.push(Shown { key, joined, fresh });
                    continue;
                }
            };
            let same = (shown.joined, shown.fresh) == (joined, fresh);
            if !same || touched.contains(&message.seq) {
                self.revision += 1;
                shown.key.revision = self.revision;
                (shown.joined, shown.fresh) = (joined, fresh);
                out.push(Change::Changed {
                    at,
                    row: shown.key.clone(),
                });
            }
            self.shown.push(shown);
        }
        let gone: Vec<Id> = old.map(|shown| shown.key.id).collect();
        if !gone.is_empty() {
            let at = messages.len();
            out.push(Change::Removed { at, rows: gone });
        }
        out
    }
}
