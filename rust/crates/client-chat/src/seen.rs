//! Questions about something that can't be undone. Between the question and the yes, others can
//! change what it is about, and so can the same person in another window. So whoever asks takes
//! along what was shown, and hands it over with the yes. Where the server has the text, that is the
//! `revision` of the command. Where only this device has it, it is a [`Seen`].

use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};

/// For a yes that comes too late.
pub const CHANGED: &str = "This has changed since you were asked. Look at it again.";

/// Stands for what somebody saw when they were asked. It is small, and nobody reads the text in it.
///
/// It isn't stored with a question that is, because it would say something about the text. After a
/// restart a yes counts for nothing, and they are asked again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    #[serde(skip)]
    mark: Option<u64>,
}

impl Seen {
    /// Take it when the question appears, and not when it is answered.
    pub fn of(shown: &(impl Hash + ?Sized)) -> Self {
        let mut mark = DefaultHasher::new();
        shown.hash(&mut mark);
        Self {
            mark: Some(mark.finish()),
        }
    }

    /// Whether they would see the same now. Ask before anything is thrown away.
    pub fn is(self, shown: &(impl Hash + ?Sized)) -> bool {
        self == Self::of(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_is_only_about_what_was_shown() {
        let seen = Seen::of(&("Room 12", "Room 13"));
        assert!(seen.is(&("Room 12".to_owned(), "Room 13".to_owned())));
        assert!(!seen.is(&("Room 12", "Room 14")));
        // A question that was stored has forgotten it, and so has one that never knew.
        let stored = serde_json::to_string(&seen).unwrap();
        assert_eq!(stored, "{}");
        let restored: Seen = serde_json::from_str(&stored).unwrap();
        assert!(!restored.is(&("Room 12", "Room 13")));
    }
}
