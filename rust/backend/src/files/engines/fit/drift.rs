//! A place in a text that somebody else has changed since.
use super::super::super::edit::Refusal;
use super::{certain, moved, says};
use std::ops::Range;

/// A stretch that differs, in both texts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk {
    own: Range<usize>,
    theirs: Range<usize>,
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

    /// Where a stretch that nobody else touched starts in the other text.
    pub(in crate::files::engines) fn place(&self, range: &Range<usize>) -> Result<usize, Refusal> {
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
        assert_eq!(drift.place(&(0..3)), Ok(5));
        assert_eq!(drift.place(&(8..13)), Ok(17));
        assert!(drift.place(&(5..6)).is_err());
        assert!(drift.place(&(0..14)).is_err());
        // "one" becomes "first" in both.
        drift.edited(&(0..3), 2, 2);
        assert_eq!(drift.place(&(10..15)), Ok(19));
        // At the end of what is there, after what somebody added.
        let drift = Drift::between("a\n", "a\nb\n");
        assert_eq!(drift.place(&(2..2)), Ok(4));
    }
}
