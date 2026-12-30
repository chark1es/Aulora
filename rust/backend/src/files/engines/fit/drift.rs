//! A place in a text that somebody else has changed since.
use super::super::super::edit::Refusal;
use super::{certain, moved, says};
use aulora_plain::TextEdit;
use std::ops::Range;

/// A stretch that differs, in both texts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk {
    own: Range<usize>,
    theirs: Range<usize>,
}

/// Whether a line starts there.
fn is_start(text: &str, at: usize) -> bool {
    let before = text.get(..at);
    before.is_some_and(|before| before.is_empty() || before.ends_with('\n'))
}

/// How one text became another, line by line, to find a place of the one in the other.
pub(in crate::files::engines) struct Drift(Vec<Hunk>);

impl Drift {
    pub(in crate::files::engines) fn between(own: &str, theirs: &str) -> Self {
        let lines = |text| -> Vec<&str> { str::split_inclusive(text, '\n').collect() };
        let (old, new) = (lines(own), lines(theirs));
        let map = certain(&old, &new, |line| says(line));
        let (mut hunks, mut from, mut at) = (Vec::new(), (0, 0), (0, 0));
        // `from` are lines, and `at` the bytes where they start.
        for end in 0..=old.len() {
            let to = match map.get(end) {
                Some(Some(to)) => *to,
                Some(None) => continue,
                None => new.len(),
            };
            let length = |lines: &[&str]| lines.iter().map(|line| line.len()).sum::<usize>();
            let gone = at.0 + length(&old[from.0..end]);
            let come = at.1 + length(&new[from.1..to]);
            if gone > at.0 || come > at.1 {
                hunks.push(Hunk {
                    own: at.0..gone,
                    theirs: at.1..come,
                });
            }
            let same = old.get(end).map_or(0, |line| line.len());
            (from, at) = ((end + 1, to + 1), (gone + same, come + same));
        }
        Self(hunks)
    }

    /// Whether both texts are the same.
    pub(in crate::files::engines) fn is_none(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether all of this stretch is as it was.
    fn is_kept(&self, range: &Range<usize>) -> bool {
        let mut hunks = self.0.iter();
        !hunks.any(|hunk| hunk.own.start < range.end && range.start < hunk.own.end)
    }

    /// Where an edit of the first text, `own`, goes in the other one, `theirs`. Every line that it
    /// touches has to be as it was, also the one that something is put in front of or behind.
    pub(in crate::files::engines) fn place(
        &self,
        own: &str,
        theirs: &str,
        edit: &TextEdit,
    ) -> Result<usize, Refusal> {
        const CHANGED: &str = "somebody changed the text there";
        let range = edit.start..edit.end;
        let there = self.find(&range)?;
        // What somebody put at the end can be without a break. A new line would go on with it.
        if is_start(own, edit.start) && !is_start(theirs, there) {
            return moved("somebody added a last line that has no line break");
        }
        let line = |at: usize| -> Option<Range<usize>> {
            let (before, after) = own.split_at_checked(at)?;
            let start = before.rfind('\n').map_or(0, |end| end + 1);
            let end = after.find('\n').map_or(own.len(), |end| at + end + 1);
            (start < end).then_some(start..end)
        };
        let kept = |at: Option<usize>| at.and_then(line).map(|line| self.is_kept(&line));
        let ends = |text: &str| text.ends_with('\n');
        if !range.is_empty() {
            // Without its break, a line goes on with the next one. At the end that is what somebody
            // put there, unless the last lines go as a whole.
            let is_last = edit.end == own.len();
            let is_gone = edit.text.is_empty() && is_start(own, edit.start);
            let joins = ends(&edit.seen) && !ends(&edit.text) && !(is_last && is_gone);
            let is_met = self.0.iter().any(|hunk| hunk.own.start == edit.end);
            return if joins && is_met {
                moved(CHANGED)
            } else {
                Ok(there)
            };
        }
        let at = edit.start;
        let is_start = is_start(own, at);
        // The line that it stands in, or the one that ends right before it.
        let behind = kept(if is_start {
            at.checked_sub(1)
        } else {
            Some(at)
        });
        let is_certain = if is_start {
            // Letters belong to the line that follows. Whole lines can also stand behind the
            // one before.
            let next = kept((at < own.len()).then_some(at));
            let lines = next.is_none() || ends(&edit.text);
            next == Some(true) || (lines && behind == Some(true))
        } else {
            behind == Some(true)
        };
        if is_certain || self.is_none() {
            Ok(there)
        } else {
            moved(CHANGED)
        }
    }

    /// Where a stretch that nobody else touched starts in the other text.
    pub(in crate::files::engines) fn find(&self, range: &Range<usize>) -> Result<usize, Refusal> {
        let mut last = (0, 0);
        for hunk in &self.0 {
            if hunk.own.end <= range.start {
                last = (hunk.own.end, hunk.theirs.end);
            } else if hunk.own.start >= range.end {
                break;
            } else {
                return moved("somebody changed the text there");
            }
        }
        Ok(range.start - last.0 + last.1)
    }

    /// Follows an edit that ended at `end` in the first text and made each so much longer
    /// or shorter.
    pub(in crate::files::engines) fn edited(
        &mut self,
        range: &Range<usize>,
        own: isize,
        theirs: isize,
    ) {
        for hunk in &mut self.0 {
            if hunk.own.end <= range.start {
                continue;
            }
            let by = |stretch: &Range<usize>, by: isize| {
                stretch.start.saturating_add_signed(by)..stretch.end.saturating_add_signed(by)
            };
            (hunk.own, hunk.theirs) = (by(&hunk.own, own), by(&hunk.theirs, theirs));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_a_text_is_followed_past_other_changes() {
        let (own, theirs) = ("one\ntwo\nthree\n", "zero\none\ntwo and\nthree\n");
        let mut drift = Drift::between(own, theirs);
        assert_eq!(drift.find(&(0..3)), Ok(5));
        assert_eq!(drift.find(&(8..13)), Ok(17));
        assert!(drift.find(&(5..6)).is_err());
        assert!(drift.find(&(0..14)).is_err());
        // "one" becomes "first" in both.
        drift.edited(&(0..3), 2, 2);
        assert_eq!(drift.find(&(10..15)), Ok(19));
    }

    fn put(at: usize, seen: &str, text: &str) -> TextEdit {
        TextEdit {
            start: at,
            end: at + seen.len(),
            seen: seen.into(),
            text: text.into(),
        }
    }

    #[test]
    fn what_is_put_at_an_edge_needs_a_line_that_stayed() {
        let place = |own: &str, theirs: &str, edit: TextEdit| {
            let drift = Drift::between(own, theirs);
            drift.place(own, theirs, &edit).ok()
        };
        // Letters in front of a line belong to it, and whole lines also to the one before.
        let (own, theirs) = ("one\n,10\nend\n", "one\nBob,10\nend\n");
        assert_eq!(place(own, theirs, put(4, "", "Alice")), None);
        assert_eq!(place(own, theirs, put(4, "", "new\n")), Some(4));
        assert_eq!(place(own, theirs, put(3, "", "!")), Some(3));
        assert_eq!(place(own, theirs, put(7, "", "!")), None);
        assert_eq!(place(own, theirs, put(8, "", "the ")), Some(11));
        // A line without its break goes on with the next one, which is another one now.
        assert_eq!(place(own, theirs, put(3, "\n", "")), None);
        assert_eq!(place(own, "one\nnew\n,10\nend\n", put(3, "\n", " ")), None);
        // At the end, behind what somebody added, unless the last line was changed.
        assert_eq!(place("a\n", "a\nb\n", put(2, "", "c\n")), Some(4));
        assert_eq!(place("a\n", "b\n", put(2, "", "c\n")), None);
        assert_eq!(place("a", "a\nb", put(1, "", "!")), None);
        // That has no break, so whatever comes behind it would go on with it.
        assert_eq!(place("a\n", "a\nb", put(2, "", "c\n")), None);
        assert_eq!(place("a\n", "a\nb", put(2, "", "c")), None);
        assert_eq!(place("a\n", "x\na\n", put(2, "", "c")), Some(4));
        // The last line loses its break, or goes as a whole.
        assert_eq!(place("a\nb\n", "a\nb\nc\n", put(2, "b\n", "B")), None);
        assert_eq!(place("a\nb\n", "x\na\nb\n", put(2, "b\n", "B")), Some(4));
        assert_eq!(place("a\nb\n", "a\nb\nc\n", put(3, "\n", "")), None);
        assert_eq!(place("a\nb\n", "a\nb\nc", put(2, "b\n", "")), Some(2));
        // Both began with an empty file.
        assert_eq!(place("", "a", put(0, "", "b")), None);
        assert_eq!(place("", "", put(0, "", "b")), Some(0));
    }
}
