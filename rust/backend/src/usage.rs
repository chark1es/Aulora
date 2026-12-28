//! How much one account may do at the same time, so that nobody can use up the server for
//! everybody else. Each server counts for itself, in memory: a limit in the database would
//! cost the very connections that it should save.
//!
//! **How the numbers came about.** They are for one account, with all its devices and programs.
//!
//! | Limit | Normal use | Chosen |
//! | --- | --- | --- |
//! | Connections to the database at once | A desktop asks about ten questions when it starts, and each takes some milliseconds | 6 of the 32. The others wait their turn |
//! | Sockets | One for each device and each tab: ten devices, or a browser with 30 tabs | 64 |
//! | Subscriptions | A desktop in a large workspace has up to 180 for activity and some dozens for what is open | 5,000, which is 20 such devices. They cost 170 reads a second |
//! | Changes | Somebody who writes fast makes 1 a second, and sorting a board or marking everything as read some dozens at once. A program of theirs can make some thousand cards or notes | 1,000 at once, and 30 more each second. Uploads begin more slowly than that: see `throttle` in `attachments/upload.rs` |

use crate::{Error, Result};
use aulora_api::Id;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Duration, Instant, timeout},
};

const AT_ONCE: usize = 6;
const SOCKETS: usize = 64;
const SUBSCRIPTIONS: usize = 5_000;
const BURST: f64 = 1_000.0;
const PER_SECOND: f64 = 30.0;
/// As long as for a connection from the pool.
const PATIENCE: Duration = Duration::from_secs(5);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Bucket {
    left: f64,
    at: Instant,
}

impl Bucket {
    fn refill(&mut self, now: Instant) {
        let gone = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + gone * PER_SECOND).min(BURST);
        self.at = now;
    }

    fn take(&mut self, now: Instant) -> Result<()> {
        self.refill(now);
        if self.left < 1.0 {
            // Rounded up, or the next one would come a moment too early.
            return Err(Error::rate_limited((1000.0 / PER_SECOND).ceil() as u64));
        }
        self.left -= 1.0;
        Ok(())
    }
}

struct Account {
    at_once: Arc<Semaphore>,
    sockets: AtomicUsize,
    subscriptions: AtomicUsize,
    changes: Mutex<Bucket>,
}

impl Account {
    fn new(now: Instant) -> Self {
        Self {
            at_once: Arc::new(Semaphore::new(AT_ONCE)),
            sockets: AtomicUsize::new(0),
            subscriptions: AtomicUsize::new(0),
            changes: Mutex::new(Bucket {
                left: BURST,
                at: now,
            }),
        }
    }
}

/// Counts up unless that is too much.
fn add(count: &AtomicUsize, most: usize) -> bool {
    let more = |now| (now < most).then_some(now + 1);
    let added = count.try_update(Ordering::SeqCst, Ordering::SeqCst, more);
    added.is_ok()
}

/// Everyone who is doing something now, or was a moment ago.
#[derive(Default)]
pub(crate) struct Usage(Mutex<HashMap<Id, Arc<Account>>>);

impl Usage {
    fn of(&self, user: &Id) -> Arc<Account> {
        let now = Instant::now();
        let mut all = lock(&self.0);
        if let Some(account) = all.get(user) {
            return account.clone();
        }
        // Whoever has nothing open, and could begin with everything again, needs no entry.
        if all.len() >= 1_024 && all.len().is_multiple_of(256) {
            all.retain(|_, account| {
                let mut changes = lock(&account.changes);
                changes.refill(now);
                Arc::strong_count(account) > 1 || changes.left < BURST
            });
        }
        let account = Arc::new(Account::new(now));
        all.insert(user.clone(), account.clone());
        account
    }

    /// One of the account's places at the database. Take it before a connection, and never
    /// a second one while you hold it.
    pub async fn turn(&self, user: &Id) -> Result<OwnedSemaphorePermit> {
        let turn = self.of(user).at_once.clone().acquire_owned();
        match timeout(PATIENCE, turn).await {
            Ok(Ok(turn)) => Ok(turn),
            _ => Err(Error::busy()),
        }
    }

    pub fn change(&self, user: &Id) -> Result<()> {
        lock(&self.of(user).changes).take(Instant::now())
    }

    pub fn socket(&self, user: &Id) -> Result<Place> {
        let account = self.of(user);
        if !add(&account.sockets, SOCKETS) {
            // Clients try again by themselves, more and more rarely.
            return Err(Error::rate_limited(30_000));
        }
        Ok(Place {
            account,
            subscriptions: 0,
        })
    }
}

/// The place of one socket. Dropping it gives everything back.
pub(crate) struct Place {
    account: Arc<Account>,
    subscriptions: usize,
}

impl Place {
    /// Room for so many subscriptions of this socket. Says whether there is.
    pub fn subscriptions(&mut self, count: usize) -> bool {
        while self.subscriptions < count {
            if !add(&self.account.subscriptions, SUBSCRIPTIONS) {
                return false;
            }
            self.subscriptions += 1;
        }
        let fewer = self.subscriptions - count;
        let all = &self.account.subscriptions;
        all.fetch_sub(fewer, Ordering::SeqCst);
        self.subscriptions = count;
        true
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.subscriptions(0);
        self.account.sockets.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Code;

    #[test]
    fn a_flood_of_changes_is_slowed_down_and_normal_use_is_not() {
        let start = Instant::now();
        let mut bucket = Bucket {
            left: BURST,
            at: start,
        };
        // Two each second for an hour.
        for i in 0..7_200 {
            bucket.take(start + Duration::from_millis(500 * i)).unwrap();
        }
        let now = start + Duration::from_secs(4_000);
        for _ in 0..1_000 {
            bucket.take(now).unwrap();
        }
        let refused = bucket.take(now).unwrap_err();
        assert_eq!(refused.code(), Code::RateLimited);
        assert_eq!(refused.into_failure().retry_after_ms, Some(34));
        let later = now + Duration::from_millis(34);
        bucket.take(later).unwrap();
        assert!(bucket.take(later).is_err());
        // A second later there are 30 more, and not one above that.
        let later = later + Duration::from_secs(1);
        for _ in 0..30 {
            bucket.take(later).unwrap();
        }
        assert!(bucket.take(later).is_err());
    }

    #[tokio::test]
    async fn places_are_limited_for_each_account_and_come_back() {
        let usage = Usage::default();
        let (mira, theo) = (Id::new("mira").unwrap(), Id::new("theo").unwrap());
        let mut places: Vec<Place> = (0..SOCKETS).map(|_| usage.socket(&mira).unwrap()).collect();
        assert!(usage.socket(&mira).is_err());
        assert!(usage.socket(&theo).is_ok());
        assert!(places[0].subscriptions(SUBSCRIPTIONS - 10));
        assert!(places[1].subscriptions(10) && !places[1].subscriptions(11));
        assert!(places[0].subscriptions(5) && places[1].subscriptions(11));
        places.clear();
        assert!(usage.socket(&mira).is_ok());
        let account = usage.of(&mira);
        assert_eq!(account.subscriptions.load(Ordering::SeqCst), 0);
        assert_eq!(account.sockets.load(Ordering::SeqCst), 0);

        let mut turns = Vec::new();
        for _ in 0..AT_ONCE {
            turns.push(usage.turn(&mira).await.unwrap());
        }
        let next = || timeout(Duration::from_millis(50), usage.turn(&mira));
        assert!(next().await.is_err(), "it waits");
        let _theirs = usage.turn(&theo).await.unwrap();
        // One that is given back is one more, and not two.
        turns.pop();
        let _again = usage.turn(&mira).await.unwrap();
        assert!(next().await.is_err());
    }

    #[test]
    fn who_is_gone_is_forgotten_and_who_was_too_fast_is_not() {
        let usage = Usage::default();
        let fast = Id::new("fast").unwrap();
        for _ in 0..500 {
            usage.change(&fast).unwrap();
        }
        for i in 0..5_000 {
            usage.of(&Id::new(format!("user-{i}")).unwrap());
        }
        let all = lock(&usage.0);
        assert!(
            all.len() <= 1_280 && all.contains_key(&fast),
            "{}",
            all.len()
        );
    }
}
