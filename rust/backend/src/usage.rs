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
//! | Questions about a change | After a connection was lost, one for each change without an answer | They count as changes, because each writes a receipt too |
//! | Signals, such as typing | Somebody writes in one place at a time, and says so every few seconds | 20 at once, and 20 more each second. Every reader of the channel gets each of them |
//!
//! **Guests** have no account, and anybody can come as many. So all of them share what one
//! account may use of the database. One of them gets a third of it at most, and one network
//! half of it, because whoever makes up another token looks like another guest. A page waits
//! for news with one request, so three leave room for a reload and a second tab.

use crate::{
    Address, Error, Result,
    seats::{Seat, Seats},
};
use aulora_api::Id;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore},
    time::{Duration, Instant, timeout},
};

const AT_ONCE: usize = 6;
const SOCKETS: usize = 64;
const SUBSCRIPTIONS: usize = 5_000;
const CHANGES: Rate = Rate {
    burst: 1_000.0,
    per_second: 30.0,
};
const SIGNALS: Rate = Rate {
    burst: 20.0,
    per_second: 20.0,
};
const GUEST_AT_ONCE: usize = 2;
const NETWORK_AT_ONCE: usize = 3;
const WATCHES: usize = 3;
/// As long as for a connection from the pool.
const PATIENCE: Duration = Duration::from_secs(5);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// So many at once, and so many more each second.
#[derive(Clone, Copy)]
struct Rate {
    burst: f64,
    per_second: f64,
}

struct Bucket {
    rate: Rate,
    left: f64,
    at: Instant,
}

impl Bucket {
    fn full(rate: Rate, now: Instant) -> Self {
        Self {
            rate,
            left: rate.burst,
            at: now,
        }
    }

    fn refill(&mut self, now: Instant) {
        let gone = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + gone * self.rate.per_second).min(self.rate.burst);
        self.at = now;
    }

    fn is_full(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.left >= self.rate.burst
    }

    fn take(&mut self, now: Instant) -> Result<()> {
        self.refill(now);
        if self.left < 1.0 {
            // Rounded up, or the next one would come a moment too early.
            return Err(Error::rate_limited(
                (1000.0 / self.rate.per_second).ceil() as u64
            ));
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
    signals: Mutex<Bucket>,
}

impl Account {
    fn new(now: Instant) -> Self {
        Self {
            at_once: Arc::new(Semaphore::new(AT_ONCE)),
            sockets: AtomicUsize::new(0),
            subscriptions: AtomicUsize::new(0),
            changes: Mutex::new(Bucket::full(CHANGES, now)),
            signals: Mutex::new(Bucket::full(SIGNALS, now)),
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
                let rested = |bucket: &Mutex<Bucket>| lock(bucket).is_full(now);
                let is_idle = Arc::strong_count(account) == 1;
                !(is_idle && rested(&account.changes) && rested(&account.signals))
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

    /// Something that is passed on and not kept, from any socket of the account.
    pub fn signal(&self, user: &Id) -> Result<()> {
        lock(&self.of(user).signals).take(Instant::now())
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

/// What one guest is doing now. It is there for as long as they are doing something.
struct Visit {
    at_once: Arc<Semaphore>,
    /// The oldest first.
    watches: Mutex<VecDeque<Arc<Notify>>>,
}

/// Everyone who comes without an account.
pub(crate) struct Guests {
    /// Of all of them, and of each network.
    places: Seats,
    /// By the digest of their token.
    visits: Mutex<HashMap<Vec<u8>, Weak<Visit>>>,
}

impl Default for Guests {
    fn default() -> Self {
        Self {
            places: Seats::new(AT_ONCE, NETWORK_AT_ONCE),
            visits: Mutex::default(),
        }
    }
}

/// A guest's place at the database. Dropping it gives it back.
pub(crate) struct Turn {
    _place: Seat,
    _own: Option<OwnedSemaphorePermit>,
    /// Without it, the next request would begin to count anew.
    _visit: Option<Arc<Visit>>,
}

impl Guests {
    fn visit(&self, token: &[u8]) -> Arc<Visit> {
        let mut all = lock(&self.visits);
        if let Some(visit) = all.get(token).and_then(Weak::upgrade) {
            return visit;
        }
        if all.len() >= 1_024 && all.len().is_multiple_of(256) {
            all.retain(|_, visit| visit.strong_count() > 0);
        }
        let visit = Arc::new(Visit {
            at_once: Arc::new(Semaphore::new(GUEST_AT_ONCE)),
            watches: Mutex::default(),
        });
        all.insert(token.to_vec(), Arc::downgrade(&visit));
        visit
    }

    /// Take it before a connection, and never a second one while you hold it. `token` is the
    /// digest of the guest's, if this is one already.
    pub async fn turn(&self, from: &Address, token: Option<&[u8]>) -> Result<Turn> {
        let visit = token.map(|token| self.visit(token));
        let turns = async {
            // One's own first, then those of the network, so that nobody waits in the place of
            // others.
            let own = match &visit {
                Some(visit) => {
                    let own = visit.at_once.clone().acquire_owned().await;
                    Some(own.map_err(anyhow::Error::from)?)
                }
                None => None,
            };
            Ok::<_, Error>((own, self.places.take_from(from).await?))
        };
        let turns = timeout(PATIENCE, turns).await;
        let Ok(Ok((own, place))) = turns else {
            return Err(Error::busy());
        };
        Ok(Turn {
            _place: place,
            _own: own,
            _visit: visit,
        })
    }

    /// Begins to wait for news. If this guest waits too often already, the oldest has to end.
    pub fn watch(&self, token: &[u8]) -> Watching {
        let (visit, end) = (self.visit(token), Arc::new(Notify::new()));
        let mut watches = lock(&visit.watches);
        if watches.len() >= WATCHES
            && let Some(oldest) = watches.pop_front()
        {
            oldest.notify_one();
        }
        watches.push_back(end.clone());
        drop(watches);
        Watching { visit, end }
    }
}

pub(crate) struct Watching {
    visit: Arc<Visit>,
    end: Arc<Notify>,
}

impl Watching {
    /// Returns once a newer one has taken this place.
    pub async fn is_over(&self) {
        self.end.notified().await;
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut watches = lock(&self.visit.watches);
        watches.retain(|end| !Arc::ptr_eq(end, &self.end));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Code;

    #[test]
    fn a_flood_of_changes_is_slowed_down_and_normal_use_is_not() {
        let start = Instant::now();
        let mut bucket = Bucket::full(CHANGES, start);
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

    #[tokio::test]
    async fn guests_share_their_places_and_one_of_them_never_gets_all() {
        let guests = Guests::default();
        let mut turns = Vec::new();
        for _ in 0..GUEST_AT_ONCE {
            turns.extend(soon(&guests, "9.9.9.1", b"sam").await);
        }
        assert_eq!(turns.len(), GUEST_AT_ONCE);
        assert!(soon(&guests, "9.9.9.1", b"sam").await.is_none());
        for (ip, token) in [("9.9.9.2", b"kim"), ("9.9.9.3", b"lee")] {
            for _ in 0..GUEST_AT_ONCE {
                turns.extend(soon(&guests, ip, token).await);
            }
        }
        // All of them together have no more than one account.
        assert_eq!(turns.len(), AT_ONCE);
        assert!(soon(&guests, "9.9.9.4", b"new").await.is_none());
        turns.remove(0);
        let somebody = Address::new("9.9.9.5".parse().unwrap());
        turns.push(guests.turn(&somebody, None).await.unwrap());
        turns.clear();
        assert!(soon(&guests, "9.9.9.1", b"sam").await.is_some());
    }

    /// A turn for this guest, unless they have to wait for it.
    async fn soon(guests: &Guests, ip: &str, token: &[u8]) -> Option<Turn> {
        let from = Address::new(ip.parse().unwrap());
        let turn = timeout(Duration::from_millis(50), guests.turn(&from, Some(token)));
        turn.await.ok().map(Result::unwrap)
    }

    #[tokio::test]
    async fn made_up_guests_of_one_network_leave_turns_for_the_others() {
        let guests = Guests::default();
        let mut held = Vec::new();
        for n in 0..9_u8 {
            // Each has a token of its own.
            held.extend(soon(&guests, "9.9.9.9", &[n]).await);
        }
        assert_eq!(held.len(), NETWORK_AT_ONCE);
        assert!(soon(&guests, "9.9.9.1", b"sam").await.is_some());
        held.clear();
        for n in 0..9_u8 {
            // And with IPv6 also an address, out of the /48 that one customer can have.
            let ip = format!("2001:db8:1:{n:x}00::1");
            held.extend(soon(&guests, &ip, &[n]).await);
        }
        assert_eq!(held.len(), NETWORK_AT_ONCE);
        assert!(soon(&guests, "9.9.9.1", b"sam").await.is_some());
    }

    #[tokio::test]
    async fn a_new_watch_ends_the_oldest_of_the_same_guest() {
        let guests = Guests::default();
        let is_over = async |watching: &Watching| {
            let over = timeout(Duration::from_millis(50), watching.is_over());
            over.await.is_ok()
        };
        let other = guests.watch(b"kim");
        let mut own: Vec<Watching> = (0..WATCHES).map(|_| guests.watch(b"sam")).collect();
        for watching in &own {
            assert!(!is_over(watching).await);
        }
        own.push(guests.watch(b"sam"));
        assert!(is_over(&own[0]).await && !is_over(&own[1]).await);
        // One that is done leaves its place to the next.
        own.truncate(2);
        own.push(guests.watch(b"sam"));
        own.push(guests.watch(b"sam"));
        assert!(!is_over(&own[1]).await && !is_over(&other).await);
        drop((own, other));
        let kept = lock(&guests.visits);
        assert!(kept.values().all(|visit| visit.strong_count() == 0));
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
