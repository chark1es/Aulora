//! Caret, hit and selection geometry for one shaped line of mixed-direction text.
//!
//! GPUI 0.3 keeps glyph positions and source offsets but drops the bidi levels,
//! and its own index lookups assume that x grows with the byte offset. This reads
//! the order the platform shaper chose back from those positions. It never
//! reorders text itself.
mod heights;
mod lines;
pub use heights::{HeightCache, RowKey, RowLayout};
pub use lines::{Line, Lines};
use std::ops::Range;
use unicode_bidi::{BidiClass, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

/// A byte offset and the grapheme that draws it. Where the direction changes,
/// the end of one grapheme and the start of the next are in different places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub offset: usize,
    /// Draw at the start of the following grapheme, not the end of the previous.
    pub leading: bool,
}

impl From<usize> for Caret {
    fn from(offset: usize) -> Self {
        Self {
            offset,
            leading: false,
        }
    }
}

struct Grapheme {
    bytes: Range<usize>,
    left: f32,
    right: f32,
    rtl: bool,
    /// Position from the left, in graphemes.
    rank: usize,
}

/// The glyphs a shaper produced for one source offset.
struct Cluster {
    start: usize,
    left: f32,
    right: f32,
    rtl: bool,
    rank: usize,
}

#[derive(Default)]
pub struct VisualLine {
    graphemes: Vec<Grapheme>,
    /// Grapheme indices from left to right.
    order: Vec<usize>,
}

/// The direction a character sets by itself: `true` for right-to-left, `None`
/// for one that follows its surroundings. Arabic digits run left to right.
fn direction(c: char) -> Option<bool> {
    match bidi_class(c) {
        BidiClass::L | BidiClass::AN | BidiClass::EN => Some(false),
        BidiClass::R | BidiClass::AL => Some(true),
        _ => None,
    }
}

/// Shaped clusters in source order. `glyphs` holds the source offset and x
/// position of each glyph, in the order the shaper returned them.
fn clusters(text: &str, width: f32, glyphs: &[(usize, f32)]) -> Vec<Cluster> {
    // cosmic-text returns a right-to-left paragraph from its right edge. A mark
    // can also sit left of its own base, which says nothing about the line.
    let descending = match (glyphs.first(), glyphs.last()) {
        (Some(first), Some(last)) => first.0 != last.0 && first.1 > last.1,
        _ => false,
    };
    let mut clusters: Vec<Cluster> = vec![];
    for &(start, x) in glyphs {
        match clusters.last_mut() {
            // Marks share their base's offset. The base comes first when both
            // the line and the text run left to right, otherwise take the
            // leftmost glyph.
            Some(last) if last.start == start => {
                let first = text.get(start..).and_then(|rest| rest.chars().next());
                if descending || first.and_then(direction) == Some(true) {
                    last.left = last.left.min(x);
                }
            }
            _ => clusters.push(Cluster {
                start,
                left: x,
                right: x,
                rtl: false,
                rank: 0,
            }),
        }
    }
    if clusters.is_empty() {
        clusters.push(Cluster {
            start: 0,
            left: 0.,
            right: 0.,
            rtl: false,
            rank: 0,
        });
    }
    // The sort is stable, so clusters with no width keep their place.
    if descending {
        clusters.reverse();
    }
    clusters.sort_by(|a, b| a.left.total_cmp(&b.left));
    let mut right = width;
    for (rank, cluster) in clusters.iter_mut().enumerate().rev() {
        cluster.rank = rank;
        cluster.right = right.max(cluster.left);
        right = cluster.left;
    }
    clusters.sort_by_key(|cluster| cluster.start);
    clusters.dedup_by_key(|cluster| cluster.start);
    clusters[0].start = 0;
    set_directions(text, &mut clusters);
    clusters
}

/// Neighbors in the source that are also neighbors on screen show which way
/// their text runs. This settles spaces, punctuation, emoji and overrides.
fn set_directions(text: &str, clusters: &mut [Cluster]) {
    let ends = clusters.iter().skip(1).map(|c| c.start).chain([text.len()]);
    let own: Vec<_> = clusters
        .iter()
        .zip(ends)
        .map(|(c, end)| text.get(c.start..end)?.chars().find_map(direction))
        .collect();
    let base = text
        .chars()
        .filter(|c| !c.is_numeric())
        .find_map(direction)
        .unwrap_or(false);
    let ranks: Vec<_> = clusters.iter().map(|c| c.rank).collect();
    let shown = |first: usize, second: usize| {
        if ranks[first] + 1 == ranks[second] {
            Some(false)
        } else if ranks[second] + 1 == ranks[first] {
            Some(true)
        } else {
            None
        }
    };
    // A lone word in the other direction also touches its neighbors, so only
    // trust text of the same kind, or any neighbor of a neutral.
    let related = |i: usize, other: usize| own[i].is_none() || own[i] == own[other];
    for (i, cluster) in clusters.iter_mut().enumerate() {
        let next = (i + 1 < own.len() && related(i, i + 1))
            .then(|| shown(i, i + 1))
            .flatten();
        let previous = (i > 0 && related(i, i - 1))
            .then(|| shown(i - 1, i))
            .flatten();
        cluster.rtl = next.or(previous).or(own[i]).unwrap_or(base);
    }
}

impl VisualLine {
    /// Coordinates use the platform shaper's logical units. Each pair holds
    /// a UTF-8 source offset and the glyph's horizontal position.
    pub fn from_glyphs(text: &str, width: f32, glyphs: &[(usize, f32)]) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let clusters = clusters(text, width, glyphs);
        let owner = |byte: usize| clusters.partition_point(|c| c.start <= byte) - 1;
        let mut shares = vec![0_usize; clusters.len()];
        for (start, _) in text.grapheme_indices(true) {
            shares[owner(start)] += 1;
        }
        let mut graphemes = vec![];
        let mut keys = vec![];
        let mut previous = None;
        let mut nth = 0;
        for (start, grapheme) in text.grapheme_indices(true) {
            let bytes = start..start + grapheme.len();
            let first = owner(bytes.start);
            let last = owner(bytes.end - 1);
            nth = if previous == Some(first) { nth + 1 } else { 0 };
            previous = Some(first);
            let cluster = &clusters[first];
            let (mut left, mut right, mut rank) = (cluster.left, cluster.right, cluster.rank);
            let mut slot = 0;
            if first == last && shares[first] > 1 {
                // A ligature draws several graphemes. Give each an equal part.
                slot = if cluster.rtl {
                    shares[first] - 1 - nth
                } else {
                    nth
                };
                let part = (right - left) / shares[first] as f32;
                left += part * slot as f32;
                right = left + part;
            }
            // A font without a joined emoji draws its parts side by side.
            for part in &clusters[first + 1..=last] {
                left = left.min(part.left);
                right = right.max(part.right);
                rank = rank.min(part.rank);
            }
            keys.push((rank, slot));
            graphemes.push(Grapheme {
                bytes,
                left,
                right,
                rtl: cluster.rtl,
                rank: 0,
            });
        }
        let mut order: Vec<_> = (0..graphemes.len()).collect();
        order.sort_by_key(|&i| keys[i]);
        for (rank, &i) in order.iter().enumerate() {
            graphemes[i].rank = rank;
        }
        Self { graphemes, order }
    }

    /// A line that shows one dot for each grapheme of `text`, whatever it says.
    /// So it doesn't tell which way a hidden text reads.
    pub fn dots(text: &str, width: f32) -> Self {
        let graphemes = text.grapheme_indices(true);
        let graphemes: Vec<_> = graphemes.map(|(at, it)| at..at + it.len()).collect();
        let part = width / graphemes.len().max(1) as f32;
        let place = |(rank, bytes)| Grapheme {
            bytes,
            left: part * rank as f32,
            right: part * (rank + 1) as f32,
            rtl: false,
            rank,
        };
        let graphemes: Vec<_> = graphemes.into_iter().enumerate().map(place).collect();
        Self {
            order: (0..graphemes.len()).collect(),
            graphemes,
        }
    }

    /// Whether the line begins at its right end.
    pub fn is_rtl(&self) -> bool {
        match &self.graphemes[..] {
            [] => false,
            [one] => one.rtl,
            [first, .., last] => first.rank > last.rank,
        }
    }

    /// The caret on the left or right side of a grapheme.
    fn beside(&self, i: usize, right: bool) -> Caret {
        let grapheme = &self.graphemes[i];
        let leading = right == grapheme.rtl;
        Caret {
            offset: if leading {
                grapheme.bytes.start
            } else {
                grapheme.bytes.end
            },
            leading,
        }
    }

    /// The number of graphemes left of the caret, and its x position. An offset
    /// inside a grapheme draws at that grapheme's end.
    fn place(&self, caret: Caret) -> (usize, f32) {
        let Some(last) = self.graphemes.len().checked_sub(1) else {
            return (0, 0.);
        };
        let leading = caret.leading || caret.offset == 0;
        let i = self.graphemes.partition_point(|g| {
            if leading {
                g.bytes.start < caret.offset
            } else {
                g.bytes.end < caret.offset
            }
        });
        let (i, leading) = if i > last {
            (last, false)
        } else {
            (i, leading)
        };
        let grapheme = &self.graphemes[i];
        if leading == grapheme.rtl {
            (grapheme.rank + 1, grapheme.right)
        } else {
            (grapheme.rank, grapheme.left)
        }
    }

    pub fn x(&self, caret: Caret) -> f32 {
        self.place(caret).1
    }

    /// Move over one grapheme on screen.
    pub fn step(&self, caret: Caret, right: bool) -> Caret {
        let inside = self
            .graphemes
            .partition_point(|g| g.bytes.end <= caret.offset);
        if self
            .graphemes
            .get(inside)
            .is_some_and(|g| g.bytes.start < caret.offset)
        {
            return self.beside(inside, right);
        }
        let gap = self.place(caret).0;
        let toward = |rank: usize| {
            if right {
                Some(rank + 1)
            } else {
                rank.checked_sub(1)
            }
        };
        let crossed = if right { Some(gap) } else { toward(gap) };
        let at = |rank: Option<usize>| Some((rank?, *self.order.get(rank?)?));
        let Some((rank, i)) = at(crossed) else {
            return caret;
        };
        let next = self.beside(i, right);
        if next.offset != caret.offset {
            return next;
        }
        // Around a lone grapheme in the other direction both sides can share
        // an offset. Attach to the grapheme beyond so that the key moves.
        at(toward(rank)).map_or(next, |(_, i)| self.beside(i, !right))
    }

    /// Shift+Arrow starts a selection on the near edge of the crossed
    /// grapheme. At a direction change two byte offsets can share this edge.
    pub fn start_selection(&self, caret: Caret, right: bool) -> (Caret, Caret) {
        let (gap, _) = self.place(caret);
        let rank = if right { Some(gap) } else { gap.checked_sub(1) };
        let Some(&i) = rank.and_then(|rank| self.order.get(rank)) else {
            return (caret, caret);
        };
        (self.beside(i, !right), self.beside(i, right))
    }

    /// A platform selection is one contiguous byte range. Keep the direction
    /// established by the first selected grapheme, even when the next run
    /// is reversed. Each press grows or shrinks the range by one grapheme.
    pub fn extend(&self, range: &Range<usize>, reversed: bool, right: bool) -> Option<Caret> {
        let covered = self.covered(range);
        let (anchor, focus) = if reversed {
            (covered.last()?, covered.first()?)
        } else {
            (covered.first()?, covered.last()?)
        };
        let grow = right == (anchor.rtl == reversed);
        let current = self.order[focus.rank];
        if !grow {
            return Some(self.beside(current, focus.rtl != reversed));
        }
        let next = if reversed {
            current.checked_sub(1)?
        } else {
            current + 1
        };
        let glyph = self.graphemes.get(next)?;
        // A run can end at the edge of the line with text on the other
        // side of the anchor. Don't wrap the selection back across it.
        ((glyph.rank > anchor.rank) == right).then(|| self.beside(next, glyph.rtl == reversed))
    }

    /// The outer visual edge can belong to a grapheme in the middle of
    /// the logical range when a selection spans multiple directions.
    pub fn end(&self, range: &Range<usize>, right: bool) -> Caret {
        let ranks = self.covered(range).iter().map(|g| g.rank);
        let edge = if right { ranks.max() } else { ranks.min() };
        edge.map_or_else(
            || range.start.into(),
            |rank| self.beside(self.order[rank], right),
        )
    }

    /// The caret position nearest to `x`.
    pub fn hit(&self, x: f32) -> Caret {
        let i = self
            .order
            .iter()
            .copied()
            .find(|&i| x < self.graphemes[i].right)
            .or(self.order.last().copied());
        i.map_or(Caret::from(0), |i| {
            let grapheme = &self.graphemes[i];
            self.beside(i, x > (grapheme.left + grapheme.right) / 2.)
        })
    }

    fn covered(&self, bytes: &Range<usize>) -> &[Grapheme] {
        let start = self
            .graphemes
            .partition_point(|g| g.bytes.end <= bytes.start);
        let end = self
            .graphemes
            .partition_point(|g| g.bytes.start < bytes.end);
        &self.graphemes[start..end.max(start)]
    }

    /// The parts of the line that `range` covers, from left to right.
    pub fn spans(&self, range: &Range<usize>) -> Vec<Range<f32>> {
        let mut covered: Vec<_> = self.covered(range).iter().collect();
        covered.sort_by_key(|g| g.rank);
        let mut spans: Vec<Range<f32>> = vec![];
        let mut previous = None;
        for grapheme in covered {
            match spans.last_mut() {
                Some(span) if previous == Some(grapheme.rank) => span.end = grapheme.right,
                _ => spans.push(grapheme.left..grapheme.right),
            }
            previous = Some(grapheme.rank + 1);
        }
        spans
    }

    /// The parts of the line that `range` covers, in source order.
    pub fn fragments(&self, range: &Range<usize>) -> Vec<Range<f32>> {
        self.runs()
            .into_iter()
            .map(|run| run.start.max(range.start)..run.end.min(range.end))
            .filter(|part| part.start < part.end)
            .map(|part| self.extent(&part).0)
            .collect()
    }

    /// Source ranges that each read in one direction without a gap, in source
    /// order. An empty line has one empty run.
    pub fn runs(&self) -> Vec<Range<usize>> {
        let mut runs: Vec<Range<usize>> = vec![];
        let mut previous: Option<&Grapheme> = None;
        for grapheme in &self.graphemes {
            let joined = previous.is_some_and(|p| {
                p.rtl == grapheme.rtl
                    && if p.rtl {
                        grapheme.rank + 1 == p.rank
                    } else {
                        p.rank + 1 == grapheme.rank
                    }
            });
            match runs.last_mut() {
                Some(run) if joined => run.end = grapheme.bytes.end,
                _ => runs.push(grapheme.bytes.clone()),
            }
            previous = Some(grapheme);
        }
        if runs.is_empty() {
            runs.push(0..0);
        }
        runs
    }

    /// Where one of [`Self::runs`] draws, and whether it reads right to left.
    pub fn extent(&self, run: &Range<usize>) -> (Range<f32>, bool) {
        let covered = self.covered(run);
        let (Some(first), Some(last)) = (covered.first(), covered.last()) else {
            let x = self.x(run.start.into());
            return (x..x, false);
        };
        (
            first.left.min(last.left)..first.right.max(last.right),
            first.rtl,
        )
    }

    /// Where the character at `byte` draws. The first piece of a grapheme takes
    /// its whole width and later pieces have none.
    pub fn character(&self, byte: usize) -> Range<f32> {
        match self.covered(&(byte..byte + 1)).first() {
            Some(g) if g.bytes.start == byte => g.left..g.right,
            Some(g) if g.rtl => g.left..g.left,
            Some(g) => g.right..g.right,
            None => 0.0..0.,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lay glyphs out 10 px apart. `offsets` lists them from left to right.
    fn line(text: &str, offsets: &[usize]) -> VisualLine {
        let glyphs: Vec<_> = offsets
            .iter()
            .enumerate()
            .map(|(i, &offset)| (offset, 10. * i as f32))
            .collect();
        VisualLine::from_glyphs(text, 10. * offsets.len() as f32, &glyphs)
    }

    fn at(offset: usize) -> Caret {
        offset.into()
    }

    #[test]
    fn hidden_text_moves_from_left_to_right_whatever_it_is() {
        let line = VisualLine::dots("אé1", 30.);
        assert!(!line.is_rtl());
        let mut caret = at(0);
        for (offset, x) in [(2, 10.), (4, 20.), (5, 30.)] {
            caret = line.step(caret, true);
            assert_eq!((caret.offset, line.x(caret)), (offset, x));
        }
        assert_eq!(line.hit(14.).offset, 2);
        assert_eq!(line.spans(&(2..5)), [10.0..30.]);
        assert_eq!(VisualLine::dots("", 0.).x(at(0)), 0.);
    }

    fn walk(line: &VisualLine, from: Caret, right: bool) -> Vec<(usize, f32)> {
        let mut caret = from;
        let mut stops = vec![];
        loop {
            let next = line.step(caret, right);
            if next == caret {
                return stops;
            }
            caret = next;
            stops.push((caret.offset, line.x(caret)));
        }
    }

    fn spans(spans: Vec<Range<f32>>) -> Vec<(f32, f32)> {
        spans.iter().map(|s| (s.start, s.end)).collect()
    }

    #[test]
    fn left_to_right_text_keeps_its_offsets() {
        let line = line("Map", &[0, 1, 2]);
        assert_eq!(walk(&line, at(0), true), [(1, 10.), (2, 20.), (3, 30.)]);
        assert_eq!(walk(&line, at(3), false), [(2, 20.), (1, 10.), (0, 0.)]);
        assert_eq!(line.hit(14.).offset, 1);
        assert_eq!(line.hit(16.).offset, 2);
        assert_eq!(line.hit(-5.).offset, 0);
        assert_eq!(line.hit(99.).offset, 3);
        assert_eq!(line.runs(), [Range { start: 0, end: 3 }]);
        assert_eq!(line.end(&(1..2), false).offset, 1);
        assert_eq!(line.end(&(1..2), true).offset, 2);
    }

    #[test]
    fn right_to_left_text_starts_at_the_right() {
        let line = line("אבג", &[4, 2, 0]);
        assert_eq!(line.x(at(0)), 30.);
        assert_eq!(line.x(at(6)), 0.);
        assert_eq!(walk(&line, at(0), false), [(2, 20.), (4, 10.), (6, 0.)]);
        assert_eq!(walk(&line, at(6), true), [(4, 10.), (2, 20.), (0, 30.)]);
        assert_eq!(line.hit(-5.).offset, 6);
        assert_eq!(line.hit(99.).offset, 0);
        // Collapse to the side the key names.
        assert_eq!(line.end(&(2..4), false).offset, 4);
        assert_eq!(line.end(&(2..4), true).offset, 2);
        assert_eq!(spans(line.spans(&(0..2))), [(20., 30.)]);
    }

    #[test]
    fn mixed_text_moves_steadily_across_the_screen() {
        // a b [bet alef] c d
        let line = line("abאבcd", &[0, 1, 4, 2, 6, 7]);
        let right = walk(&line, at(0), true);
        assert_eq!(
            right,
            [(1, 10.), (2, 20.), (4, 30.), (2, 40.), (7, 50.), (8, 60.)]
        );
        let left = walk(&line, at(8), false);
        assert_eq!(
            left,
            [(7, 50.), (6, 40.), (4, 30.), (6, 20.), (1, 10.), (0, 0.)]
        );
        assert_eq!(line.runs(), [0..2, 2..6, 6..8]);
        // "b" and alef are neighbors in the text but not on screen.
        assert_eq!(spans(line.spans(&(1..4))), [(10., 20.), (30., 40.)]);
        assert_eq!(line.x(line.end(&(1..4), true)), 40.);
        assert_eq!(line.x(line.end(&(4..7), false)), 20.);
        assert_eq!(spans(line.spans(&(0..8))), [(0., 60.)]);
        assert_eq!(
            spans(line.fragments(&(1..7))),
            [(10., 20.), (20., 40.), (40., 50.)]
        );
        for x in [1., 12., 22., 28., 32., 38., 44., 58.] {
            let caret = line.hit(x);
            assert!((line.x(caret) - x).abs() <= 5., "{x}");
        }
    }

    #[test]
    fn numbers_inside_right_to_left_text_run_left_to_right() {
        // [gimel] [space] 1 2 [space] [alef]
        let line = line("א 12 ג", &[6, 5, 3, 4, 2, 0]);
        assert_eq!(line.runs(), [0..3, 3..5, 5..8]);
        assert_eq!(
            [0..3, 3..5, 5..8].map(|run| line.extent(&run).1),
            [true, false, true]
        );
    }

    #[test]
    fn a_lone_letter_in_the_other_direction_does_not_stop_the_caret() {
        let line = line("aאb", &[0, 1, 3]);
        assert_eq!(walk(&line, at(0), true), [(1, 10.), (3, 20.), (4, 30.)]);
        assert_eq!(walk(&line, at(4), false), [(3, 20.), (1, 10.), (0, 0.)]);
        assert_eq!(line.extend(&(0..1), false, true).unwrap().offset, 3);
        assert_eq!(line.extend(&(0..3), false, false).unwrap().offset, 1);
        assert_eq!(line.extend(&(1..3), true, true), None);
    }

    #[test]
    fn a_mark_stays_with_its_base_when_glyphs_come_from_the_right() {
        // Shin with qamats, then lamed.
        let glyphs = [(0, 10.), (0, 12.), (4, 0.)];
        let line = VisualLine::from_glyphs("\u{5e9}\u{5b8}\u{5dc}", 20., &glyphs);
        assert_eq!(line.x(at(4)), 10.);
        assert_eq!(walk(&line, at(0), false), [(4, 10.), (6, 0.)]);
        assert_eq!(spans(line.spans(&(0..4))), [(10., 20.)]);
    }

    #[test]
    fn a_mark_left_of_its_base_does_not_move_the_caret() {
        let line = VisualLine::from_glyphs("e\u{301}", 10., &[(0, 0.), (0, -2.)]);
        assert_eq!(line.x(at(0)), 0.);
        assert_eq!(walk(&line, at(0), true), [(3, 10.)]);
    }

    #[test]
    fn a_ligature_has_a_caret_stop_for_each_letter() {
        let text = "\u{644}\u{627}";
        let line = VisualLine::from_glyphs(text, 20., &[(0, 0.)]);
        assert_eq!(walk(&line, at(0), false), [(2, 10.), (4, 0.)]);
        assert_eq!(line.hit(12.).offset, 2);
        assert_eq!(line.character(2), 0.0..10.);
    }

    #[test]
    fn an_emoji_drawn_in_parts_is_one_stop() {
        let text = "👩\u{200d}👧!";
        let line = line(text, &[0, 4, 7, 11]);
        assert_eq!(walk(&line, at(0), true), [(11, 30.), (12, 40.)]);
        assert_eq!(line.hit(12.).offset, 0);
        assert_eq!(line.hit(18.).offset, 11);
        // A platform can still leave the caret inside the emoji.
        assert_eq!(line.step(at(4), false).offset, 0);
        assert_eq!(line.step(at(4), true).offset, 11);
    }

    #[test]
    fn an_empty_line_has_one_place() {
        let line = line("", &[]);
        assert_eq!(line.step(at(0), true), at(0));
        assert_eq!(line.hit(4.), at(0));
        assert_eq!(line.x(at(0)), 0.);
        assert_eq!(line.runs(), [Range { start: 0, end: 0 }]);
        assert_eq!(line.extent(&(0..0)), (0.0..0., false));
    }
}
