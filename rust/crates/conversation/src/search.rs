//! The search on the device. The server has no index of what people wrote, so this fills one
//! here, a page at a time, and asks the server about each hit before it is shown.
//!
//! [`Index`] and [`Search`] decide, one of each for an account and for a search field.
//! [`Archives`] does their work on the store, and lives where the store does.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Failure, Id, Query,
    chat::{
        Archive, ArchivePage, ChannelSnapshot, Head, Heads, MAX_MESSAGES, Message, MessagesById,
    },
};
use aulora_api_client::{Link, News};
use aulora_client_chat::track::searchable;
use aulora_storage::{ArchivePage as Page, BackfillTask, Hit, Store, UnicodeTables, matches};
use serde::Deserialize;

use crate::{
    Keep, Now, Question, Shelf,
    shelf::{document, stream},
};

/// Between two channels. The server keeps a stream for a while after it is dropped, and
/// allows only so many.
const BETWEEN: u64 = 200;
/// Longer than the store's own pause between two pages.
const PAUSE: u64 = 550;
/// Either of them while nobody waits for a result.
const SLOW: u64 = 3_000;
/// How long a channel may take to catch up before the next one has its turn.
const PATIENCE: u64 = 5_000;
/// How long an answer about what is new holds while someone searches, and while nobody does.
const FRESH: u64 = 60_000;
const FRESH_ENOUGH: u64 = 600_000;
/// Hits on one page of results. The server is asked about all of them at once.
const HITS: usize = 50;
const _: () = assert!(HITS <= MAX_MESSAGES);

/// What an app has to do for [`Index`], in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    /// Ask the server for [`Heads`], and give the answer to [`Index::headed`].
    Heads,
    /// Follow the stream of this channel from what [`Shelf::cursor`] says, and pass on what
    /// the connection says to [`Index::hear`].
    Follow(Id),
    Unfollow(Id),
    /// Write it down with [`Shelf::keep`].
    Keep(Id, Keep),
    /// Ask [`Archives::next`] with these channels, and tell [`Index::next`].
    Next(Vec<Id>),
    /// Ask the server, and give the answer to [`Index::answered`].
    Ask(Archive),
    /// Give this to [`Archives::save`]. Nothing if there was no answer. Never leave it out,
    /// or the store waits for that page for good.
    Save(Option<ArchivePage>),
}

/// What [`Archives::next`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// The page to ask for.
    Page(Archive),
    /// Nothing just now.
    Wait,
    /// Every channel is searched in full, as far as it can be.
    Done,
}

#[derive(Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    /// Taking in what a channel had since the last time.
    Visiting { channel: Id, since: u64, mark: Mark },
    /// Until then.
    Resting(u64),
    /// The store looks for the next page.
    Looking,
    /// The server has been asked for it.
    Asking,
}

/// Whether something is new in a channel: how far it is, and its last message. A reply and an
/// edit only move the first. A server that doesn't know the question only gives the second.
type Mark = (Option<i64>, Option<i64>);

/// Fills the index of one account in the background. Start it once the app has settled.
#[derive(Default)]
pub struct Index {
    state: State,
    online: bool,
    /// Every channel that can be read now, the busiest first, with its last message.
    channels: Vec<(Id, Option<i64>)>,
    /// Those that a view follows, and keeps current by itself.
    open: BTreeSet<Id>,
    /// How far each channel is, and when the server said so.
    heads: BTreeMap<Id, i64>,
    counted: Option<u64>,
    /// It is being asked, since then.
    counting: Option<u64>,
    /// What each channel had when it was brought up to date.
    visited: BTreeMap<Id, Mark>,
    /// Those that have had their turn in this round.
    tried: BTreeSet<Id>,
    progress: (usize, usize),
    slow: bool,
}

impl Index {
    /// Takes its time, as long as nobody waits for a result.
    pub fn set_slow(&mut self, slow: bool, now: Now) {
        self.slow = slow;
        if let State::Resting(until) = &mut self.state
            && !slow
        {
            *until = (*until).min(now.ticks + PAUSE);
        }
    }

    fn pause(&self, quick: u64) -> u64 {
        if self.slow { SLOW } else { quick }
    }

    /// How many channels are searched in full, and how many there are. Say so beside the
    /// results while it isn't all.
    pub fn progress(&self) -> (usize, usize) {
        self.progress
    }

    pub(crate) fn visits(&self, channel: &Id) -> bool {
        matches!(&self.state, State::Visiting { channel: own, .. } if own == channel)
    }

    /// Begins, or goes on with other channels. Call it when they change, when the
    /// connection comes, and when someone opens the search. `channels` are those that can be
    /// read now, the busiest first, each with the time of its last message. `open` are those
    /// that a [`Conversation`](crate::Conversation) follows.
    pub fn run(
        &mut self,
        channels: Vec<(Id, Option<i64>)>,
        open: BTreeSet<Id>,
        now: Now,
    ) -> (Vec<Fill>, Option<u64>) {
        let there = |id: &Id| channels.iter().any(|(own, _)| own == id);
        self.visited.retain(|id, _| there(id));
        self.tried.clear();
        let mut out = vec![];
        if let State::Visiting { channel, .. } = &self.state
            && (!there(channel) || open.contains(channel))
        {
            out.push(Fill::Unfollow(channel.clone()));
            self.state = State::Idle;
        }
        self.channels = channels;
        self.open = open;
        self.online = true;
        let holds = if self.slow { FRESH_ENOUGH } else { 0 };
        if self.counted.is_none_or(|at| at + holds <= now.ticks) {
            self.count(&mut out, now);
        }
        // Otherwise it would look twice at what is new.
        if self.state == State::Idle && self.counting.is_none() {
            self.step(&mut out, now);
        }
        self.finish(out, now)
    }

    fn count(&mut self, out: &mut Vec<Fill>, now: Now) {
        if self.counting.is_none() {
            self.counting = Some(now.ticks);
            out.push(Fill::Heads);
        }
    }

    /// The answer to [`Fill::Heads`].
    pub fn headed(
        &mut self,
        answer: Result<String, Failure>,
        now: Now,
    ) -> (Vec<Fill>, Option<u64>) {
        let mut out = vec![];
        // After `stop`, it is asked again anyway, and nobody waits for a late one.
        if self.counting.take().is_some() {
            self.counted = Some(now.ticks);
            if let Some(heads) = answer.ok().and_then(|text| parse::<Heads>(&text)) {
                let heads = heads.into_iter();
                self.heads = heads
                    .map(|Head { channel, head }| (channel, head))
                    .collect();
            }
            if self.state == State::Idle {
                self.step(&mut out, now);
            }
        }
        self.finish(out, now)
    }

    /// The app has no connection, or goes into the background.
    pub fn stop(&mut self) -> Vec<Fill> {
        self.online = false;
        self.counting = None;
        match std::mem::take(&mut self.state) {
            State::Visiting { channel, .. } => vec![Fill::Unfollow(channel)],
            State::Asking => vec![Fill::Save(None)],
            State::Looking => {
                // Its page can't be asked for now, and has to be given back.
                self.state = State::Looking;
                vec![]
            }
            State::Idle | State::Resting(_) => vec![],
        }
    }

    /// Everything that the account's connection says.
    pub fn hear(&mut self, news: &News, now: Now) -> (Vec<Fill>, Option<u64>) {
        if matches!(news, News::Link(link) if *link != Link::Online) {
            return (self.stop(), None);
        }
        let mut out = vec![];
        let State::Visiting { channel, mark, .. } = &self.state else {
            return self.finish(out, now);
        };
        let (channel, own, mark) = (channel.clone(), stream(channel), *mark);
        match news {
            News::Snapshot { stream, head, data } if *stream == own => {
                if let Ok(snapshot) = ChannelSnapshot::deserialize(data) {
                    let head = *head;
                    out.push(Fill::Keep(channel, Keep::Snapshot { head, snapshot }));
                }
            }
            News::Event {
                stream,
                seq,
                kind,
                data,
            } if *stream == own => {
                let data = data.as_ref().filter(|_| kind == "message");
                let message = data.and_then(|data| Message::deserialize(data).ok());
                let message = message.map(Box::new);
                out.push(Fill::Keep(channel, Keep::Event { seq: *seq, message }));
            }
            News::Ready { stream } if *stream == own => {
                self.visited.insert(channel.clone(), mark);
                out.push(Fill::Unfollow(channel));
                self.state = State::Resting(now.ticks + self.pause(BETWEEN));
            }
            News::Closed { stream, .. } if *stream == own => {
                out.push(Fill::Keep(channel.clone(), Keep::Purge));
                self.channels.retain(|(id, _)| *id != channel);
                out.push(Fill::Unfollow(channel));
                self.state = State::Resting(now.ticks + self.pause(BETWEEN));
            }
            _ => {}
        }
        self.finish(out, now)
    }

    /// The time that the last call gave is over.
    pub fn tick(&mut self, now: Now) -> (Vec<Fill>, Option<u64>) {
        let mut out = vec![];
        match &self.state {
            State::Visiting { channel, since, .. } if since + PATIENCE <= now.ticks => {
                out.push(Fill::Unfollow(channel.clone()));
                self.state = State::Resting(now.ticks + self.pause(BETWEEN));
            }
            State::Resting(until) if *until <= now.ticks => self.step(&mut out, now),
            State::Idle if self.gives_up().is_some_and(|at| at <= now.ticks) => {
                // The last message of each channel still says most of it.
                self.counting = None;
                self.counted = Some(now.ticks);
                self.step(&mut out, now);
            }
            State::Idle if self.recount().is_some_and(|at| at <= now.ticks) => {
                self.tried.clear();
                self.count(&mut out, now);
            }
            _ => {}
        }
        self.finish(out, now)
    }

    /// What [`Archives::next`] found, and [`Archives::progress`].
    pub fn next(
        &mut self,
        next: Next,
        progress: (usize, usize),
        now: Now,
    ) -> (Vec<Fill>, Option<u64>) {
        let mut out = vec![];
        self.progress = progress;
        if self.state != State::Looking {
            return self.finish(out, now);
        }
        self.state = match next {
            Next::Page(_) if !self.online => {
                out.push(Fill::Save(None));
                State::Idle
            }
            Next::Page(archive) => {
                out.push(Fill::Ask(archive));
                State::Asking
            }
            Next::Wait if self.online => State::Resting(now.ticks + self.pause(PAUSE)),
            Next::Wait | Next::Done => State::Idle,
        };
        self.finish(out, now)
    }

    /// The answer to [`Fill::Ask`].
    pub fn answered(
        &mut self,
        answer: Result<String, Failure>,
        now: Now,
    ) -> (Vec<Fill>, Option<u64>) {
        let mut out = vec![];
        // After `stop`, the page was given back already.
        if self.state == State::Asking {
            let page = answer.ok().and_then(|text| parse::<Archive>(&text));
            out.push(Fill::Save(page));
            self.state = State::Resting(now.ticks + self.pause(PAUSE));
        }
        self.finish(out, now)
    }

    /// When to go on without an answer about what is new.
    fn gives_up(&self) -> Option<u64> {
        self.counting.map(|since| since + PATIENCE)
    }

    /// When to look for something new once everything is here, for whoever goes on searching.
    fn recount(&self) -> Option<u64> {
        let waits =
            self.online && !self.slow && self.counting.is_none() && !self.channels.is_empty();
        self.counted.filter(|_| waits).map(|at| at + FRESH)
    }

    fn step(&mut self, out: &mut Vec<Fill>, now: Now) {
        let mut marked = self.channels.iter().map(|(id, last)| {
            let mark: Mark = (self.heads.get(id).copied(), *last);
            (id, mark)
        });
        let next = marked.find(|(id, mark)| {
            !self.open.contains(*id)
                && !self.tried.contains(*id)
                && self.visited.get(*id) != Some(mark)
        });
        if let Some((channel, mark)) = next {
            let channel = channel.clone();
            self.tried.insert(channel.clone());
            out.push(Fill::Follow(channel.clone()));
            let since = now.ticks;
            self.state = State::Visiting {
                channel,
                since,
                mark,
            };
        } else if self.channels.is_empty() {
            self.state = State::Idle;
        } else {
            let all = self.channels.iter().map(|(id, _)| id.clone());
            out.push(Fill::Next(all.collect()));
            self.state = State::Looking;
        }
    }

    fn finish(&self, out: Vec<Fill>, now: Now) -> (Vec<Fill>, Option<u64>) {
        let until = match &self.state {
            State::Visiting { since, .. } => Some(since + PATIENCE),
            State::Resting(until) => Some(*until),
            State::Idle => self.gives_up().or_else(|| self.recount()),
            State::Looking | State::Asking => None,
        };
        (out, until.map(|until| until.saturating_sub(now.ticks)))
    }
}

fn parse<Q: Query>(answer: &str) -> Option<Q::Output> {
    serde_json::from_str(answer).ok()
}

/// The part of the search that works on the store. One for each account.
#[derive(Default)]
pub struct Archives {
    /// The page that is on its way, and how far its stream was when it was asked for.
    task: Option<(BackfillTask, i64)>,
}

impl Archives {
    /// How many of these channels are searched in full, and how many there are.
    pub fn progress(&self, store: &Store, channels: &[Id]) -> (usize, usize) {
        let streams: Vec<String> = channels.iter().map(stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        let progress = store.search_progress(&names).unwrap_or_default();
        (progress.complete, progress.streams)
    }

    /// The next page of the past to ask for.
    pub fn next(&mut self, store: &mut Store, shelf: &Shelf, channels: &[Id]) -> Next {
        let streams: Vec<String> = channels.iter().map(stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        let Ok(task) = store.next_archive(&names) else {
            return Next::Done;
        };
        let Some(task) = task else {
            // A channel without a snapshot has nothing to begin with.
            let begun = channels
                .iter()
                .filter(|id| shelf.cursor(store, id).is_some());
            let (complete, _) = self.progress(store, channels);
            return if complete < begun.count() {
                Next::Wait
            } else {
                Next::Done
            };
        };
        let channel = task.stream.strip_prefix("chat:").and_then(Id::new);
        let as_of = channel.as_ref().and_then(|id| shelf.cursor(store, id));
        let (Some(channel), Some(as_of)) = (channel, as_of) else {
            store.archive_failed(&task);
            return Next::Wait;
        };
        let place = task.cursor.as_deref().and_then(|c| c.try_into().ok());
        let before = place.map(i64::from_be_bytes);
        self.task = Some((task, as_of));
        Next::Page(Archive { channel, before })
    }

    /// Takes a page into the index, or gives it back if there is none.
    pub fn save(&mut self, store: &mut Store, page: Option<&ArchivePage>) {
        let Some((task, as_of)) = self.task.take() else {
            return;
        };
        let Some(page) = page else {
            store.archive_failed(&task);
            return;
        };
        let documents = page.messages.iter().map(|one| document(one, as_of));
        let page = Page {
            as_of,
            documents: documents.collect(),
            next: page.before.map(|seq| seq.to_be_bytes().to_vec()),
            total: None,
        };
        // If something newer has replaced the channel meanwhile, its archive starts anew.
        let _ = store.save_archive(&task, page);
    }

    /// What the index has for [`Find::Look`].
    ///
    /// # Errors
    ///
    /// Words for the person.
    pub fn look(
        &self,
        store: &mut Store,
        words: &str,
        channels: &[Id],
        after: Option<&Hit>,
    ) -> Result<Found, &'static str> {
        let streams: Vec<String> = channels.iter().map(stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        let found = store
            .search(words, &names, after, HITS)
            .map_err(|_| "The search doesn’t work right now. Try again.")?;
        Ok(Found {
            hits: found.hits,
            cut_short: found.cut_short,
        })
    }
}

/// Where the words are, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    hits: Vec<Hit>,
    cut_short: bool,
}

/// What an app has to do for [`Search`].
#[derive(Clone, Debug, PartialEq)]
pub enum Find {
    /// Ask [`Archives::look`], and tell [`Search::looked`].
    Look {
        ask: u64,
        words: String,
        channels: Vec<Id>,
        after: Option<Hit>,
    },
    /// Ask the server, and tell [`Search::answered`].
    Ask { ask: u64, question: Question },
}

/// One search field and its results.
#[derive(Default)]
pub struct Search {
    words: String,
    channels: Vec<Id>,
    /// Only the last question counts.
    last: u64,
    /// The answer to that is for the first page.
    anew: bool,
    /// The IDs that the server is asked about, in order.
    hits: Vec<Id>,
    /// Where the next page begins.
    end: Option<Hit>,
    /// Newest first, as the server has them now.
    pub messages: Vec<Message>,
    /// The words are too common to find everything. Suggest another one.
    pub cut_short: bool,
    pub is_busy: bool,
    pub problem: Option<String>,
    /// Results are here, even if there are none.
    pub is_done: bool,
    /// More than the first page was asked for.
    pub is_further: bool,
}

impl Search {
    /// Looks for messages with all of these words. `channels` are those that can be read
    /// now, or the one that is searched. Without words it shows nothing.
    pub fn find(&mut self, words: &str, channels: Vec<Id>) -> Option<Find> {
        let last = self.last + 1;
        words.trim().clone_into(&mut self.words);
        self.channels = channels;
        if self.words.is_empty() {
            *self = Self {
                last,
                ..Self::default()
            };
            return None;
        }
        self.end = None;
        Some(self.look(true))
    }

    /// Whether [`Self::more`] finds something.
    pub fn has_more(&self) -> bool {
        self.end.is_some()
    }

    /// The next page of the results, once someone is near their end.
    pub fn more(&mut self) -> Option<Find> {
        (self.end.is_some() && !self.is_busy).then(|| self.look(false))
    }

    fn look(&mut self, anew: bool) -> Find {
        self.last += 1;
        self.anew = anew;
        self.is_further = !anew;
        self.is_busy = true;
        self.problem = None;
        Find::Look {
            ask: self.last,
            words: self.words.clone(),
            channels: self.channels.clone(),
            after: self.end.clone(),
        }
    }

    pub fn looked(&mut self, ask: u64, found: Result<Found, &'static str>) -> Option<Find> {
        if ask != self.last {
            return None;
        }
        let found = match found {
            Ok(found) => found,
            Err(problem) => {
                self.fail(problem.to_owned());
                return None;
            }
        };
        self.cut_short = found.cut_short;
        let full = found.hits.len() >= HITS;
        self.end = found.hits.last().filter(|_| full).cloned();
        let ids = found.hits.into_iter().filter_map(|hit| Id::new(hit.id));
        self.hits = ids.collect();
        if self.hits.is_empty() {
            self.take(vec![]);
            return None;
        }
        // The server leaves out what this account can't see any more.
        let messages = self.hits.clone();
        let question = Question::MessagesById(MessagesById { messages });
        Some(Find::Ask { ask, question })
    }

    pub fn answered(&mut self, ask: u64, answer: Result<String, Failure>) {
        if ask != self.last {
            return;
        }
        match answer.map(|text| parse::<MessagesById>(&text)) {
            Ok(Some(messages)) => self.take(messages),
            Ok(None) => self.fail("This app is too old to read the server’s answer.".into()),
            Err(failure) => {
                let why = match failure.code {
                    aulora_api::Code::Unavailable => {
                        "Search needs a connection to show what it found.".into()
                    }
                    _ => failure.message,
                };
                self.fail(why);
            }
        }
    }

    fn take(&mut self, mut found: Vec<Message>) {
        // Someone can have changed one since the index took it in.
        found.retain(|message| {
            searchable(message).is_some_and(|text| matches(&UnicodeTables, text, &self.words))
        });
        // In the order of the index, whatever the server's is.
        found.sort_by_key(|message| self.hits.iter().position(|id| *id == message.id));
        if self.anew {
            self.messages = found;
        } else {
            self.messages.extend(found);
        }
        self.is_busy = false;
        self.is_done = true;
    }

    fn fail(&mut self, why: String) {
        self.is_busy = false;
        self.problem = Some(why);
    }

    /// Access to a channel has ended, so nothing of it may stay on screen.
    pub fn forget(&mut self, channel: &Id) {
        self.channels.retain(|id| id != channel);
        self.messages.retain(|one| one.channel != *channel);
    }

    /// A message has changed while the results are on screen.
    pub fn receive(&mut self, message: &Message) {
        let at = self.messages.iter().position(|one| one.id == message.id);
        match at {
            Some(at) if message.deleted_at.is_some() => drop(self.messages.remove(at)),
            Some(at) => self.messages[at].clone_from(message),
            None => {}
        }
    }
}
