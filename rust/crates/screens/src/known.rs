//! What a phone knows of its workspaces: the channels, the conversations, and what people are
//! called. The messages and files that it keeps are of no use without them, so they have to be
//! there at a start without a connection too. They are sealed in the store of the account and go
//! with it. What the server says replaces all of it.

use std::collections::BTreeMap;

use aulora_account::{Accounts, Now, Remembered, Standing, Told};
use aulora_storage::MAX_DRAFT;

use crate::{
    keeping::{Keeper, What},
    sections::{Outcome, Part},
};

pub(crate) const SLOT: &str = "lists";
/// How long after a change it is written down. Much changes at once after a start.
const SOON: u64 = 3_000;
/// How long after a try that failed there is another one.
const AGAIN: u64 = 30_000;

struct Known {
    keeper: Keeper,
    /// How often the lists had changed when they were looked at last.
    seen: u64,
    /// When they are written down.
    at: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Knows(BTreeMap<u64, Known>);

/// What to write down. Nothing while the lists aren't whole: what was there before says more.
fn text(accounts: &Accounts, number: u64) -> Option<String> {
    let lists = &accounts.account(number)?.lists;
    if lists.standing() == Standing::Outside {
        // Nothing of a workspace stays after someone has left it.
        return Some(String::new());
    }
    let text = serde_json::to_string(&lists.remembered()?).ok()?;
    // The store doesn't take more, and it is far above every workspace that there is.
    (text.len() <= MAX_DRAFT).then_some(text)
}

impl Knows {
    /// What the store has said.
    pub fn back(&mut self, accounts: &mut Accounts, number: u64, what: What, now: Now) {
        let Some(known) = self.0.get_mut(&number) else {
            return;
        };
        match what {
            What::Opened(text) => {
                known.keeper.opened(&text);
                // The server can have been faster, and what this version can't read is nothing.
                if let Ok(lists) = serde_json::from_str::<Remembered>(&text) {
                    accounts.remember_lists(number, lists);
                }
                known.at.get_or_insert(now.ticks + SOON);
            }
            other => {
                if matches!(other, What::Unopened | What::Unkept(_)) {
                    known.at.get_or_insert(now.ticks + AGAIN);
                }
                // Nobody wrote any of it, and the server says it all again.
                known.keeper.hear(other, now);
            }
        }
    }
}

impl Part for Knows {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                self.0
                    .retain(|number, _| accounts.account(*number).is_some());
                for account in accounts.signed_in() {
                    self.0.entry(account.number).or_insert_with(|| {
                        let keeper = Keeper::new(account, SLOT);
                        out.errands.push(keeper.open());
                        Known {
                            keeper,
                            seen: 0,
                            at: None,
                        }
                    });
                }
            }
            // The lists that this one had are empty now, and the kept ones are better.
            Told::Left { number, .. } | Told::Lapsed { number, .. } => {
                self.0.remove(number);
            }
            _ => {}
        }
        for (number, known) in &mut self.0 {
            let changes = accounts.account(*number).map(|own| own.lists.changes());
            if let Some(changes) = changes.filter(|changes| *changes != known.seen) {
                known.seen = changes;
                known.at.get_or_insert(now.ticks + SOON);
            }
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        self.0.values().filter_map(|known| known.at).min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for (number, known) in &mut self.0 {
            if known.at.is_some_and(|at| at <= now.ticks) {
                known.at = None;
                let text = if known.keeper.is_open() {
                    text(accounts, *number)
                } else {
                    // It is asked again for what it has, also while there are no lists yet.
                    Some(String::new())
                };
                let errand = text.and_then(|text| known.keeper.write_down(text));
                out.errands.extend(errand);
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        false
    }

    fn pause(&mut self, accounts: &mut Accounts, _: Now) -> Outcome {
        let mut out = Outcome::default();
        for (number, known) in &mut self.0 {
            known.at = None;
            if let Some(text) = text(accounts, *number) {
                out.errands.extend(known.keeper.rest(text));
            }
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.0.values().any(|known| known.keeper.is_resting())
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for known in self.0.values_mut() {
            known.keeper.go_on();
        }
        Outcome::default()
    }
}
