//! Whether the app shows nothing of itself in the phone's app switcher. That belongs to the phone,
//! and not to an account: whoever looks over a shoulder there sees all of them.

use crate::{Client, chat::Hint};

const ON: &str = "on";
const OFF: &str = "off";

/// Say this if the text of [`Hint::KeepHiding`] couldn't be written down.
pub const UNKEPT: &str =
    "This phone couldn’t keep that choice, so it only counts until the app ends.";

impl Client {
    /// What the app wrote down at the last [`Hint::KeepHiding`]. Nothing if there is no such file,
    /// and an empty text if there is one that can't be read. Call it before anything is drawn.
    pub fn use_hiding(&mut self, kept: Option<&str>) {
        // Whoever has such a file chose something, and it can have been this.
        self.hides = kept.is_some_and(|kept| kept != OFF);
    }

    /// Whether the app switcher may show nothing of the app now.
    pub fn hides_itself(&self) -> bool {
        self.hides
    }

    pub(crate) fn hide_itself(&mut self, on: bool) {
        self.hides = on;
        // Only the last one matters.
        self.hints
            .retain(|hint| !matches!(hint, Hint::KeepHiding(_)));
        let text = if on { ON } else { OFF };
        self.hints.push(Hint::KeepHiding(text.to_owned()));
    }
}
