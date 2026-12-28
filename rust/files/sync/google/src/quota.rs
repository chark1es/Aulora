//! Drive's limits are for each project and each user. Requests in flight are
//! bounded by both, and once Drive says that a limit was reached, that user's next
//! ones wait. The engine's own retries come on top, five at most for each job.

use rand::Rng;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

/// The first pause after a limit, and the longest.
const PAUSE: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(16));

struct User {
    slots: Arc<Semaphore>,
    /// Nothing is sent before then.
    not_before: Instant,
    /// Limits hit in a row.
    hits: u32,
}

/// Shared by everything that uses one Google Cloud project.
pub struct Quota {
    project: Arc<Semaphore>,
    per_user: usize,
    users: Mutex<HashMap<String, User>>,
}

/// A place among the requests in flight. It ends with the request.
pub(crate) struct Slot {
    _project: OwnedSemaphorePermit,
    _user: OwnedSemaphorePermit,
}

impl Default for Quota {
    fn default() -> Self {
        Self::new(64, 8)
    }
}

impl Quota {
    /// The most requests at once, for the project and for each of its users.
    pub fn new(project: usize, per_user: usize) -> Self {
        Self {
            project: Arc::new(Semaphore::new(project.max(1))),
            per_user: per_user.max(1),
            users: Mutex::new(HashMap::new()),
        }
    }

    fn user<T>(&self, grant: &str, with: impl FnOnce(&mut User) -> T) -> T {
        let mut users = self.users.lock().unwrap_or_else(|e| e.into_inner());
        let user = users.entry(grant.to_owned()).or_insert_with(|| User {
            slots: Arc::new(Semaphore::new(self.per_user)),
            not_before: Instant::now(),
            hits: 0,
        });
        with(user)
    }

    /// Wait for a slot and for the end of a pause. Nothing if that would take
    /// longer than `until`: the request is not made.
    pub(crate) async fn enter(&self, grant: &str, until: Instant) -> Option<Slot> {
        let slots = self.user(grant, |u| u.slots.clone());
        let user = tokio::time::timeout_at(until, slots.acquire_owned());
        let user = user.await.ok()?.ok()?;
        loop {
            // The pause ends before a place of the project's is taken: whoever waits for their own
            // limit takes none from others.
            let not_before = self.user(grant, |u| u.not_before);
            if not_before >= until {
                return None;
            }
            tokio::time::sleep_until(not_before).await;
            let project = self.project.clone().acquire_owned();
            let project = tokio::time::timeout_at(until, project).await.ok()?.ok()?;
            // Another limit can have come while this waited for a place.
            if self.user(grant, |u| u.not_before) <= Instant::now() {
                return Some(Slot {
                    _project: project,
                    _user: user,
                });
            }
        }
    }

    /// Drive answered that a limit was reached. `after` is its `Retry-After`.
    pub(crate) fn limited(&self, grant: &str, after: Option<Duration>) {
        self.user(grant, |user| {
            let most = PAUSE.0.saturating_mul(1 << user.hits.min(4)).min(PAUSE.1);
            let jittered = rand::rng().random_range(Duration::ZERO..=most);
            let pause = after.map_or(jittered, |after| after.min(PAUSE.1) + jittered / 4);
            user.not_before = user.not_before.max(Instant::now() + pause);
            user.hits += 1;
        });
    }

    pub(crate) fn answered(&self, grant: &str) {
        self.user(grant, |user| user.hits = 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[tokio::test(start_paused = true)]
    async fn one_user_leaves_room_for_another() {
        let quota = Quota::new(3, 2);
        let first = quota.enter("a", soon()).await;
        let second = quota.enter("a", soon()).await;
        assert!(first.is_some() && second.is_some());
        assert!(quota.enter("a", soon()).await.is_none(), "its own limit");
        let other = quota.enter("b", soon()).await;
        assert!(other.is_some());
        assert!(quota.enter("c", soon()).await.is_none(), "the project's");
        drop(other);
        assert!(quota.enter("c", soon()).await.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_limit_pauses_that_user_alone() {
        let quota = Quota::default();
        quota.limited("a", Some(Duration::from_secs(10)));
        let start = Instant::now();
        assert!(quota.enter("b", soon()).await.is_some());
        assert_eq!(start.elapsed(), Duration::ZERO);
        assert!(quota.enter("a", soon()).await.is_some());
        assert!(start.elapsed() >= Duration::from_secs(10));
        // Too long a pause is no wait: the engine is told at once.
        quota.limited("a", Some(Duration::from_secs(600)));
        let short = Instant::now() + Duration::from_secs(1);
        assert!(quota.enter("a", short).await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn whoever_waits_for_their_limit_takes_no_place_from_others() {
        let quota = Quota::new(1, 1);
        quota.limited("a", Some(Duration::from_secs(10)));
        let start = Instant::now();
        let other = async {
            // After the first has begun to wait.
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(quota.enter("b", soon()).await.is_some());
            start.elapsed()
        };
        let (first, other) = tokio::join!(quota.enter("a", soon()), other);
        assert_eq!(other, Duration::from_secs(1));
        assert!(first.is_some() && start.elapsed() >= Duration::from_secs(10));
    }
}
