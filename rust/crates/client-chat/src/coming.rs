//! The lists of one person, which can come in pages, and what is heard of their entries
//! meanwhile.
use aulora_api::Id;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// Those without conversations.
    Channels,
    Conversations,
    /// What someone has hidden or pinned.
    Preferences,
}

/// An entry that is heard of while the pages are asked for can be missing in them, or be
/// older there.
#[derive(Default)]
struct One {
    turn: u32,
    is_on: bool,
    is_here: bool,
    heard: BTreeSet<Id>,
}

#[derive(Default)]
pub struct Coming {
    channels: One,
    conversations: One,
    preferences: One,
}

impl Coming {
    fn of(&mut self, list: List) -> &mut One {
        match list {
            List::Channels => &mut self.channels,
            List::Conversations => &mut self.conversations,
            List::Preferences => &mut self.preferences,
        }
    }

    /// Whatever was still on its way counts no more.
    pub fn begin(&mut self, list: List) -> u32 {
        let one = self.of(list);
        one.turn += 1;
        one.is_on = true;
        one.heard.clear();
        one.turn
    }

    pub fn hear(&mut self, list: List, id: &Id) {
        let one = self.of(list);
        if one.is_on {
            one.heard.insert(id.clone());
        }
    }

    /// Whether this one is still on its way, and none has begun since.
    pub fn is_awaited(&mut self, list: List, turn: u32) -> bool {
        let one = self.of(list);
        one.is_on && one.turn == turn
    }

    /// All of it is here. Returns what was heard of since it began, or `None` if another one
    /// has begun since.
    pub fn end(&mut self, list: List, turn: u32) -> Option<BTreeSet<Id>> {
        let one = self.of(list);
        (one.is_on && one.turn == turn).then(|| {
            (one.is_on, one.is_here) = (false, true);
            std::mem::take(&mut one.heard)
        })
    }

    /// Whether every channel and conversation is known. Before that, one can only be missing
    /// because it isn't here yet.
    pub fn has_all_channels(&self) -> bool {
        self.channels.is_here && self.conversations.is_here
    }

    /// This person has no lists any more, and whatever is on its way brings none back.
    pub fn leave(&mut self) {
        for list in [List::Channels, List::Conversations, List::Preferences] {
            self.begin(list);
            let one = self.of(list);
            (one.is_on, one.is_here) = (false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    #[test]
    fn what_is_heard_of_counts_until_the_list_is_here() {
        let mut coming = Coming::default();
        let old = coming.begin(List::Channels);
        coming.hear(List::Channels, &id("a"));
        // The newer list knows of that one.
        let turn = coming.begin(List::Channels);
        coming.hear(List::Channels, &id("b"));
        coming.hear(List::Preferences, &id("c"));
        assert!(!coming.is_awaited(List::Channels, old));
        assert!(coming.is_awaited(List::Channels, turn));
        assert_eq!(coming.end(List::Channels, old), None);
        let heard = coming.end(List::Channels, turn);
        assert_eq!(heard, Some(BTreeSet::from([id("b")])));
        assert_eq!(coming.end(List::Channels, turn), None);
        assert!(!coming.is_awaited(List::Channels, turn));
    }

    #[test]
    fn a_page_that_comes_after_a_removal_brings_nothing_back() {
        let mut coming = Coming::default();
        for list in [List::Channels, List::Conversations, List::Preferences] {
            let turn = coming.begin(list);
            coming.leave();
            assert_eq!(coming.end(list, turn), None, "{list:?}");
        }
        assert!(!coming.has_all_channels());
    }

    #[test]
    fn whoever_comes_back_has_all_channels_only_with_both_lists() {
        let mut coming = Coming::default();
        for _ in 0..2 {
            assert!(!coming.has_all_channels());
            let turn = coming.begin(List::Channels);
            assert!(coming.end(List::Channels, turn).is_some());
            assert!(!coming.has_all_channels());
            let turn = coming.begin(List::Conversations);
            assert!(coming.end(List::Conversations, turn).is_some());
            assert!(coming.has_all_channels());
            coming.leave();
        }
    }
}
