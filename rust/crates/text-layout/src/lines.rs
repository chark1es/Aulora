//! Several lines of one text. Each has a [`VisualLine`] of its own, and this
//! moves between them.
use crate::{Caret, VisualLine};
use std::{ops::Range, rc::Rc};

pub struct Line {
    /// Its part of the text, without the line break that can follow.
    pub bytes: Range<usize>,
    /// Offsets count from the start of `bytes`.
    pub shape: Rc<VisualLine>,
}

impl Line {
    fn local(&self, caret: Caret) -> Caret {
        Caret {
            offset: caret.offset - self.bytes.start,
            ..caret
        }
    }
    fn global(&self, caret: Caret) -> Caret {
        Caret {
            offset: caret.offset + self.bytes.start,
            ..caret
        }
    }
    fn part(&self, range: &Range<usize>) -> Range<usize> {
        let inside = |at: usize| at.clamp(self.bytes.start, self.bytes.end) - self.bytes.start;
        inside(range.start)..inside(range.end)
    }
    fn first(&self) -> Caret {
        Caret {
            offset: self.bytes.start,
            leading: true,
        }
    }
    fn last(&self) -> Caret {
        self.bytes.end.into()
    }
}

/// A text broken into lines, at its own breaks and where it doesn't fit. Never
/// without a line.
pub struct Lines(Vec<Line>);

impl Lines {
    /// `lines` follow each other and cover the whole text, except for its line
    /// breaks, which are one byte each.
    pub fn new(lines: Vec<Line>) -> Self {
        assert!(!lines.is_empty(), "an empty text has an empty line");
        Self(lines)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Line> {
        self.0.iter()
    }

    /// The line that shows the caret. Where a line is only too long, its end and
    /// the start of the next one are the same offset, and `leading` tells them
    /// apart.
    pub fn at(&self, caret: Caret) -> usize {
        let after = self
            .0
            .partition_point(|line| line.bytes.start <= caret.offset);
        let line = after.saturating_sub(1);
        let wrapped = line > 0
            && !caret.leading
            && self.0[line].bytes.start == caret.offset
            && self.0[line - 1].bytes.end == caret.offset;
        if wrapped { line - 1 } else { line }
    }

    pub fn x(&self, caret: Caret) -> f32 {
        let line = &self.0[self.at(caret)];
        line.shape.x(line.local(caret))
    }

    /// The place nearest to `x` in a line. Above the first one that is the start
    /// of the text, and below the last one its end.
    pub fn hit(&self, line: isize, x: f32) -> Caret {
        match usize::try_from(line) {
            Err(_) => Caret::from(0),
            Ok(line) => match self.0.get(line) {
                Some(line) => line.global(line.shape.hit(x)),
                None => self.0[self.0.len() - 1].last(),
            },
        }
    }

    /// One line up or down, as near to `x` as it goes.
    pub fn vertical(&self, caret: Caret, down: bool, x: f32) -> Caret {
        let line = self.at(caret) as isize;
        self.hit(line + if down { 1 } else { -1 }, x)
    }

    /// Where the caret's own line begins or ends.
    pub fn edge(&self, caret: Caret, end: bool) -> Caret {
        let line = &self.0[self.at(caret)];
        if end { line.last() } else { line.first() }
    }

    /// Past the end of its line on screen, which is the next or the one before,
    /// depending on how it reads.
    fn cross(&self, at: usize, right: bool) -> Option<Caret> {
        let line = &self.0[at];
        if line.shape.is_rtl() == right {
            let before = &self.0[at.checked_sub(1)?];
            let landed = before.last();
            // Only too long, so both places are the same one in the text.
            let same = before.bytes.end == line.bytes.start;
            Some(if same {
                self.step(landed, right)
            } else {
                landed
            })
        } else {
            let after = self.0.get(at + 1)?;
            let landed = after.first();
            let same = after.bytes.start == line.bytes.end;
            Some(if same {
                self.step(landed, right)
            } else {
                landed
            })
        }
    }

    /// Moves over one grapheme or line break on screen.
    pub fn step(&self, caret: Caret, right: bool) -> Caret {
        let at = self.at(caret);
        let line = &self.0[at];
        let local = line.local(caret);
        let next = line.shape.step(local, right);
        if next.offset != local.offset {
            return line.global(next);
        }
        self.cross(at, right).unwrap_or(caret)
    }

    /// See [`VisualLine::start_selection`].
    pub fn start_selection(&self, caret: Caret, right: bool) -> (Caret, Caret) {
        let at = self.at(caret);
        let line = &self.0[at];
        let (anchor, focus) = line.shape.start_selection(line.local(caret), right);
        if anchor != focus {
            return (line.global(anchor), line.global(focus));
        }
        (caret, self.cross(at, right).unwrap_or(caret))
    }

    /// See [`VisualLine::extend`].
    pub fn extend(&self, range: &Range<usize>, reversed: bool, right: bool) -> Option<Caret> {
        let focus = Caret {
            offset: if reversed { range.start } else { range.end },
            leading: reversed,
        };
        let at = self.at(focus);
        let line = &self.0[at];
        let whole = line.bytes.start <= range.start && range.end <= line.bytes.end;
        if whole {
            let grown = line.shape.extend(&line.part(range), reversed, right);
            if let Some(caret) = grown {
                return Some(line.global(caret));
            }
            // In the middle of a line this is where the selection has to stop.
            let local = line.local(focus);
            if line.shape.step(local, right).offset != local.offset {
                return None;
            }
            return self.cross(at, right);
        }
        let next = self.step(focus, right);
        (next != focus).then_some(next)
    }

    /// Where an arrow key puts the caret when it ends a selection.
    pub fn end(&self, range: &Range<usize>, right: bool) -> Caret {
        let start = Caret {
            offset: range.start,
            leading: true,
        };
        let line = &self.0[self.at(start)];
        if range.end <= line.bytes.end {
            return line.global(line.shape.end(&line.part(range), right));
        }
        if line.shape.is_rtl() == right {
            start
        } else {
            range.end.into()
        }
    }

    /// What `range` covers of each line, as the line's number and the parts from
    /// left to right.
    pub fn spans(&self, range: &Range<usize>) -> Vec<(usize, Vec<Range<f32>>)> {
        self.covered(range, VisualLine::spans)
    }

    /// The same in the order of the text.
    pub fn fragments(&self, range: &Range<usize>) -> Vec<(usize, Vec<Range<f32>>)> {
        self.covered(range, VisualLine::fragments)
    }

    fn covered(
        &self,
        range: &Range<usize>,
        parts: impl Fn(&VisualLine, &Range<usize>) -> Vec<Range<f32>>,
    ) -> Vec<(usize, Vec<Range<f32>>)> {
        let lines = self.0.iter().enumerate();
        lines
            .map(|(i, line)| (i, line.part(range), line))
            .filter(|(_, part, _)| !part.is_empty())
            .map(|(i, part, line)| (i, parts(&line.shape, &part)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten units for each letter, broken at `\n` and before each `|`, which is
    /// no part of the text. Hebrew reads from the right.
    fn lines(text: &str) -> Lines {
        let mut start = 0;
        let mut all = vec![];
        for paragraph in text.split('\n') {
            for part in paragraph.split('|') {
                let count = part.chars().count();
                let place = |i: usize| {
                    if part.starts_with('א') {
                        count - 1 - i
                    } else {
                        i
                    }
                };
                let glyphs = part.char_indices().enumerate();
                let glyphs: Vec<_> = glyphs
                    .map(|(i, (at, _))| (at, 10. * place(i) as f32))
                    .collect();
                all.push(Line {
                    bytes: start..start + part.len(),
                    shape: Rc::new(VisualLine::from_glyphs(part, 10. * count as f32, &glyphs)),
                });
                start += part.len();
            }
            start += 1;
        }
        Lines::new(all)
    }

    /// Every offset that an arrow key stops at.
    fn walk(lines: &Lines, mut caret: Caret, right: bool) -> Vec<usize> {
        let mut stops = vec![caret.offset];
        loop {
            let next = lines.step(caret, right);
            if next == caret {
                return stops;
            }
            assert_ne!(next.offset, caret.offset, "a key that does nothing");
            stops.push(next.offset);
            caret = next;
        }
    }

    #[test]
    fn the_arrows_go_through_the_whole_text_and_back() {
        // One break of its own, one empty line and one that is only too long.
        let text = lines("ab\n\ncd|ef");
        let there = walk(&text, 0.into(), true);
        assert_eq!(there, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        let mut back = walk(&text, 8.into(), false);
        back.reverse();
        assert_eq!(back, there);
        // Towards the left where it reads that way. Two bytes a letter.
        let text = lines("אב\nאב");
        assert_eq!(walk(&text, 0.into(), false), [0, 2, 4, 5, 7, 9]);
    }

    #[test]
    fn a_line_that_is_too_long_has_two_places_for_one_offset() {
        let text = lines("cd|ef");
        let end = Caret::from(2);
        let start = Caret {
            leading: true,
            ..end
        };
        assert_eq!((text.at(end), text.x(end)), (0, 20.));
        assert_eq!((text.at(start), text.x(start)), (1, 0.));
        assert_eq!(text.edge(0.into(), true), end);
        assert_eq!(text.edge(4.into(), false), start);
        // A real break has two offsets.
        let text = lines("cd\nef");
        assert_eq!((text.at(2.into()), text.at(3.into())), (0, 1));
    }

    #[test]
    fn up_and_down_keep_to_the_column() {
        let text = lines("abcd\nx\nabcd");
        let down = |caret: Caret| text.vertical(caret, true, 30.);
        let middle = down(3.into());
        assert_eq!(middle.offset, 6);
        assert_eq!(down(middle).offset, 10);
        assert_eq!(down(10.into()).offset, 11, "the end of the text");
        assert_eq!(text.vertical(2.into(), false, 20.).offset, 0);
        assert_eq!(text.hit(-1, 30.).offset, 0);
        assert_eq!(text.hit(9, 0.).offset, 11);
    }

    #[test]
    fn a_selection_grows_over_a_break_and_shrinks_again() {
        let text = lines("ab\ncd");
        let (anchor, focus) = text.start_selection(2.into(), true);
        assert_eq!((anchor.offset, focus.offset), (2, 3));
        let next = text.extend(&(2..3), false, true).unwrap();
        assert_eq!(next.offset, 4);
        let back = text.extend(&(2..4), false, false).unwrap();
        assert_eq!(back.offset, 3);
        assert_eq!(text.extend(&(0..5), false, true), None);
        assert_eq!(text.end(&(1..4), true).offset, 4);
        assert_eq!(text.end(&(1..4), false).offset, 1);
        let parts = text.spans(&(1..4));
        assert_eq!(parts, [(0, vec![10.0..20.]), (1, vec![0.0..10.])]);
    }
}
