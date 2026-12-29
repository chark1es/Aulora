//! What an iPhone's process for pushes does. iOS starts it beside the app, gives it a push and
//! half a minute, and shows what it hands back. It has no window and can't open an account's
//! store, because the app has that. So the two leave each other a file for each account, with
//! IDs and times and without content.
//!
//! It is the same [`Client`] with the same rules, and it carries out only what a push needs.

use aulora_account::{Chance, Do, Event, Now, Saved};
use aulora_api::{Id, identity::Device};
use aulora_client_notices::{Apart as Came, Outcome};

use crate::{
    Client,
    alerts::{Alert, chosen},
    rooms::Errand,
    stores::Stored,
};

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
    /// server's name. This is once all of them have looked.
    outcome: Option<Outcome>,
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
            outcome: None,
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

    /// What came of the push. Nothing while somebody may still know more. A notice doesn't wait
    /// for the others, because iOS shows only one and gives little time.
    pub fn outcome(&mut self) -> Option<Outcome> {
        self.outcome.take().or_else(|| self.client.found_so_far())
    }

    /// Somebody can sign out, or choose to show less, while the server is asked. Call it with what the
    /// app has written by now, right before iOS gets the outcome. If any of that is another way, or
    /// can't be read, iOS keeps the text without content.
    pub fn still(
        &self,
        outcome: Outcome,
        (saved, kept): (Option<&Saved>, Option<&str>),
    ) -> Outcome {
        let Outcome::Shown(notice) = &outcome else {
            return outcome;
        };
        let own = self.client.accounts.account(notice.account);
        let is_in = own.zip(saved).is_some_and(|(own, saved)| {
            let mut all = saved.accounts.iter();
            all.any(|one| one.lapsed.is_none() && one.is_same(&own.kept))
        });
        let is_same = kept.map(chosen).as_ref() == self.client.notice_settings();
        if is_in && is_same {
            outcome
        } else {
            Outcome::Unreachable
        }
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
                self.outcome = Some(outcome);
            }
        }
        // Questions go without a connection. Each push would open one for every account
        // otherwise, and the server would take the person for connected.
        out.retain(|one| !matches!(one, Do::Open { .. } | Do::Frame { .. } | Do::Close { .. }));
        out
    }
}
