//! What a field can undo. It keeps the changes and not whole texts, and lives
//! only as long as the field, so nothing typed outlasts it.
use crate::drafts::change;
use gpui::SharedString;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The oldest change goes first once either is passed. The latest one always
/// stays, however large it is, since taking back a paste matters most then.
const MAX_CHANGES: usize = 200;
const MAX_BYTES: usize = 1 << 20;

/// Whether a change can be part of a longer one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// From a key, and so perhaps one of many.
    Key,
    /// A paste, a cut or a deleted word, which comes back by itself.
    Whole,
}

#[derive(Debug, PartialEq)]
struct Change {
    at: usize,
    removed: String,
    inserted: String,
}

fn single(text: &str) -> bool {
    text.graphemes(true).nth(1).is_none()
}

impl Change {
    /// One key press, which joins the ones before it.
    fn typed(&self) -> bool {
        if self.inserted.is_empty() {
            single(&self.removed)
        } else {
            single(&self.inserted)
        }
    }

    /// Takes in the next key press. False if that begins a change of its own.
    fn absorb(&mut self, next: &Self) -> bool {
        if next.inserted.is_empty() && self.inserted.is_empty() {
            if next.at + next.removed.len() == self.at {
                self.at = next.at;
                self.removed.insert_str(0, &next.removed);
                return true;
            }
            if next.at == self.at {
                self.removed.push_str(&next.removed);
                return true;
            }
        } else if next.removed.is_empty() && next.at == self.at + self.inserted.len() {
            // Each word with the space after it.
            let word = self.inserted.ends_with(char::is_whitespace)
                && !next.inserted.starts_with(char::is_whitespace);
            if !word && !self.inserted.is_empty() {
                self.inserted.push_str(&next.inserted);
                return true;
            }
        }
        false
    }

    fn size(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// The last undo entry came from key presses, so the next can join it.
    typing: bool,
    /// The text from before the composition that is going on, and what of it
    /// that replaces.
    composing: Option<(SharedString, Range<usize>)>,
}

impl History {
    /// Call after every edit that isn't part of a composition: `inserted` took
    /// the place of `range` in the text from before. Two texts alone don't say
    /// that. With all of "abc" replaced by "abcd", they differ in one letter.
    pub(super) fn edited(&mut self, before: &str, range: Range<usize>, inserted: &str, kind: Kind) {
        let next = Change {
            at: range.start,
            removed: before[range].to_owned(),
            inserted: inserted.to_owned(),
        };
        if next.removed == next.inserted {
            return;
        }
        self.redo.clear();
        let typed = kind == Kind::Key && next.typed();
        let joined =
            typed && self.typing && self.undo.last_mut().is_some_and(|it| it.absorb(&next));
        if !joined {
            self.undo.push(next);
        }
        self.typing = typed;
        let mut size: usize = self.undo.iter().map(Change::size).sum();
        while self.undo.len() > MAX_CHANGES || (size > MAX_BYTES && self.undo.len() > 1) {
            size -= self.undo.remove(0).size();
        }
    }

    /// The caret or the selection moved, so what is typed next is a new change.
    pub(super) fn pause(&mut self) {
        self.typing = false;
    }

    /// A composition goes on. Only its first call counts, with the text from
    /// before it and what of that it replaces.
    pub(super) fn compose(&mut self, before: &SharedString, range: Range<usize>) {
        self.composing.get_or_insert((before.clone(), range));
    }

    /// A composition counts as one change, now that it is over. False if there
    /// was none.
    pub(super) fn composed(&mut self, after: &str) -> bool {
        let Some((before, range)) = self.composing.take() else {
            return false;
        };
        let rest = after.strip_prefix(&before[..range.start]);
        let inserted = rest.and_then(|rest| rest.strip_suffix(&before[range.end..]));
        // An input method can also change the text around it.
        let (range, inserted) =
            inserted.map_or_else(|| change(&before, after), |inserted| (range, inserted));
        self.edited(&before, range, inserted, Kind::Whole);
        true
    }

    /// The text and the caret after taking back the last change.
    pub(super) fn undo(&mut self, text: &str) -> Option<(String, usize)> {
        let last = self.undo.pop()?;
        let result = replace(text, last.at, &last.inserted, &last.removed);
        self.redo.push(last);
        self.typing = false;
        result
    }

    pub(super) fn redo(&mut self, text: &str) -> Option<(String, usize)> {
        let next = self.redo.pop()?;
        let result = replace(text, next.at, &next.removed, &next.inserted);
        self.undo.push(next);
        self.typing = false;
        result
    }
}

fn replace(text: &str, at: usize, old: &str, new: &str) -> Option<(String, usize)> {
    let tail = text.get(at..)?.strip_prefix(old)?;
    Some(([&text[..at], new, tail].concat(), at + new.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies one text after the other, as edits of one field.
    fn typed(texts: &[&str]) -> History {
        let mut history = History::default();
        for pair in texts.windows(2) {
            let (range, inserted) = change(pair[0], pair[1]);
            history.edited(pair[0], range, inserted, Kind::Key);
        }
        history
    }
    /// Every text that undo goes back to.
    fn back(history: &mut History, from: &str) -> Vec<String> {
        let mut text = from.to_owned();
        std::iter::from_fn(|| {
            text = history.undo(&text)?.0;
            Some(text.clone())
        })
        .collect()
    }

    #[test]
    fn typing_comes_back_a_word_at_a_time() {
        let texts = ["", "a", "ab", "ab ", "ab c", "ab cd"];
        let mut history = typed(&texts);
        assert_eq!(back(&mut history, "ab cd"), ["ab ", ""]);
        assert_eq!(history.redo(""), Some(("ab ".into(), 3)));
        assert_eq!(history.redo("ab "), Some(("ab cd".into(), 5)));
        assert_eq!(history.redo("ab cd"), None);
    }

    #[test]
    fn replacing_and_deleting_come_back_whole() {
        // Everything selected, then typed over.
        let mut history = typed(&["the whole draft", "x", "xy"]);
        assert_eq!(back(&mut history, "xy"), ["the whole draft"]);
        // Backspace four times, then another change.
        let mut history = typed(&["é🏔️map", "é🏔️ma", "é🏔️m", "é🏔️", "é", "🏔️"]);
        assert_eq!(back(&mut history, "🏔️"), ["é", "é🏔️map"]);
        // A paste is a change of its own.
        let mut history = typed(&["a", "ab", "ab, pasted", "ab, pasted!"]);
        let texts = back(&mut history, "ab, pasted!");
        assert_eq!(texts, ["ab, pasted", "ab", "a"]);
    }

    #[test]
    fn a_composition_is_one_change_and_a_cancelled_one_is_none() {
        let mut history = History::default();
        let map = SharedString::from("map");
        history.compose(&map, 3..3);
        history.compose(&"mapち".into(), 3..6);
        assert!(history.composed("map地図"));
        assert_eq!(back(&mut history, "map地図"), ["map"]);
        history.compose(&map, 3..3);
        assert!(history.composed("map"));
        assert_eq!(history.undo("map"), None);
        assert!(!history.composed("map"), "it is over");
        // It began over a selection, and ends in the same letter.
        history.compose(&map, 0..3);
        history.composed("mp");
        history.edited("mp", 2..2, "s", Kind::Key);
        assert_eq!(back(&mut history, "mps"), ["mp", "map"]);
    }

    #[test]
    fn a_replacement_never_joins_the_typing_before_it() {
        let mut history = typed(&["", "a", "ab", "abc"]);
        history.edited("abc", 0..3, "abcd", Kind::Whole);
        assert_eq!(back(&mut history, "abcd"), ["abc", ""]);
        // Neither does one letter from the clipboard, nor what follows it.
        let mut history = typed(&["", "a"]);
        history.edited("a", 1..1, "b", Kind::Whole);
        history.edited("ab", 2..2, "c", Kind::Key);
        assert_eq!(back(&mut history, "abc"), ["ab", "a", ""]);
        // Nor what is typed after the caret has been elsewhere.
        let mut history = typed(&["", "a"]);
        history.pause();
        history.edited("a", 1..1, "b", Kind::Key);
        assert_eq!(back(&mut history, "ab"), ["a", ""]);
    }

    #[test]
    fn it_stays_small_and_forgets_the_oldest() {
        let mut history = History::default();
        let long = "x".repeat(MAX_BYTES / 2);
        for _ in 0..5 {
            history.edited("", 0..0, &long, Kind::Whole);
            history.edited(&long, 0..long.len(), "", Kind::Whole);
        }
        let size: usize = history.undo.iter().map(Change::size).sum();
        assert!(size <= MAX_BYTES && !history.undo.is_empty());
        let mut history = History::default();
        for n in 0..500 {
            let before = format!("{n} ab");
            history.edited(&before, before.len() - 2..before.len(), "cdef", Kind::Whole);
        }
        assert_eq!(history.undo.len(), MAX_CHANGES);
        // One larger than all of it can be taken back until the next one.
        let huge = "x".repeat(2 * MAX_BYTES);
        history.edited("map", 0..3, &huge, Kind::Whole);
        assert_eq!(history.undo.len(), 1);
        assert_eq!(history.undo(&huge), Some(("map".into(), 3)));
        assert_eq!(history.redo("map").unwrap().0.len(), huge.len());
        history.edited(&huge, 0..1, "", Kind::Whole);
        assert_eq!(history.undo.len(), 1);
        assert!(history.undo[0].size() < MAX_BYTES);
    }
}
