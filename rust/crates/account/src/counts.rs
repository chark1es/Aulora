//! What is unread in each channel, from one small stream for each. The rules are those of the
//! web client's `counts.rs`. This only decides: [`Account`](crate::Account) asks and follows.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{Id, chat::Unread};
use aulora_api_client::Reader;
use aulora_client_chat::unread::{FOLLOWED, Turns, followed};

/// How often the channels without a stream are asked for, in milliseconds.
pub(crate) const ASK_AGAIN: u64 = 60_000;
/// Several threads are often seen at once.
pub(crate) const SOON: u64 = 300;

#[derive(Default)]
pub(crate) struct Counts {
    /// The channels that count for this person.
    channels: BTreeSet<Id>,
    unread: BTreeMap<Id, Unread>,
    following: BTreeMap<Id, Reader>,
    turns: Turns,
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

    /// The question for these is on its way. Its answer needs the number.
    pub fn asking(&mut self, channels: &[Id]) -> u64 {
        self.asked.extend(channels.iter().cloned());
        self.turns.ask()
    }

    /// Nobody will answer for these.
    pub fn unanswered(&mut self, channels: &[Id]) {
        for id in channels {
            self.asked.remove(id);
        }
    }

    /// The answer. Returns the channels to follow, each from its own event on, and the streams
    /// that make room for them. Those have to end first.
    pub fn answered(
        &mut self,
        wanted: &[Id],
        turn: u64,
        found: Vec<Unread>,
        is_own: impl Fn(&Id) -> bool,
    ) -> (Vec<(Id, i64)>, Vec<Reader>) {
        self.unanswered(wanted);
        for one in found {
            self.take(one, turn);
        }
        // Each answer would choose others, so this waits for the last one.
        if self.channels.len() > FOLLOWED && !self.asked.is_empty() {
            return (vec![], vec![]);
        }
        let first = followed(self.unread.values(), is_own);
        let mut gone = vec![];
        for (id, reader) in std::mem::take(&mut self.following) {
            if first.contains_key(&id) {
                self.following.insert(id, reader);
            } else {
                gone.push(reader);
            }
        }
        let new = first.iter();
        let new = new.filter(|(id, _)| !self.following.contains_key(*id));
        let follow = new.map(|(id, cursor)| (id.clone(), *cursor)).collect();
        (follow, gone)
    }

    pub fn follows(&mut self, channel: Id, reader: Reader) {
        self.following.insert(channel, reader);
    }

    /// What the server counted, unless the channel doesn't count any more.
    pub fn take(&mut self, one: Unread, turn: u64) {
        if !self.channels.contains(&one.channel) {
            return;
        }
        let known = self.unread.get(&one.channel);
        if self.turns.takes(&one, turn, known) {
            self.unread.insert(one.channel.clone(), one);
        }
    }

    /// The server ended a channel's stream, such as after someone lost the right to read it.
    pub fn closed(&mut self, channel: &Id) -> Option<Reader> {
        self.unread.remove(channel);
        self.following.remove(channel)
    }

    /// The channels to ask for now: all, or those without a stream of their own.
    pub fn due(&mut self) -> Vec<Id> {
        // Also those with a question on its way: that was asked before.
        let all = std::mem::take(&mut self.stale);
        let waits = |id: &&Id| !self.asked.contains(*id) && !self.following.contains_key(*id);
        let due = self.channels.iter().filter(|id| all || waits(id));
        due.cloned().collect()
    }

    /// Whether some have no stream of their own.
    pub fn has_rest(&self) -> bool {
        self.channels
            .iter()
            .any(|id| !self.following.contains_key(id))
    }
}
