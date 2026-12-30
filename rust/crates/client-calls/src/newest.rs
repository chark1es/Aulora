//! Reports of one kind that go to the server one after the other.

/// Of reports that replace each other, only one is on its way, and after it the newest. Two at once
/// can change places: the server puts one off, takes the next one, and then the older one is sent
/// again. `K` says whom they are about. What was said about somebody else holds nothing up.
pub struct Newest<K, T> {
    about: Option<K>,
    is_on_its_way: bool,
    next: Option<T>,
}

impl<K, T> Default for Newest<K, T> {
    fn default() -> Self {
        Self {
            about: None,
            is_on_its_way: false,
            next: None,
        }
    }
}

impl<K: PartialEq, T> Newest<K, T> {
    /// Gives it back if it can be sent now. Otherwise it waits for [`Self::told`].
    #[must_use]
    pub fn say(&mut self, about: K, report: T) -> Option<T> {
        if self.about.as_ref() != Some(&about) {
            *self = Self {
                about: Some(about),
                ..Self::default()
            };
        }
        if self.is_on_its_way {
            self.next = Some(report);
            return None;
        }
        self.is_on_its_way = true;
        Some(report)
    }

    /// There is an answer to the one that was sent, or nobody waits for it any longer. What to
    /// send now, if there is something newer.
    #[must_use]
    pub fn told(&mut self, about: &K) -> Option<T> {
        if self.about.as_ref() != Some(about) {
            return None;
        }
        self.is_on_its_way = self.next.is_some();
        self.next.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_goes_after_the_other_and_only_the_newest() {
        let mut all = Newest::default();
        assert_eq!(all.say("seat 7", "unmuted"), Some("unmuted"));
        assert_eq!(all.say("seat 7", "muted"), None);
        assert_eq!(all.say("seat 7", "muted, with a camera"), None);
        assert_eq!(all.told(&"seat 7"), Some("muted, with a camera"));
        // That one is on its way now.
        assert_eq!(all.say("seat 7", "unmuted"), None);
        assert_eq!(all.told(&"seat 7"), Some("unmuted"));
        assert_eq!(all.told(&"seat 7"), None);
        assert_eq!(all.say("seat 7", "muted"), Some("muted"));
        // Another seat waits for nothing of the old one, and an old answer frees nothing.
        assert_eq!(all.say("seat 8", "unmuted"), Some("unmuted"));
        assert_eq!(all.told(&"seat 7"), None);
        assert_eq!(all.say("seat 8", "muted"), None);
        assert_eq!(all.told(&"seat 8"), Some("muted"));
    }
}
