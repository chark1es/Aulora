//! The people that this device has seen, and whether they are there.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    access::MemberChange,
    people::{Person, Presence, Status},
};

/// What to call someone.
pub fn name(person: &Person) -> &str {
    let nickname = person.member.as_ref().and_then(|m| m.nickname.as_deref());
    nickname
        .or(person.name.as_deref())
        .unwrap_or("Former member")
}

/// What stands for someone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// The file that they uploaded.
    Uploaded(Id),
    /// Draw it from this text, with `aulora-client-avatars`.
    Drawn(String),
}

impl Picture {
    /// Of someone who has uploaded none, or of whom nothing else is known yet.
    pub fn drawn(user: &Id) -> Self {
        Self::Drawn(aulora_client_avatars::person(user.as_str()))
    }
}

pub fn picture(person: &Person) -> Picture {
    let uploaded = person.avatar.clone().map(Picture::Uploaded);
    uploaded.unwrap_or_else(|| Picture::drawn(&person.user))
}

#[derive(Default)]
pub(crate) struct Known {
    people: BTreeMap<Id, Person>,
    /// Something can have happened to them that nobody has told.
    stale: BTreeSet<Id>,
    /// The server doesn't know them.
    missing: BTreeSet<Id>,
}

impl Known {
    pub fn get(&self, user: &Id) -> Option<&Person> {
        self.people.get(user)
    }

    /// Whether the server has to be asked about them.
    pub fn lacks(&self, user: &Id) -> bool {
        let is_known = self.people.contains_key(user) && !self.stale.contains(user);
        !is_known && !self.missing.contains(user)
    }

    pub fn meet(&mut self, mut person: Person) {
        let user = person.user.clone();
        let is_stale = self.stale.remove(&user);
        self.missing.remove(&user);
        // An answer can be older than what the stream said since.
        if let Some(before) = self.people.get(&user)
            && !is_stale
            && before.presence.version > person.presence.version
        {
            person.presence = before.presence.clone();
        }
        self.people.insert(user, person);
    }

    /// They weren't in the answer.
    pub fn miss(&mut self, user: Id) {
        self.people.remove(&user);
        self.stale.remove(&user);
        self.missing.insert(user);
    }

    /// Returns whether they came or went, as far as anybody here can tell.
    pub fn present(&mut self, presence: Presence) -> bool {
        let Some(person) = self.people.get_mut(&presence.user) else {
            return true;
        };
        if person.presence.version >= presence.version {
            return false;
        }
        let is_there = |presence: &Presence| presence.status != Status::Offline;
        let moved = is_there(&person.presence) != is_there(&presence);
        person.presence = presence;
        moved
    }

    /// A nickname, a role or a timeout is another, or they have left.
    pub fn changed(&mut self, change: MemberChange) {
        match change.member {
            Some(member) => {
                if let Some(person) = self.people.get_mut(&change.user) {
                    person.member = Some(member);
                }
                self.missing.remove(&change.user);
            }
            None => self.miss(change.user),
        }
    }

    /// Nobody knows what happened meanwhile. Whoever isn't wanted any more is forgotten.
    pub fn doubt(&mut self, is_wanted: impl Fn(&Id) -> bool) {
        self.people.retain(|user, _| is_wanted(user));
        self.stale = self.people.keys().cloned().collect();
        self.missing.clear();
    }

    /// When the next of these texts ends, in the server's time.
    pub fn next_end(&self, now: i64) -> Option<i64> {
        let texts = self
            .people
            .values()
            .filter_map(|p| p.presence.text.as_ref());
        texts
            .filter_map(|text| text.until)
            .filter(|at| *at > now)
            .min()
    }
}
