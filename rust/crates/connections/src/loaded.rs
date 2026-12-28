//! What was asked of the server, with its age, and why there is nothing newer.

use aulora_api::{Code, Failure, github::Page};
use aulora_client_connections::github::{Named, Pages};
use serde::de::DeserializeOwned;

/// After so long, something that is looked at again is also read again.
pub(crate) const FRESH: i64 = 60_000;

fn unreadable() -> Failure {
    Failure {
        code: Code::Invalid,
        message: "This version of Aulora can’t read the server’s answer. Update it.".into(),
        retry_after_ms: None,
    }
}

pub(crate) fn parse<T: DeserializeOwned>(answer: &Result<String, Failure>) -> Result<T, Failure> {
    let answer = answer.as_ref().map_err(Clone::clone)?;
    serde_json::from_str(answer).map_err(|_| unreadable())
}

/// Whether the person may no longer see what was there.
fn hides(failure: &Failure) -> bool {
    matches!(failure.code, Code::Denied | Code::NotFound)
}

/// One thing from the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded<T> {
    value: Option<T>,
    at: Option<i64>,
    asking: Option<u64>,
    problem: Option<Failure>,
}

impl<T> Default for Loaded<T> {
    fn default() -> Self {
        Self {
            value: None,
            at: None,
            asking: None,
            problem: None,
        }
    }
}

impl<T> Loaded<T> {
    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }

    /// When the server said it. It can be from before the last start.
    pub fn at(&self) -> Option<i64> {
        self.at
    }

    pub fn is_loading(&self) -> bool {
        self.asking.is_some()
    }

    /// Why it isn't there, or why it is old.
    pub fn problem(&self) -> Option<&Failure> {
        self.problem.as_ref()
    }

    pub(crate) fn is_old(&self, now: i64) -> bool {
        !self.is_loading() && self.at.is_none_or(|at| now - at > FRESH)
    }

    /// Only the answer with this ticket counts from now on.
    pub(crate) fn asks(&mut self, ticket: Option<u64>) {
        if ticket.is_some() {
            self.asking = ticket;
            self.problem = None;
        }
    }

    /// From this device. Something newer stays.
    pub(crate) fn recall(&mut self, value: T, at: i64) {
        if self.value.is_none() {
            (self.value, self.at) = (Some(value), Some(at));
        }
    }

    pub(crate) fn waits_for(&self, ticket: u64) -> bool {
        self.asking == Some(ticket)
    }
}

impl<T: DeserializeOwned> Loaded<T> {
    /// False if nobody waits for this answer here.
    pub(crate) fn answered(
        &mut self,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: i64,
    ) -> bool {
        if !self.waits_for(ticket) {
            return false;
        }
        self.asking = None;
        match parse(answer) {
            Ok(value) => (self.value, self.at) = (Some(value), Some(now)),
            Err(failure) => {
                if hides(&failure) {
                    (self.value, self.at) = (None, None);
                }
                self.problem = Some(failure);
            }
        }
        true
    }
}

/// A list that GitHub gives page by page.
#[derive(Clone, Debug, PartialEq)]
pub struct List<T> {
    pages: Pages<T>,
    /// Which one is asked for, and with which ticket.
    asking: Option<(u64, u32)>,
    at: Option<i64>,
    problem: Option<Failure>,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self {
            pages: Pages::default(),
            asking: None,
            at: None,
            problem: None,
        }
    }
}

impl<T: Named> List<T> {
    pub fn pages(&self) -> &Pages<T> {
        &self.pages
    }

    pub fn items(&self) -> &[T] {
        self.pages.items()
    }

    /// When the first page was read.
    pub fn at(&self) -> Option<i64> {
        self.at
    }

    pub fn is_loading(&self) -> bool {
        self.asking.is_some()
    }

    pub fn problem(&self) -> Option<&Failure> {
        self.problem.as_ref()
    }

    pub(crate) fn is_old(&self, now: i64) -> bool {
        !self.is_loading() && self.at.is_none_or(|at| now - at > FRESH)
    }

    /// The next page, if nothing is on its way.
    pub(crate) fn more(&self) -> Option<u32> {
        match self.is_loading() {
            true => None,
            false => self.pages.next(),
        }
    }

    pub(crate) fn asks(&mut self, page: u32, ticket: Option<u64>) {
        if let Some(ticket) = ticket {
            self.asking = Some((ticket, page));
            self.problem = None;
        }
    }

    pub(crate) fn waits_for(&self, ticket: u64) -> bool {
        self.asking.is_some_and(|(own, _)| own == ticket)
    }

    pub(crate) fn take(&mut self, ticket: u64, page: Result<Page<T>, Failure>, now: i64) -> bool {
        let Some((_, number)) = self.asking.filter(|(own, _)| *own == ticket) else {
            return false;
        };
        self.asking = None;
        match page {
            Ok(page) => {
                let taken = self.pages.take(number, page);
                if taken && number == 1 {
                    self.at = Some(now);
                }
            }
            Err(failure) => {
                if hides(&failure) {
                    (self.pages, self.at) = (Pages::default(), None);
                }
                self.problem = Some(failure);
            }
        }
        true
    }
}

impl<T: Named + DeserializeOwned> List<T> {
    pub(crate) fn answered(
        &mut self,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: i64,
    ) -> bool {
        self.waits_for(ticket) && self.take(ticket, parse(answer), now)
    }
}

/// How many of a kind stay in memory.
const MOST: usize = 24;

/// The last things that someone looked at, so that going back shows them at once.
#[derive(Debug)]
pub(crate) struct Recent<K, T>(Vec<(K, T)>);

impl<K, T> Default for Recent<K, T> {
    fn default() -> Self {
        Self(vec![])
    }
}

impl<K: PartialEq + Clone, T: Default> Recent<K, T> {
    pub fn get(&self, key: &K) -> Option<&T> {
        let found = self.0.iter().find(|(own, _)| own == key);
        found.map(|(_, there)| there)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut T> {
        let found = self.0.iter_mut().find(|(own, _)| own == key);
        found.map(|(_, there)| there)
    }

    /// Makes it the last one that was used.
    pub fn open(&mut self, key: &K) -> &mut T {
        let entry = match self.0.iter().position(|(own, _)| own == key) {
            Some(at) => self.0.remove(at),
            None => (key.clone(), T::default()),
        };
        if self.0.len() >= MOST {
            self.0.remove(0);
        }
        self.0.push(entry);
        let last = self.0.len() - 1;
        &mut self.0[last].1
    }

    pub fn keys(&self) -> Vec<K> {
        self.0.iter().map(|(key, _)| key.clone()).collect()
    }

    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().map(|(_, there)| there)
    }
}
