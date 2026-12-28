//! What an iPhone's process for pushes does. iOS starts it beside the app, gives it a push and
//! half a minute, and shows what it hands back. It has no window and can't open an account's
//! store, because the app has that. So the two leave each other a file for each account, with
//! IDs and times and without content.
//!
//! It is the same [`Client`] with the same rules, and it carries out only what a push needs.

use aulora_account::{Chance, Do, Event, Now};
use aulora_api::{Id, identity::Device};
use aulora_client_notices::{Apart as Came, Outcome};

use crate::{Client, alerts::Alert, rooms::Errand, stores::Stored};

/// The files of one account, by the name that [`Alert::Ledger`] has.
pub trait Ledgers {
    /// What the app wrote last, and what this process wrote before. Empty if there is none.
    fn read(&self, owner: &str) -> [String; 2];
    /// Replaces what this process wrote before.
    fn write(&self, owner: &str, text: &str);
}

pub struct Apart<L> {
    client: Client,
    ledgers: L,
    /// Two accounts on one server are both asked, and so is every account if nobody knows the
    /// server's name.
    outcomes: Vec<Outcome>,
}

impl<L: Ledgers> Apart<L> {
    /// `kept` is what the app wrote for [`Alert::Keep`], and the push has `server` and `wake` in
    /// it. Carry out what every call returns, until [`Apart::outcome`] has something.
    pub fn new(
        (device, chance): (Device, Chance),
        (kept, zone): (&str, i32),
        ledgers: L,
        (server, wake): (&str, Option<Id>),
        now: Now,
    ) -> (Self, Vec<Do>) {
        // Nobody reads what it would say about a certificate.
        let (mut client, first) = Client::new(device, chance, "");
        client.use_notices(Some(kept), zone);
        let mut this = Self {
            client,
            ledgers,
            outcomes: vec![],
        };
        let mut out = first;
        let asked = this.client.woken(server, wake, now);
        out.extend(this.settle(asked, now));
        (this, out)
    }

    pub fn handle(&mut self, event: Event, now: Now) -> Vec<Do> {
        let out = self.client.handle(event, now);
        self.settle(out, now)
    }

    /// When to call [`Apart::tick`], by the clock that goes on.
    pub fn wake(&self) -> Option<u64> {
        self.client.wake()
    }

    pub fn tick(&mut self, now: Now) -> Vec<Do> {
        let out = self.client.tick(now);
        self.settle(out, now)
    }

    /// What came of the push. Nothing while somebody may still know more.
    pub fn outcome(&mut self) -> Option<Outcome> {
        let shown = |outcome: &Outcome| matches!(outcome, Outcome::Shown(_));
        if let Some(at) = self.outcomes.iter().position(shown) {
            return Some(self.outcomes.swap_remove(at));
        }
        let asked = self.client.asked().max(1);
        if self.outcomes.len() < asked {
            return None;
        }
        // If one couldn't be reached, there may be something.
        let unsure = self.outcomes.contains(&Outcome::Unreachable);
        Some(if unsure {
            Outcome::Unreachable
        } else {
            Outcome::Nothing
        })
    }

    fn settle(&mut self, mut out: Vec<Do>, now: Now) -> Vec<Do> {
        loop {
            let errands = self.client.errands();
            if errands.is_empty() {
                break;
            }
            for errand in errands {
                // The conversations wait for a store that never comes. Nobody looks at them.
                let Errand::Remember { account, job } = errand else {
                    continue;
                };
                let Some(owner) = self.client.owner(account).map(str::to_owned) else {
                    continue;
                };
                let [app, own] = self.ledgers.read(&owner);
                match job.run_apart(&[&app, &own]) {
                    Came::Back(back) => {
                        let stored = Stored::Remembered(back);
                        out.extend(self.client.stored(stored, now));
                    }
                    Came::Write(text) => self.ledgers.write(&owner, &text),
                    // The list belongs to the app, which has the store.
                    Came::Nothing => {}
                }
            }
        }
        // Files for messages belong to the app.
        drop(self.client.chores());
        for alert in self.client.alerts() {
            if let Alert::Done(_, outcome) = alert {
                self.outcomes.push(outcome);
            }
        }
        // Questions go without a connection. Each push would open one for every account
        // otherwise, and the server would take the person for connected.
        out.retain(|one| !matches!(one, Do::Open { .. } | Do::Frame { .. } | Do::Close { .. }));
        out
    }
}
