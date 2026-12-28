//! Finds who a callback is for. Each activity is a session with a number that is
//! never used again, and each screen in it has the next number. A callback names
//! both, so one from an ended session or a replaced screen finds nobody.
//!
//! The upper half of a session's number says which class of activity it is, because each
//! class counts for itself.

use std::{cell::Cell, collections::HashMap, rc::Rc};

pub trait Numbered {
    /// The screen that the session shows now.
    fn screen(&self) -> i32;
}

pub struct Registry<T> {
    live: HashMap<i64, Rc<T>>,
    late: Cell<u64>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            live: HashMap::new(),
            late: Cell::new(0),
        }
    }
}

impl<T: Numbered> Registry<T> {
    pub fn insert(&mut self, id: i64, session: Rc<T>) {
        self.live.insert(id, session);
    }

    pub fn remove(&mut self, id: i64) -> Option<Rc<T>> {
        self.live.remove(&id)
    }

    pub fn get(&self, id: i64) -> Option<Rc<T>> {
        self.live.get(&id).cloned()
    }

    /// The session, if `screen` is still the one that it shows. Otherwise the
    /// callback came too late, which is counted.
    pub fn current(&self, id: i64, screen: i32) -> Option<Rc<T>> {
        let found = self.get(id).filter(|session| session.screen() == screen);
        if found.is_none() {
            self.late.set(self.late.get() + 1);
        }
        found
    }

    /// A finished activity can stop after its replacement has started. That is one of
    /// the same class.
    pub fn is_newest(&self, id: i64) -> bool {
        let class = |id: i64| id >> 32;
        let mut same = self.live.keys().filter(|&&other| class(other) == class(id));
        same.all(|&other| other <= id)
    }

    pub fn all(&self) -> Vec<Rc<T>> {
        self.live.values().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    /// Callbacks that found nobody. None of them did anything.
    pub fn late(&self) -> u64 {
        self.late.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Shown(Cell<i32>);
    impl Numbered for Shown {
        fn screen(&self) -> i32 {
            self.0.get()
        }
    }

    #[test]
    fn a_callback_reaches_only_the_screen_that_made_it() {
        let mut registry = Registry::default();
        let first = Rc::new(Shown(Cell::new(1)));
        registry.insert(1, first.clone());
        assert!(registry.current(1, 1).is_some());
        assert_eq!(registry.late(), 0);

        // Navigating replaces the screen.
        first.0.set(2);
        assert!(registry.current(1, 1).is_none());
        assert!(registry.current(1, 2).is_some());
        assert_eq!(registry.late(), 1);

        // A new activity can start before the old one ends.
        registry.insert(2, Rc::new(Shown(Cell::new(1))));
        assert!(!registry.is_newest(1) && registry.is_newest(2));
        // An activity of another class replaces neither.
        registry.insert(1 << 32, Rc::new(Shown(Cell::new(1))));
        assert!(!registry.is_newest(1) && registry.is_newest(2));
        assert!(registry.remove(1 << 32).is_some());
        registry.remove(1);
        assert!(registry.current(1, 2).is_none());
        assert!(registry.current(2, 1).is_some());
        assert_eq!((registry.late(), registry.len()), (2, 1));
    }

    #[test]
    fn removing_a_session_releases_it() {
        let mut registry = Registry::default();
        for id in 1..=100 {
            let session = Rc::new(Shown(Cell::new(1)));
            let watch = Rc::downgrade(&session);
            registry.insert(id, session);
            registry.remove(id);
            assert!(watch.upgrade().is_none());
        }
        assert_eq!(registry.len(), 0);
    }
}
