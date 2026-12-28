//! Wakes that were dropped because somebody was at a device, for as long as nobody can be certain
//! of that. A connection can die without a word, such as with a laptop that falls asleep, and the
//! server notices that only after more than a minute. Until then its owner seems to be there.
//!
//! What counts is when a connection was heard for the last time. Up to then its owner was there.
//! What came after that, and wasn't read, is decided once more when the connection ends.
//!
//! This is in memory and bounded, so a restart loses it, and each server process has its own.
use super::{spread, wakes::Reason};
use crate::{State, people::BEHIND_MS};
use aulora_api::{Id, notifications::NoticeKind};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Longer than a silent connection can stay unnoticed: 75 seconds, the 30 between two looks at
/// it, and what presence is behind.
const KEEP_MS: i64 = 120_000;
/// For one person, and for all together. When it is full, the oldest go first.
const EACH: usize = 20;
const ALL: usize = 50_000;
/// So many wakes one person gets at most when a connection ends in silence.
const PILE: usize = 3;
/// Whoever had the app open for this long has seen what was waiting. A device that nobody is at
/// says so as soon as it has connected.
const STAY_MS: i64 = 2_000;

/// One notice, for one person, who seemed to be there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Doubt {
    pub user: Id,
    pub notice: Id,
    pub kind: NoticeKind,
    pub reason: Reason,
    /// Whose preferences apply.
    pub place: Option<Id>,
    pub channel: Option<Id>,
    /// It names them, or is only for them.
    pub is_meant: bool,
    pub created_at: i64,
}

/// The last connection of someone that ended in silence.
struct Lost {
    heard: i64,
    at: i64,
}

#[derive(Default)]
struct Person {
    /// The oldest first.
    own: VecDeque<u64>,
    lost: Option<Lost>,
}

#[derive(Default)]
struct Kept {
    next: u64,
    /// Numbered in the order in which they came.
    all: BTreeMap<u64, Doubt>,
    people: HashMap<Id, Person>,
}

impl Kept {
    fn remove(&mut self, number: u64) -> Option<Doubt> {
        let doubt = self.all.remove(&number)?;
        if let Some(person) = self.people.get_mut(&doubt.user) {
            person.own.retain(|own| *own != number);
            if person.own.is_empty() && person.lost.is_none() {
                self.people.remove(&doubt.user);
            }
        }
        Some(doubt)
    }

    fn forget_old(&mut self, now: i64) {
        while let Some((number, oldest)) = self.all.first_key_value() {
            if oldest.created_at + KEEP_MS > now {
                return;
            }
            let number = *number;
            self.remove(number);
        }
    }

    /// Takes out what this person has, as far as it is wanted.
    fn take(&mut self, user: &Id, wanted: impl Fn(&Doubt) -> bool) -> Vec<Doubt> {
        let own = self.people.get(user).map(|person| person.own.clone());
        let own = own.into_iter().flatten();
        let wanted: Vec<u64> = own
            .filter(|number| self.all.get(number).is_some_and(&wanted))
            .collect();
        wanted
            .into_iter()
            .filter_map(|number| self.remove(number))
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Doubts(Mutex<Kept>);

impl Doubts {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps one that was dropped now. Gives it back if their connection has ended in silence
    /// meanwhile, because then nobody would ask for it any more.
    pub(super) fn keep(&self, doubt: Doubt, now: i64) -> Option<Doubt> {
        let mut kept = self.kept();
        kept.forget_old(now);
        if doubt.created_at + KEEP_MS <= now {
            return None;
        }
        let lost = kept.people.get(&doubt.user).and_then(|p| p.lost.as_ref());
        // The database believed in it until a moment ago.
        if lost.is_some_and(|lost| doubt.created_at > lost.heard && now - lost.at <= BEHIND_MS) {
            return Some(doubt);
        }
        let number = kept.next;
        kept.next += 1;
        let person = kept.people.entry(doubt.user.clone()).or_default();
        person.own.push_back(number);
        let is_too_much = person.own.len() > EACH;
        let oldest_own = person.own.front().copied().filter(|_| is_too_much);
        kept.all.insert(number, doubt);
        let oldest = kept.all.first_key_value().map(|(number, _)| *number);
        let oldest = oldest.filter(|_| kept.all.len() > ALL);
        if let Some(number) = oldest_own.or(oldest) {
            kept.remove(number);
        }
        None
    }

    /// Somebody was at a device all the time from `since` to `until`.
    pub(crate) fn was_there(&self, user: &Id, since: i64, until: i64) {
        if until - since < STAY_MS {
            return;
        }
        let mut kept = self.kept();
        kept.take(user, |doubt| doubt.created_at <= until);
        if let Some(person) = kept.people.get_mut(user) {
            person.lost = person.lost.take().filter(|lost| lost.heard > until);
            if person.own.is_empty() && person.lost.is_none() {
                kept.people.remove(user);
            }
        }
    }

    /// The device that somebody seemed to be at was heard for the last time then. Returns what
    /// has to be decided once more.
    fn lost(&self, user: &Id, heard: i64, now: i64) -> Vec<Doubt> {
        // Whoever says goodbye was there until now.
        if now - heard < STAY_MS {
            return Vec::new();
        }
        let mut kept = self.kept();
        kept.forget_old(now);
        let found = kept.take(user, |doubt| doubt.created_at > heard);
        kept.people.retain(|_, person| {
            let recent = |lost: &Lost| now - lost.at <= BEHIND_MS;
            !person.own.is_empty() || person.lost.as_ref().is_some_and(recent)
        });
        let person = kept.people.entry(user.clone()).or_default();
        person.lost = Some(Lost { heard, at: now });
        choose(found)
    }
}

/// Nobody gets a whole pile at once. The newest of each channel stands for the others there, and
/// what is meant for them goes first.
fn choose(mut found: Vec<Doubt>) -> Vec<Doubt> {
    found.sort_by_key(|doubt| (Reverse(doubt.is_meant), Reverse(doubt.created_at)));
    let mut channels = HashSet::new();
    found.retain(|doubt| {
        let channel = doubt.channel.as_ref();
        channel.is_none_or(|channel| channels.insert(channel.clone()))
    });
    found.truncate(PILE);
    found
}

/// The connection of somebody who was at that device has ended, and this was the last sign of
/// life.
pub(crate) fn ended(state: &State, user: &Id, (since, heard): (i64, i64)) {
    let doubts = state.doubts();
    doubts.was_there(user, since, heard);
    let found = doubts.lost(user, heard, state.now());
    // Without a runtime the process is ending.
    if found.is_empty() || tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move { look_again(&state, found).await });
}

/// Lets the job of each notice decide once more. A failure loses only this chance.
pub(super) async fn look_again(state: &State, found: Vec<Doubt>) {
    for doubt in &found {
        if let Err(e) = spread::again(state, doubt).await {
            if state.pool().is_closed() {
                return;
            }
            drop(e.into_failure());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn id(name: &str) -> Id {
        Id::new(name).unwrap()
    }

    /// In a channel of its own.
    fn doubt(user: &str, notice: &str, after: i64) -> Doubt {
        Doubt {
            user: id(user),
            notice: id(notice),
            kind: NoticeKind::Message,
            reason: Reason::Message,
            place: None,
            channel: Some(id(&format!("in-{notice}"))),
            is_meant: false,
            created_at: NOW + after,
        }
    }

    fn names(found: &[Doubt]) -> Vec<&str> {
        found.iter().map(|doubt| doubt.notice.as_str()).collect()
    }

    fn kept(doubts: &Doubts) -> usize {
        doubts.kept().all.len()
    }

    #[test]
    fn only_what_came_after_the_last_sign_of_life_is_in_doubt() {
        let doubts = Doubts::default();
        for (notice, after) in [("a", 1_000), ("b", 20_000), ("c", 30_000)] {
            assert_eq!(
                doubts.keep(doubt("mira", notice, after), NOW + 35_000),
                None
            );
        }
        assert_eq!(doubts.keep(doubt("theo", "a", 30_000), NOW + 35_000), None);
        // They were there from the beginning until shortly after the first one.
        doubts.was_there(&id("mira"), NOW - 60_000, NOW + 1_000);
        let found = doubts.lost(&id("mira"), NOW + 1_000, NOW + 80_000);
        assert_eq!(names(&found), ["c", "b"]);
        assert!(
            doubts
                .lost(&id("mira"), NOW + 1_000, NOW + 81_000)
                .is_empty()
        );
        assert_eq!(kept(&doubts), 1, "nothing of anybody else");
        // One that was dropped in the moment of the end isn't kept for nobody.
        let late = doubt("mira", "d", 79_000);
        assert_eq!(doubts.keep(late.clone(), NOW + 84_000), Some(late.clone()));
        assert_eq!(doubts.keep(late, NOW + 90_000), None);
    }

    #[test]
    fn whoever_says_goodbye_or_comes_back_leaves_no_doubt() {
        let doubts = Doubts::default();
        doubts.keep(doubt("mira", "a", 0), NOW + 5_000);
        // A tablet connects by itself, and says at once that nobody is there.
        doubts.was_there(&id("mira"), NOW + 10_000, NOW + 10_100);
        assert_eq!(kept(&doubts), 1);
        assert!(
            doubts
                .lost(&id("mira"), NOW + 11_000, NOW + 11_001)
                .is_empty()
        );
        assert_eq!(kept(&doubts), 1);
        doubts.was_there(&id("mira"), NOW + 10_000, NOW + 13_000);
        assert_eq!(kept(&doubts), 0);
        assert!(doubts.kept().people.is_empty());
    }

    #[test]
    fn nobody_gets_a_pile_and_what_is_meant_for_them_goes_first() {
        let mut found: Vec<Doubt> = (0..6)
            .map(|n| doubt("mira", &format!("n{n}"), n * 1_000))
            .collect();
        found[0].is_meant = true;
        // The newest of a channel stands for the others there.
        found[4].channel = found[5].channel.clone();
        assert_eq!(names(&choose(found)), ["n0", "n5", "n3"]);
        // Those without a channel are about different things.
        let mut two = vec![doubt("mira", "a", 0), doubt("mira", "b", 1)];
        for one in &mut two {
            one.channel = None;
        }
        assert_eq!(names(&choose(two)), ["b", "a"]);
    }

    #[test]
    fn it_is_bounded_and_the_oldest_go_first() {
        let doubts = Doubts::default();
        for n in 0..EACH + 5 {
            doubts.keep(doubt("mira", &format!("m{n}"), 0), NOW);
        }
        assert_eq!(kept(&doubts), EACH);
        let first = doubts.kept().all.values().next().unwrap().notice.clone();
        assert_eq!(first, id("m5"));
        for n in 0..ALL {
            doubts.keep(doubt(&format!("u{n}"), "a", 1), NOW + 1);
        }
        assert_eq!(kept(&doubts), ALL);
        let mut all = doubts.kept();
        assert!(!all.people.contains_key(&id("mira")));
        assert_eq!(all.people.len(), ALL);
        // Nothing is kept for longer than somebody can ask for it.
        all.forget_old(NOW + KEEP_MS);
        assert_eq!(all.all.len(), ALL);
        all.forget_old(NOW + 1 + KEEP_MS);
        assert!(all.all.is_empty() && all.people.is_empty());
    }
}
