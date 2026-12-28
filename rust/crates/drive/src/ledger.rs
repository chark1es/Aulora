//! What is written down before anything leaves this device. Everything that somebody does has a
//! text of its own, in a [`Slot`]. A request for the server waits until the store has said that
//! the text with it is on the disk. So whatever happens then, the next start knows of it.
//!
//! Only the newest text of a slot is written. While one is on its way to the store, others wait
//! here and take each other's place, so fast typing doesn't fill the disk.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use aulora_client_files::trouble::again;

use crate::keeper::{Job, Slot, Work};

/// So many are in the store's queue at once. Others use the same store.
const AT_ONCE: usize = 8;

struct Page {
    text: Arc<str>,
    /// Goes up with every text.
    version: u64,
    /// This one is on the disk.
    done: u64,
    /// One is with the store.
    away: bool,
    queued: bool,
    /// How often the store has refused it, and when to try again.
    tries: u32,
    not_before: u64,
}

#[derive(Default)]
pub(crate) struct Ledger {
    all: BTreeMap<Slot, Page>,
    queue: VecDeque<Slot>,
    /// Which text each write has.
    away: BTreeMap<u64, (Slot, u64)>,
    last: u64,
    /// The version of the newest text, whatever slot it is for.
    newest: u64,
}

impl Ledger {
    /// Takes the newest text of a slot, or an empty one to forget it. Gives its version, for
    /// [`is_down`](Self::is_down).
    pub fn put(&mut self, slot: Slot, text: Arc<str>) -> u64 {
        let page = self.all.entry(slot.clone()).or_insert_with(|| Page {
            text: Arc::from(""),
            version: 0,
            done: 0,
            away: false,
            queued: false,
            tries: 0,
            not_before: 0,
        });
        self.newest += 1;
        page.version = self.newest;
        page.text = text;
        if !page.away && !std::mem::replace(&mut page.queued, true) {
            self.queue.push_back(slot);
        }
        page.version
    }

    /// Nothing was written there since the start: 0.
    pub fn version(&self, slot: &Slot) -> u64 {
        self.all.get(slot).map_or(0, |page| page.version)
    }

    /// Whether this version, or a newer one, is on the disk. Also if nothing is known of the
    /// slot any more: then it is over, or it was read from there.
    pub fn is_down(&self, slot: &Slot, version: u64) -> bool {
        self.all.get(slot).is_none_or(|page| page.done >= version)
    }

    fn write(&mut self, slot: Slot) -> Option<Job> {
        let page = self.all.get_mut(&slot)?;
        (page.queued, page.away) = (false, true);
        self.last += 1;
        self.away.insert(self.last, (slot.clone(), page.version));
        Some(Job(Work::Save {
            slot,
            text: page.text.clone(),
            write: self.last,
        }))
    }

    /// What the store gets now, and when to ask again if something waits for a time.
    pub fn pump(&mut self, now: u64) -> (Vec<Job>, Option<u64>) {
        let (mut jobs, mut later, mut due) = (vec![], vec![], None);
        while self.away.len() < AT_ONCE
            && let Some(slot) = self.queue.pop_front()
        {
            // Those of an account's end are gone.
            let Some(page) = self.all.get(&slot) else {
                continue;
            };
            if page.not_before > now {
                let at = page.not_before;
                due = Some(due.map_or(at, |due: u64| due.min(at)));
                later.push(slot);
                continue;
            }
            jobs.extend(self.write(slot));
        }
        self.queue.extend(later);
        (jobs, due)
    }

    /// Somebody is about to read this slot, so what waits for it goes first.
    pub fn hurry(&mut self, slot: &Slot) -> Option<Job> {
        self.all.get(slot).filter(|page| page.queued)?;
        self.queue.retain(|own| own != slot);
        self.write(slot.clone())
    }

    /// The store has written one, or couldn't.
    pub fn wrote(&mut self, write: u64, done: bool, now: u64) {
        let Some((slot, version)) = self.away.remove(&write) else {
            return;
        };
        let Some(page) = self.all.get_mut(&slot) else {
            return;
        };
        page.away = false;
        if done {
            page.done = page.done.max(version);
            (page.tries, page.not_before) = (0, 0);
        } else {
            page.tries += 1;
            page.not_before = again(page.tries, None, now);
        }
        if page.done < page.version {
            if !std::mem::replace(&mut page.queued, true) {
                self.queue.push_back(slot);
            }
        } else if page.text.is_empty() {
            self.all.remove(&slot);
        }
    }

    /// The store can't write something. It is tried again, and is nowhere but in memory.
    pub fn is_failing(&self) -> bool {
        self.all.values().any(|page| page.tries > 0)
    }

    /// Something hasn't even reached the store, so it is lost if the app ends now.
    pub fn is_behind(&self) -> bool {
        self.all.values().any(|page| page.queued)
    }

    /// These streams are erased. Whatever was to be written there isn't any more.
    pub fn purge(&mut self, streams: &[String]) {
        self.all.retain(|slot, _| !streams.contains(&slot.stream));
        self.queue.retain(|slot| !streams.contains(&slot.stream));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(name: &'static str) -> Slot {
        Slot::new("drive:work", name)
    }

    fn writes(jobs: &[Job]) -> Vec<(u64, String)> {
        let of = |job: &Job| match &job.0 {
            Work::Save { text, write, .. } => (*write, text.to_string()),
            other => panic!("{other:?}"),
        };
        jobs.iter().map(of).collect()
    }

    #[test]
    fn only_the_newest_text_waits_and_nothing_counts_before_the_store_says_so() {
        let mut ledger = Ledger::default();
        let first = ledger.put(slot("a"), "one".into());
        let jobs = writes(&ledger.pump(0).0);
        assert_eq!(jobs, [(1, "one".into())]);
        assert!(!ledger.is_down(&slot("a"), first));
        ledger.put(slot("a"), "two".into());
        let last = ledger.put(slot("a"), "three".into());
        assert!(ledger.pump(0).0.is_empty(), "one at a time");
        ledger.wrote(1, true, 0);
        assert!(ledger.is_down(&slot("a"), first) && !ledger.is_down(&slot("a"), last));
        assert_eq!(writes(&ledger.pump(0).0), [(2, "three".into())]);
        ledger.wrote(2, true, 0);
        assert!(ledger.is_down(&slot("a"), last));
        // One that is forgotten leaves nothing here.
        ledger.put(slot("a"), "".into());
        ledger.pump(0);
        ledger.wrote(3, true, 0);
        assert!(ledger.all.is_empty());
    }

    #[test]
    fn a_disk_that_refuses_is_tried_again_and_seen() {
        let mut ledger = Ledger::default();
        let version = ledger.put(slot("a"), "one".into());
        ledger.pump(0);
        ledger.wrote(1, false, 0);
        assert!(ledger.is_failing() && !ledger.is_down(&slot("a"), version));
        let (jobs, due) = ledger.pump(0);
        assert!(jobs.is_empty() && due == Some(1_000));
        assert_eq!(writes(&ledger.pump(1_000).0), [(2, "one".into())]);
        ledger.wrote(2, true, 1_000);
        assert!(!ledger.is_failing() && ledger.is_down(&slot("a"), version));
    }

    #[test]
    fn a_whole_folder_leaves_room_for_others() {
        let mut ledger = Ledger::default();
        for name in 0..100 {
            let slot = Slot::new("drive:work", name.to_string());
            ledger.put(slot, "one".into());
        }
        assert_eq!(ledger.pump(0).0.len(), AT_ONCE);
        assert!(ledger.is_behind());
        // Whoever opens one meanwhile gets what is newest.
        let last = Slot::new("drive:work", "99");
        assert!(ledger.hurry(&last).is_some() && ledger.hurry(&last).is_none());
        ledger.purge(&["drive:work".into()]);
        ledger.wrote(1, true, 0);
        assert!(ledger.pump(0).0.is_empty() && !ledger.is_behind());
    }
}
