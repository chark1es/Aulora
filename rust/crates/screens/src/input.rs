//! A field for a text that stays, such as a note or the title of a card, while others may
//! change the same text. The one below a conversation has rules of its own, in `chat`.
//!
//! The keyboard owns the field while it composes a word: nothing replaces or redraws its text
//! then. Whatever others wrote meanwhile waits, and both become one text afterwards.

use std::ops::Range;

use aulora_client_chat::{
    merge::{carry, follow},
    text::{from_utf16, to_utf16},
};
use aulora_client_notes::{Mark, mark};

/// Put this into the field. There is none while it has the right text already, so that a
/// keyboard which is composing is left alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fill {
    pub text: String,
    /// What is selected then, or an empty part where the caret goes, in UTF-16 units. Nothing
    /// if nobody was in the field yet.
    pub chosen: Option<Range<usize>>,
}

/// Replace this part of the field, and select that afterwards. All of it is in UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub place: Range<usize>,
    pub with: String,
    /// In the new text.
    pub chosen: Range<usize>,
}

/// For a field of one line: a break in what someone pasted becomes a blank. Do it with what
/// [`Held::wrote`] returns, and the next [`Held::fill`] brings it into the field.
pub fn one_line(text: String) -> String {
    if text.contains(['\n', '\r']) {
        text.replace("\r\n", " ").replace(['\n', '\r'], " ")
    } else {
        text
    }
}

/// What one field on the screen has, as far as the app said so. Keep it for as long as the
/// field is there.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// Nothing before the app has filled the field.
    has: Option<String>,
    /// In UTF-16 units.
    chosen: Range<usize>,
    is_composing: bool,
    /// The app has made the field anew, so there is nothing in it.
    is_empty: bool,
    /// What the next fill puts there, with its caret.
    goes: Option<(String, usize)>,
}

impl Held {
    /// The app says that the field has this `text` now, because someone typed it or because
    /// of a [`Fill`], and what is selected in it. `known` is the text as everybody else has
    /// it. Returns the text with what both of them changed. Save that, and ask for
    /// [`Held::fill`] again.
    pub fn wrote(
        &mut self,
        text: String,
        chosen: Range<usize>,
        is_composing: bool,
        known: &str,
    ) -> String {
        let both = match &self.has {
            Some(had) => carry(had, &text, known),
            // Someone was faster than the first fill.
            None => text.clone(),
        };
        self.has = Some(text);
        self.goes = None;
        self.is_empty = false;
        self.chosen = chosen;
        self.is_composing = is_composing;
        both
    }

    /// The text is this from now on, with the caret there, in UTF-16 units: someone took a
    /// name that was offered. [`Held::fill`] brings it into the field.
    pub fn goes_to(&mut self, text: String, caret: usize) {
        self.goes = Some((text, caret));
    }

    /// The app has made the field anew, such as after a rotation on Android. What was
    /// selected is selected again with the next fill.
    pub fn emptied(&mut self) {
        self.is_empty = true;
        self.is_composing = false;
    }

    /// Only the caret or the selection moved.
    pub fn chose(&mut self, chosen: Range<usize>) {
        self.chosen = chosen;
    }

    /// What is selected in the field, in bytes of the text that it has.
    pub fn chosen(&self) -> Range<usize> {
        let text = self.has.as_deref().unwrap_or_default();
        from_utf16(text, self.chosen.start)..from_utf16(text, self.chosen.end)
    }

    /// Whether the keyboard composes a word. Nothing else may change the text then.
    pub fn is_composing(&self) -> bool {
        self.is_composing
    }

    /// Marks what is selected, or takes the mark away.
    pub fn mark(&self, sign: Mark) -> Option<Change> {
        let text = self.has.as_deref().filter(|_| !self.is_composing)?;
        let chosen = self.chosen();
        let edit = mark(text, chosen.start, chosen.end, sign);
        let new = format!("{}{}{}", &text[..edit.start], edit.with, &text[edit.end..]);
        let (from, to) = edit.select;
        Some(Change {
            place: to_utf16(text, edit.start)..to_utf16(text, edit.end),
            chosen: to_utf16(&new, from)..to_utf16(&new, to),
            with: edit.with,
        })
    }

    /// What the app has to put into the field so that it shows `known`.
    pub fn fill(&self, known: &str) -> Option<Fill> {
        let is_there = !self.is_empty && self.has.as_deref() == Some(known);
        if self.is_composing || is_there {
            return None;
        }
        if let Some((text, caret)) = self.goes.as_ref().filter(|(text, _)| text == known) {
            return Some(Fill {
                text: text.clone(),
                chosen: Some(*caret..*caret),
            });
        }
        let chosen = self.has.as_deref().map(|has| {
            let chosen = follow(has, known, self.chosen());
            to_utf16(known, chosen.start)..to_utf16(known, chosen.end)
        });
        Some(Fill {
            text: known.to_owned(),
            chosen,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field that was filled with this text, with the caret there.
    fn filled(text: &str, caret: usize) -> Held {
        let mut held = Held::default();
        let fill = held.fill(text).unwrap();
        assert_eq!((fill.text.as_str(), fill.chosen), (text, None));
        assert_eq!(held.wrote(text.into(), caret..caret, false, text), text);
        assert_eq!(held.fill(text), None);
        held
    }

    #[test]
    fn typing_is_never_answered_with_a_fill() {
        let mut held = filled("maps", 4);
        let mut known = "maps".to_owned();
        for typed in ["maps ", "maps a", "maps and rope", "map", ""] {
            let units = typed.len();
            known = held.wrote(typed.into(), units..units, false, &known);
            assert_eq!(known, typed);
            assert_eq!(held.fill(&known), None);
        }
    }

    #[test]
    fn the_caret_goes_behind_a_name_that_someone_took() {
        let mut held = filled("ask @mi soon", 7);
        held.goes_to("ask @Mira soon".into(), 9);
        let fill = held.fill("ask @Mira soon").unwrap();
        assert_eq!(fill.chosen, Some(9..9));
        held.wrote("ask @Mira soon".into(), 9..9, false, "ask @Mira soon");
        assert_eq!(held.fill("ask @Mira soon"), None);
        // Somebody else was faster, and then it is like any other text.
        held.goes_to("ask @Mira".into(), 9);
        assert_eq!(held.fill("ask @Mira now").unwrap().chosen, Some(9..9));
    }

    #[test]
    fn a_field_that_was_made_anew_gets_its_text_and_its_selection_back() {
        let mut held = filled("bring maps", 0);
        held.chose(6..10);
        held.emptied();
        let fill = held.fill("bring maps").unwrap();
        assert_eq!(
            (fill.text.as_str(), fill.chosen),
            ("bring maps", Some(6..10))
        );
        held.wrote("bring maps".into(), 6..10, false, "bring maps");
        assert_eq!(held.fill("bring maps"), None);
    }

    #[test]
    fn what_others_write_comes_in_around_the_caret() {
        let held = filled("bring 🌲 maps", 13);
        let fill = held.fill("please bring 🌲 maps").unwrap();
        // The tree counts as two.
        assert_eq!(fill.chosen, Some(20..20));
        let mut held = filled("bring maps", 0);
        held.chose(6..10);
        let fill = held.fill("bring two maps").unwrap();
        assert_eq!(fill.chosen, Some(10..14));
    }

    #[test]
    fn a_line_break_does_not_stay_in_a_field_of_one_line() {
        let mut held = filled("Trip", 4);
        let known = one_line(held.wrote("Trip\r\nto\nAlps".into(), 13..13, false, "Trip"));
        assert_eq!(known, "Trip to Alps");
        let fill = held.fill(&known).unwrap();
        assert_eq!((fill.text, fill.chosen), (known.clone(), Some(12..12)));
        held.wrote(known.clone(), 12..12, false, &known);
        assert_eq!(held.fill(&known), None);
    }

    #[test]
    fn a_mark_goes_around_what_is_selected() {
        let mut held = filled("🌲 bring maps", 0);
        held.chose(3..8);
        let bold = held.mark(Mark::Bold).unwrap();
        assert_eq!((bold.place, bold.with.as_str()), (3..8, "**bring**"));
        assert_eq!(bold.chosen, 5..10);
        held.wrote("🌲 bring maps".into(), 3..8, true, "🌲 bring maps");
        assert_eq!(held.mark(Mark::Bold), None);
    }

    #[test]
    fn a_word_that_is_being_composed_stays_in_the_field() {
        let mut held = filled("maps", 4);
        let composing = held.wrote("maps ち".into(), 6..6, true, "maps");
        assert_eq!(composing, "maps ち");
        // Somebody writes before it, and the field isn't touched.
        let known = "two maps ち";
        assert_eq!(held.fill(known), None);
        assert!(held.is_composing());
        let known = held.wrote("maps ちず".into(), 7..7, true, known);
        assert_eq!(known, "two maps ちず");
        assert_eq!(held.fill(&known), None);
        // The word is done, and both are there.
        let known = held.wrote("maps 地図".into(), 7..7, false, &known);
        assert_eq!(known, "two maps 地図");
        let fill = held.fill(&known).unwrap();
        assert_eq!((fill.text, fill.chosen), (known, Some(11..11)));
    }
}
