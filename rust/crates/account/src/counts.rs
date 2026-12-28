//! What is unread in each channel, from one small stream for each. The rules are those of the
//! web client's `counts.rs`. This only decides: [`Account`](crate::Account) asks and follows.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{Id, chat::Unread};
use aulora_api_client::Reader;

/// The server allows 256 streams on one connection, and open channels need some too.
/// Channels beyond this many are asked for now and then.
const FOLLOWED: usize = 180;
/// How often that is, in milliseconds.
pub(crate) const ASK_AGAIN: u64 = 60_000;
/// Several threads are often seen at once.
pub(crate) const SOON: u64 = 300;

#[derive(Default)]
pub(crate) struct Counts {
    /// The channels that count for this person.
    channels: BTreeSet<Id>,
    unread: BTreeMap<Id, Unread>,
    following: BTreeMap<Id, Reader>,
    /// Those that a question is on its way for.
    asked: BTreeSet<Id>,
    /// All of them are to be asked for again.
    pub(crate) stale: bool,
}

/// The stream of a channel's counts.
pub(crate) fn stream(channel: &Id) -> String {
    format!("activity:{channel}")
}

/// Whose counts a stream has.
pub(crate) fn channel(stream: &str) -> Option<Id> {
    Id::new(stream.strip_prefix("activity:")?)
}

impl Counts {
    pub fn of(&self, channel: &Id) -> Option<&Unread> {
        self.unread.get(channel)
    }

    pub fn all(&self) -> impl Iterator<Item = &Unread> {
        self.unread.values()
    }

    pub fn covers(&self, channel: &Id) -> bool {
        self.channels.contains(channel)
    }

    /// These channels count from now on. Returns the new ones, which have to be asked for,
    /// and the streams that nobody needs any more.
    pub fn set(&mut self, channels: BTreeSet<Id>) -> (Vec<Id>, Vec<Reader>) {
        if self.channels == channels {
            return (vec![], vec![]);
        }
        self.unread.retain(|id, _| channels.contains(id));
        let old = std::mem::take(&mut self.following);
        let mut gone = vec![];
        for (id, reader) in old {
            if channels.contains(&id) {
                self.following.insert(id, reader);
            } else {
                gone.push(reader);
            }
        }
        self.channels = channels;
        let new = self.channels.iter();
        let new = new.filter(|id| !self.unread.contains_key(*id) && !self.asked.contains(*id));
        (new.cloned().collect(), gone)
    }

    /// The question for these is on its way.
    pub fn asking(&mut self, channels: &[Id]) {
        self.asked.extend(channels.iter().cloned());
    }

    /// Nobody will answer for these.
    pub fn unanswered(&mut self, channels: &[Id]) {
        for id in channels {
            self.asked.remove(id);
        }
    }

    /// The answer. Returns the channels to follow, each from its own event on.
    pub fn answered(&mut self, wanted: &[Id], found: Vec<Unread>) -> Vec<(Id, i64)> {
        self.unanswered(wanted);
        let mut free = FOLLOWED.saturating_sub(self.following.len());
        let mut follow = vec![];
        for one in found {
            let (id, cursor) = (one.channel.clone(), one.cursor);
            if self.take(one) && !self.following.contains_key(&id) && free > 0 {
                free -= 1;
                follow.push((id, cursor));
            }
        }
        follow
    }

    pub fn follows(&mut self, channel: Id, reader: Reader) {
        self.following.insert(channel, reader);
    }

    /// What the server counted. False if the channel doesn't count any more.
    pub fn take(&mut self, one: Unread) -> bool {
        if !self.channels.contains(&one.channel) {
            return false;
        }
        // An answer that is older than an event doesn't undo it. Reading elsewhere changes
        // only the mark, which never goes back.
        let age = |one: &Unread| (one.cursor, one.read);
        let known = self.unread.get(&one.channel);
        if known.is_none_or(|known| age(known) <= age(&one)) {
            self.unread.insert(one.channel.clone(), one);
        }
        true
    }

    /// The server ended a channel's stream, such as after someone lost the right to read it.
    pub fn closed(&mut self, channel: &Id) -> Option<Reader> {
        self.unread.remove(channel);
        self.following.remove(channel)
    }

    /// The channels to ask for now: all, or those without a stream of their own.
    pub fn due(&mut self) -> Vec<Id> {
        let all = std::mem::take(&mut self.stale);
        let waits = |id: &&Id| !self.asked.contains(*id);
        let due = self.channels.iter().filter(waits);
        due.filter(|id| all || !self.following.contains_key(*id))
            .cloned()
            .collect()
    }

    /// Whether some have no stream of their own.
    pub fn has_rest(&self) -> bool {
        self.channels
            .iter()
            .any(|id| !self.following.contains_key(id))
    }
}
