//! What a field can undo. It keeps the changes and not whole texts, and lives
//! only as long as the field, so nothing typed outlasts it.
use crate::drafts::change;
use gpui::SharedString;
use unicode_segmentation::UnicodeSegmentation;

/// The oldest change goes first once either is passed.
const MAX_CHANGES: usize = 200;
const MAX_BYTES: usize = 1 << 20;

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
    /// The text from before the composition that is going on.
    composing: Option<SharedString>,
}

impl History {
    /// Call after every edit, with the text from before it. A composition
    /// counts as one change once it is over.
    pub(super) fn edited(&mut self, before: SharedString, after: &str, composing: bool) {
        if composing {
            self.composing.get_or_insert(before);
            return;
        }
        let before = self.composing.take().unwrap_or(before);
        let (range, inserted) = change(&before, after);
        if range.is_empty() && inserted.is_empty() {
            return;
        }
        let next = Change {
            at: range.start,
            removed: before[range].to_owned(),
            inserted: inserted.to_owned(),
        };
        self.redo.clear();
        let typed = next.typed();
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
            history.edited(pair[0].to_owned().into(), pair[1], false);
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
        history.edited("map".into(), "mapち", true);
        history.edited("mapち".into(), "mapちず", true);
        history.edited("mapちず".into(), "map地図", false);
        assert_eq!(back(&mut history, "map地図"), ["map"]);
        history.edited("map".into(), "mapち", true);
        history.edited("mapち".into(), "map", false);
        assert_eq!(history.undo("map"), None);
    }

    #[test]
    fn it_stays_small_and_forgets_the_oldest() {
        let mut history = History::default();
        let long = "x".repeat(MAX_BYTES / 2);
        for _ in 0..5 {
            history.edited("".into(), &long, false);
            history.edited(long.clone().into(), "", false);
        }
        let size: usize = history.undo.iter().map(Change::size).sum();
        assert!(size <= MAX_BYTES && !history.undo.is_empty());
        let mut history = History::default();
        for n in 0..500 {
            history.edited(format!("{n} ab").into(), &format!("{n} cdef"), false);
        }
        assert_eq!(history.undo.len(), MAX_CHANGES);
    }
}
