//! How many wakes may be under way at once. Members name the addresses, and one of them can take
//! its time with every answer. So nobody has more than a few places, and rings have their own.
//! Each server counts for itself, in memory.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const RINGS: usize = 64;
const OTHERS: usize = 128;
/// For one person, with all their devices. Whoever has more gets the next ones a moment later.
pub(super) const EACH: usize = 8;

struct Kind {
    all: Arc<Semaphore>,
    people: Arc<Mutex<HashMap<String, usize>>>,
}

fn lock(people: &Mutex<HashMap<String, usize>>) -> MutexGuard<'_, HashMap<String, usize>> {
    people.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Kind {
    fn new(most: usize) -> Self {
        Self {
            all: Arc::new(Semaphore::new(most)),
            people: Arc::default(),
        }
    }
}

pub(crate) struct Room {
    rings: Kind,
    others: Kind,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            rings: Kind::new(RINGS),
            others: Kind::new(OTHERS),
        }
    }
}

impl Room {
    fn of(&self, is_ring: bool) -> &Kind {
        if is_ring { &self.rings } else { &self.others }
    }

    /// Waits until there is a place, and says how many there are then.
    pub async fn wait(&self, is_ring: bool) -> usize {
        let all = &self.of(is_ring).all;
        // Nobody closes it.
        drop(all.acquire().await);
        all.available_permits().max(1)
    }

    /// `None` if this person has enough of them, or if all are taken.
    pub fn take(&self, is_ring: bool, user: &str) -> Option<Place> {
        let kind = self.of(is_ring);
        let one = kind.all.clone().try_acquire_owned().ok()?;
        let mut people = lock(&kind.people);
        let own = people.entry(user.to_owned()).or_default();
        if *own >= EACH {
            return None;
        }
        *own += 1;
        Some(Place {
            people: kind.people.clone(),
            user: user.to_owned(),
            _one: one,
        })
    }
}

/// The place of one request. Dropping it gives it back.
pub(crate) struct Place {
    people: Arc<Mutex<HashMap<String, usize>>>,
    user: String,
    _one: OwnedSemaphorePermit,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut people = lock(&self.people);
        if let Some(own) = people.get_mut(&self.user) {
            *own -= 1;
            if *own == 0 {
                people.remove(&self.user);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_person_never_has_all_places() {
        let room = Room::default();
        let mut places: Vec<Place> = Vec::new();
        while let Some(place) = room.take(false, "zoe") {
            places.push(place);
        }
        assert_eq!(places.len(), EACH);
        assert!(room.take(false, "mira").is_some());
        // Whoever has used them up can still be called.
        assert!(room.take(true, "zoe").is_some());
        places.pop();
        assert!(room.take(false, "zoe").is_some());
        for n in 0..OTHERS {
            places.extend(room.take(false, &format!("user-{n}")));
        }
        assert_eq!(places.len(), OTHERS);
        assert!(room.take(false, "mira").is_none());
        assert_eq!(room.wait(true).await, RINGS);
        places.clear();
        assert_eq!(room.wait(false).await, OTHERS);
        assert!(lock(&room.others.people).is_empty());
    }
}
