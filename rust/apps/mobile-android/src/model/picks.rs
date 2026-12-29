//! What other apps say about the files that they hand over. That and the copy come separately, and
//! an app can take so long that nobody waits for its file any more.

use std::collections::HashMap;

/// By account and file.
type Key = (u64, u64);

pub struct Picks<T>(HashMap<Key, Option<T>>);

impl<T> Default for Picks<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> Picks<T> {
    /// A file is being copied from now on.
    pub fn begins(&mut self, key: Key) {
        self.0.insert(key, None);
    }

    /// The other app says this about it. It counts only until [`Picks::ends`].
    pub fn says(&mut self, key: Key, about: T) {
        if let Some(own) = self.0.get_mut(&key) {
            *own = Some(about);
        }
    }

    /// The copy is there, or there never will be one. Returns what the other app has said.
    pub fn ends(&mut self, key: Key) -> Option<T> {
        self.0.remove(&key).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_that_is_too_late_leaves_nothing_behind() {
        let mut picks = Picks::default();
        for key in [(1, 7), (1, 8)] {
            picks.begins(key);
        }
        picks.says((1, 7), "lake.jpg");
        assert_eq!(picks.ends((1, 7)), Some("lake.jpg"));
        // It took too long, and somebody has read that already.
        assert_eq!(picks.ends((1, 8)), None);
        picks.says((1, 8), "hut.jpg");
        assert_eq!(picks.ends((1, 8)), None);
        assert!(picks.0.is_empty());
    }
}
