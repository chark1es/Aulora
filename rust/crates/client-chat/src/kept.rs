//! Which part of a channel a device has without gaps. It begins at the *floor*, and goes on to
//! the end. Only that part can be shown as it is.
use aulora_api::chat::Window;

/// Where complete history begins on this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Floor {
    /// The [`seq`](aulora_api::chat::Message::seq) of the first message.
    pub at: i64,
    /// Whether the channel begins there.
    pub whole: bool,
}

impl Floor {
    /// The one that a window with the newest messages gives. Nothing if it is empty.
    pub fn of(window: &Window) -> Option<Self> {
        Some(Self {
            at: window.messages.first()?.seq,
            whole: !window.older,
        })
    }

    /// The lower one, once the messages before the one with the seq `before` are kept too.
    /// Nothing if that page doesn't touch what is there, such as after a jump into the past:
    /// what is in between is missing, and nobody could see it.
    pub fn lowered(self, before: i64, page: &Window) -> Option<Self> {
        if before < self.at {
            return None;
        }
        let first = page.messages.first().map_or(before, |first| first.seq);
        let new = Self {
            at: self.at.min(first),
            whole: !page.older,
        };
        (new.at < self.at || new.whole).then_some(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::tests::message;

    fn page(seqs: std::ops::RangeInclusive<i64>, older: bool) -> Window {
        Window {
            messages: seqs.map(|seq| message(seq, "mira", "a")).collect(),
            older,
            newer: true,
        }
    }

    #[test]
    fn only_a_page_that_touches_the_floor_lowers_it() {
        let floor = Floor::of(&page(200..=299, true)).unwrap();
        let at = |at, whole| Some(Floor { at, whole });
        assert_eq!(Some(floor), at(200, false));
        assert_eq!(floor.lowered(200, &page(150..=199, true)), at(150, false));
        // Someone jumped to 50 and went on from there.
        assert_eq!(floor.lowered(50, &page(1..=49, false)), None);
        assert_eq!(floor.lowered(199, &page(100..=198, true)), None);
        // One that begins further up, and reaches below.
        assert_eq!(floor.lowered(210, &page(190..=209, true)), at(190, false));
        assert_eq!(floor.lowered(260, &page(210..=259, true)), None);
        // There is nothing before it.
        let nothing = Window {
            messages: vec![],
            older: false,
            newer: true,
        };
        assert_eq!(floor.lowered(200, &nothing), at(200, true));
        assert_eq!(Floor::of(&nothing), None);
    }
}
