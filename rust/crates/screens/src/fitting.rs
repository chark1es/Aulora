//! What of a call has to be on the screen at once, however large the letters are: the sentences
//! about a transcript, the first people, and the way out. Both apps measure, and this decides.

use crate::calling::{Act, Call};

/// A whole point is the least that anybody could miss. Apps round each part by itself.
const NEARLY: f32 = 1.;

/// From its top to its bottom, in the window. The unit doesn't matter, as long as all of a
/// question has the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub top: f32,
    pub bottom: f32,
}

/// Whether somebody can read all of a text that needs this height. `seen` is the part of the window
/// that nothing covers, such as a call that rings.
///
/// Nobody may be heard in a call that is written down before they could read that. So a text that
/// is cut off, or that has been scrolled away, doesn't count.
pub fn can_be_read(text: Band, needed: f32, seen: Band) -> bool {
    needed > 0.
        && text.bottom - text.top + NEARLY >= needed
        && text.top + NEARLY >= seen.top
        && text.bottom <= seen.bottom + NEARLY
}

/// How much room a call has, in the same unit as its buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// Between the title and the end of the window.
    pub height: f32,
    /// What one button takes, with the space beside it.
    pub button: f32,
    /// The buttons stand beside each other, as on a phone that is held sideways.
    pub is_wide: bool,
    /// Somebody has chosen letters of the largest sizes.
    pub is_large: bool,
}

type Button = (Act, &'static str);

impl Call {
    /// Its buttons: those that stay where a thumb is, and those that scroll with the people. The
    /// rest of the call keeps at least a third of the room. If it can't, only what somebody needs
    /// in a hurry stays, and the way out. Both keep the order of [`Call::buttons`].
    pub fn placed_buttons(&self, room: Room) -> (Vec<Button>, Vec<Button>) {
        let all = self.buttons();
        let rows = if room.is_wide { 1. } else { all.len() as f32 };
        let fits = rows * room.button <= room.height * 2. / 3.;
        // A question has two answers, and nothing else to look at.
        if all.len() <= 2 || (fits && !room.is_large) {
            return (all, vec![]);
        }
        let mut is_first = true;
        all.into_iter()
            .partition(|(act, _)| std::mem::take(&mut is_first) || *act == Act::Leave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_read_only_if_all_of_it_can_be_seen() {
        let seen = Band {
            top: 100.,
            bottom: 700.,
        };
        let text = |top: f32, bottom: f32| can_be_read(Band { top, bottom }, 80., seen);
        assert!(text(100., 180.));
        // Half a point is lost when each part is rounded.
        assert!(text(99.6, 179.1));
        // Somebody has scrolled a little, or a call that rings lies on it.
        assert!(!text(80., 160.));
        // It is cut off, or reaches out of the window.
        assert!(!text(100., 150.) && !text(650., 730.));
        // Nothing is measured yet.
        let empty = Band {
            top: 100.,
            bottom: 100.,
        };
        assert!(!can_be_read(empty, 0., seen));
    }
}
