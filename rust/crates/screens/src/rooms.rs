//! The conversations of every account that is signed in, and what their stores have to do.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Accounts, Do, Now, Told};
use aulora_api::Id;
use aulora_conversation::{Back, Conversation, Out, Say, Step, Talks};
use aulora_storage::Account as Owner;

use crate::{files::Chore, stores::Work};

/// What an app has to do with the stores, in order. [`Stores`](crate::stores::Stores) does
/// all of it.
#[derive(Debug, PartialEq)]
pub enum Errand {
    /// This account needs its store. An account that signed in again has another number, and
    /// the same store.
    Open { account: u64, owner: Owner },
    /// Hand what comes back to [`Client::stored`](crate::Client::stored).
    Run { account: u64, work: Work },
    /// The same for what this phone remembers of its notices.
    Remember {
        account: u64,
        job: aulora_client_notices::Job,
    },
    /// The server ended the session. What is stored stays, for when they are back.
    Close(u64),
    /// Someone signs out. Before the sign-in is forgotten, the store has to say that it goes, since
    /// nobody looks for it after that.
    Mark(u64),
    /// Someone signed out. Nothing of the account may stay.
    Clear(u64),
}

struct Room {
    talks: Talks,
    /// Names its store, and the folder for its copies.
    owner: String,
    /// When to call its `tick`.
    wake: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Rooms {
    rooms: BTreeMap<u64, Room>,
    /// Whose store the accounts had that are gone. Another app can still hand over a file for one.
    gone: BTreeMap<u64, String>,
    pub errands: Vec<Errand>,
    pub chores: Vec<Chore>,
    /// Those whose store can't be opened. Nobody knows what was in it.
    pub unopened: BTreeSet<u64>,
    /// What the views have to show, with the account.
    pub says: Vec<(u64, Say)>,
}

impl Rooms {
    pub fn talks(&self, account: u64) -> Option<&Talks> {
        self.rooms.get(&account).map(|room| &room.talks)
    }

    pub fn get(&self, account: u64, channel: &Id) -> Option<&Conversation> {
        self.talks(account)?.get(channel)
    }

    pub fn accounts(&self) -> Vec<u64> {
        self.rooms.keys().copied().collect()
    }

    pub fn owner(&self, account: u64) -> Option<&str> {
        self.rooms.get(&account).map(|room| room.owner.as_str())
    }

    /// The same, also for an account that is gone, to free a copy that was made for it.
    pub fn past_owner(&self, account: u64) -> Option<&str> {
        let gone = || self.gone.get(&account).map(String::as_str);
        self.owner(account).or_else(gone)
    }

    pub fn is_busy(&self) -> bool {
        self.rooms.values().any(|room| room.talks.is_busy())
    }

    pub fn stop(&mut self, account: u64, load: u64) {
        if let Some(room) = self.rooms.get_mut(&account) {
            room.talks.stop(load);
        }
    }

    /// This account's store has said which copies are still needed.
    pub fn sources(&mut self, account: u64) {
        let known = self.rooms.get(&account);
        if let Some(room) = known.filter(|_| !self.unopened.contains(&account)) {
            self.chores.push(Chore::KeepOnly {
                owner: room.owner.clone(),
                sources: room.talks.sources().map(str::to_owned).collect(),
            });
        }
    }

    /// When something wants to happen next.
    pub fn wake(&self) -> Option<u64> {
        self.rooms.values().filter_map(|room| room.wake).min()
    }

    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Vec<Do> {
        match told {
            Told::News { number, .. }
            | Told::Answer { number, .. }
            | Told::Fetched { number, .. } => {
                self.act(*number, now, |talks| talks.told(accounts, told, now))
            }
            Told::Ready { .. } | Told::SignedIn { .. } => {
                self.settle(accounts, now);
                vec![]
            }
            Told::Left { number, .. } => {
                if let Some(Room { owner, .. }) = self.rooms.remove(number) {
                    self.gone.insert(*number, owner.clone());
                    // Another sign-in to the same account goes on with them.
                    if self.rooms.values().all(|room| room.owner != owner) {
                        self.chores.push(Chore::Clear { owner });
                    }
                    self.errands.push(Errand::Clear(*number));
                }
                vec![]
            }
            // Its store stays open, with what waits to be sent, for the next sign-in or to be
            // cleared. Its connection has said already that it is over.
            Told::Lapsed { .. } => vec![],
            Told::Returned { .. }
            | Told::Version { .. }
            | Told::Unsaved
            | Told::Untold
            | Told::Undeleted { .. } => vec![],
        }
    }

    /// Gives every account its conversations, and lets go of those that another sign-in to
    /// the same account has replaced.
    fn settle(&mut self, accounts: &Accounts, now: Now) {
        for account in accounts.all() {
            let number = account.number;
            if self.rooms.contains_key(&number) {
                continue;
            }
            let kept = &account.kept;
            let Ok(owner) = Owner::new(kept.origin.as_str(), kept.user.as_str()) else {
                continue;
            };
            let account = number;
            let name = owner.storage_name();
            self.errands.push(Errand::Open { account, owner });
            let (talks, first) = Talks::new(number, kept.user.clone());
            let room = Room {
                talks,
                owner: name,
                wake: None,
            };
            self.rooms.insert(number, room);
            self.act(number, now, |_| first);
        }
        let there: BTreeSet<u64> = accounts.all().iter().map(|a| a.number).collect();
        let gone = |number: &u64| !there.contains(number);
        for number in self.rooms.keys().copied().filter(gone).collect::<Vec<_>>() {
            if let Some(Room { owner, .. }) = self.rooms.remove(&number) {
                self.gone.insert(number, owner);
            }
            // After the new one, so that the store stays open.
            self.errands.push(Errand::Close(number));
        }
    }

    /// Lets the conversations of an account decide something.
    pub fn act(
        &mut self,
        account: u64,
        now: Now,
        decide: impl FnOnce(&mut Talks) -> Step,
    ) -> Vec<Do> {
        let Some(room) = self.rooms.get_mut(&account) else {
            return vec![];
        };
        let step = decide(&mut room.talks);
        room.wake = step.wake.map(|after| now.ticks + after);
        let owner = || room.owner.clone();
        let reads = step.reads.into_iter().map(|read| Chore::Read {
            account,
            owner: owner(),
            read: read.into(),
        });
        self.chores.extend(reads);
        let parts = step.parts.into_iter();
        self.chores
            .extend(parts.map(|part| Chore::Part { account, part }));
        let frees = step.frees.into_iter().map(|source| Chore::Free {
            owner: owner(),
            source,
        });
        self.chores.extend(frees);
        let jobs = step.jobs.into_iter();
        self.errands.extend(jobs.map(|job| {
            let work = Work::Chat(job);
            Errand::Run { account, work }
        }));
        self.says
            .extend(step.says.into_iter().map(|say| (account, say)));
        step.dos
    }

    /// The same for one open conversation.
    pub fn with(
        &mut self,
        accounts: &mut Accounts,
        (account, channel): (u64, &Id),
        now: Now,
        decide: impl FnOnce(&mut Conversation, aulora_conversation::Now) -> Out,
    ) -> Vec<Do> {
        self.act(account, now, |talks| {
            talks.with(accounts, channel, now, decide)
        })
    }

    pub fn back(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        backs: Vec<Back>,
        now: Now,
    ) -> Vec<Do> {
        self.act(account, now, |talks| talks.back(accounts, backs, now))
    }

    pub fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        let over = |room: &Room| room.wake.is_some_and(|at| at <= now.ticks);
        let due = self.rooms.iter().filter(|(_, room)| over(room));
        let due: Vec<u64> = due.map(|(number, _)| *number).collect();
        let mut out = vec![];
        for number in due {
            out.extend(self.act(number, now, |talks| talks.tick(accounts, now)));
        }
        out
    }
}
