//! What someone searched for last in a workspace, so that they don't have to type it again. It
//! says a lot about them, so it is sealed in the store of the account and goes with it.

use std::collections::BTreeMap;

use aulora_account::{Accounts, Now, Told};

use crate::{
    keeping::{Keeper, What},
    sections::{Outcome, Part, is_outside},
};

pub(crate) const SLOT: &str = "searches";
/// How many there are at most.
const MOST: usize = 6;
/// Shorter ones, in characters, aren't worth it, and longer ones are something else.
const LENGTHS: std::ops::RangeInclusive<usize> = 2..=100;

struct Recent {
    /// The last one first.
    words: Vec<String>,
    keeper: Keeper,
    /// Somebody has cleared them before the store could say what an earlier run had. Then that is
    /// cleared too.
    is_cleared: bool,
}

impl Recent {
    fn text(&self) -> String {
        if self.words.is_empty() {
            return String::new();
        }
        serde_json::to_string(&self.words).unwrap_or_default()
    }

    fn changed(&mut self, now: Now) {
        let text = self.text();
        self.keeper.remember(&text, now);
    }
}

#[derive(Default)]
pub(crate) struct Searches(BTreeMap<u64, Recent>);

impl Searches {
    pub fn of(&self, account: u64) -> &[String] {
        self.0.get(&account).map_or(&[], |recent| &recent.words)
    }

    pub fn remember(&mut self, account: u64, words: &str, now: Now) {
        let words = words.trim();
        let Some(recent) = self.0.get_mut(&account) else {
            return;
        };
        if !LENGTHS.contains(&words.chars().count()) {
            return;
        }
        recent.words.retain(|old| old != words);
        recent.words.insert(0, words.to_owned());
        recent.words.truncate(MOST);
        recent.changed(now);
    }

    pub fn forget(&mut self, account: u64, now: Now) {
        if let Some(recent) = self.0.get_mut(&account) {
            recent.words.clear();
            recent.is_cleared |= !recent.keeper.is_open();
            recent.changed(now);
        }
    }

    /// What the store has said. Returns what the person has to know of it.
    pub fn back(&mut self, account: u64, what: What, now: Now) -> Option<String> {
        let recent = self.0.get_mut(&account)?;
        match what {
            What::Opened(text) => {
                // What this version can't read counts as nothing.
                let mut kept: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
                if std::mem::take(&mut recent.is_cleared) {
                    kept.clear();
                }
                for words in kept {
                    if !recent.words.contains(&words) {
                        recent.words.push(words);
                    }
                }
                recent.words.truncate(MOST);
                recent.keeper.opened(&text);
                recent.changed(now);
                None
            }
            other => recent.keeper.hear(other, now),
        }
    }
}

impl Part for Searches {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let there: Vec<u64> = accounts.signed_in().map(|one| one.number).collect();
                self.0.retain(|number, _| there.contains(number));
                for account in accounts.signed_in() {
                    self.0.entry(account.number).or_insert_with(|| {
                        let keeper = Keeper::new(account, SLOT);
                        out.errands.push(keeper.open());
                        Recent {
                            words: vec![],
                            keeper,
                            is_cleared: false,
                        }
                    });
                }
            }
            Told::Left { number, .. } => {
                self.0.remove(number);
            }
            // They were about a workspace that this person has no place in any more.
            Told::News { number, .. } if is_outside(accounts, *number) => {
                self.forget(*number, now);
            }
            _ => {}
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        self.0
            .values()
            .filter_map(|recent| recent.keeper.wake())
            .min()
    }

    fn tick(&mut self, _: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for recent in self.0.values_mut() {
            if recent.keeper.is_due(now) {
                let text = recent.text();
                out.errands.extend(recent.keeper.write_down(text));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        false
    }

    fn pause(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        let mut out = Outcome::default();
        for recent in self.0.values_mut() {
            let text = recent.text();
            out.errands.extend(recent.keeper.rest(text));
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.0.values().any(|recent| recent.keeper.is_resting())
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for recent in self.0.values_mut() {
            recent.keeper.go_on();
        }
        Outcome::default()
    }
}
