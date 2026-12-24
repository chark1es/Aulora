//! What the interleavings went through, so that a simulation that stops
//! interleaving fails instead of passing quietly.

use super::{Stage, scheduler::Slot};
use std::{collections::BTreeMap, sync::Mutex};

pub static REACHED: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
pub struct Seen {
    pub deaths: u64,
    counts: BTreeMap<&'static str, u64>,
}

impl Seen {
    fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    /// Look at where everyone stands before the next choice.
    pub fn note(&mut self, stuck: bool, slots: &[Slot], push: &[Stage; 3]) {
        if stuck {
            self.count("a worker waited on another's lock");
        }
        let at = |slot: &Slot| slot.park.standing().unwrap_or_default();
        let busy = |s: &&Slot| s.live() && !["", "idle", "ready"].contains(&at(s));
        if slots.iter().filter(busy).count() > 1 {
            self.count("several workers were inside a job");
        }
        let page = |s: &Slot| at(s) == "commit a changes page";
        if push.iter().any(|stage| *stage > Stage::None) && slots.iter().any(page) {
            self.count("a page was uncommitted beside an upload");
        }
    }

    /// A worker goes on from this point.
    pub fn pass(&mut self, at: &str) {
        match at {
            "recorded the pre-check" => self.count("a pre-check passed"),
            "refused the send" => self.count("a send was refused at the last look"),
            "call final chunk" => self.count("a final chunk was sent"),
            "commit the push" => self.count("a push committed"),
            "record G8" => self.count("a push ended in G8"),
            "queue the pull" => self.count("a push found another head"),
            "imported" => self.count("an import ran"),
            _ => {}
        }
    }

    pub fn add(mut self) {
        if self.deaths > 0 {
            self.counts.insert("a worker died", self.deaths);
        }
        let mut reached = REACHED.lock().unwrap();
        for (what, n) in self.counts {
            *reached.entry(what).or_default() += n;
        }
    }
}
