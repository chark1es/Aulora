//! Where the rows and columns of a table are: their sizes, those that are hidden or stay in
//! sight, and cells that are shown as one. And where somebody comes to who scrolls or uses the
//! keyboard. Nothing here draws.
//!
//! Lengths are `f64`, since a million rows are more pixels than an `f32` can count.

use std::{collections::BTreeMap, ops::Range, rc::Rc};

use aulora_api::documents::{CellContent, CellFormat, Content, Sheet, Workbook};

use crate::look::{letters, name_of, place};

/// The most rows and columns of a workbook.
pub const MOST: (usize, usize) = (1_048_576, 16_384);
/// How high a row is that says nothing of itself, and how wide a column, before the text size.
pub const USUAL: (f64, f64) = (32., 120.);
/// Excel's usual row, in points. One of that height is as high here as any other.
const POINTS: f64 = 15.;
/// A letter's width, and the room beside the text.
const LETTER: f64 = 8.;
const BESIDE: f64 = 16.;
/// No line gets thinner or thicker than this, or nobody would find the next one.
const HEIGHTS: (f64, f64) = (6., 900.);
const WIDTHS: (f64, f64) = (12., 1_600.);
/// The widest column that is shown as wide as it is, in the letters that a workbook counts in.
pub const WIDEST: f64 = (WIDTHS.1 - BESIDE) / LETTER;
/// The usual size of letters, in points. Larger ones make their row higher.
pub const LETTERS: f64 = 11.;
/// Lines that stay in sight take no more than this part of the room. In a small window nothing
/// else would be left.
const STAYS: f64 = 0.6;

/// One that isn't as long as the others.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Own {
    index: usize,
    /// Nought if it is hidden.
    size: f64,
    /// Where it begins.
    from: f64,
}

/// How long the rows are, or the columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Lines {
    one: f64,
    own: Vec<Own>,
}

impl Lines {
    /// All are as long as `one`, but for these.
    pub fn new(one: f64, sizes: &BTreeMap<usize, f64>) -> Self {
        let mut own: Vec<Own> = vec![];
        for (&index, &size) in sizes.iter().filter(|(_, size)| **size != one) {
            let from = match own.last() {
                Some(last) => last.from + last.size + (index - last.index - 1) as f64 * one,
                None => index as f64 * one,
            };
            own.push(Own { index, size, from });
        }
        Self { one, own }
    }

    pub fn offset(&self, index: usize) -> f64 {
        let before = self.own.partition_point(|own| own.index < index);
        match before.checked_sub(1).map(|at| self.own[at]) {
            Some(own) => own.from + own.size + (index - own.index - 1) as f64 * self.one,
            None => index as f64 * self.one,
        }
    }

    pub fn size(&self, index: usize) -> f64 {
        let found = self.own.binary_search_by_key(&index, |own| own.index);
        found.map_or(self.one, |at| self.own[at].size)
    }

    /// The one that is at this place. There can be fewer.
    fn at(&self, to: f64) -> usize {
        let before = self.own.partition_point(|own| own.from <= to);
        let (index, from) = match before.checked_sub(1).map(|at| self.own[at]) {
            Some(own) if to < own.from + own.size => return own.index,
            Some(own) => (own.index + 1, own.from + own.size),
            None => (0, 0.),
        };
        index + ((to - from) / self.one).max(0.) as usize
    }

    /// The next one that isn't hidden, from this one on. Nothing if all are up to that end.
    fn shown(&self, index: usize, back: bool, count: usize) -> Option<usize> {
        let mut index = index;
        while index < count {
            if self.size(index) > 0. {
                return Some(index);
            }
            index = if back {
                index.checked_sub(1)?
            } else {
                index + 1
            };
        }
        None
    }

    fn sizes(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.own.iter().map(|own| (own.index, own.size))
    }
}

/// Some rows and columns, and the cells where they meet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

impl Area {
    pub fn new(rows: Range<usize>, columns: Range<usize>) -> Self {
        Self { rows, columns }
    }

    pub fn cell((row, column): (usize, usize)) -> Self {
        Self::new(row..row + 1, column..column + 1)
    }

    /// `B2:C5`, from whichever corners.
    pub(crate) fn named(name: &str) -> Option<Self> {
        let (first, last) = name.split_once(':')?;
        let (a, b) = (place(first)?, place(last)?);
        let area = Self::new(
            a.0.min(b.0)..a.0.max(b.0) + 1,
            a.1.min(b.1)..a.1.max(b.1) + 1,
        );
        (area.rows.end <= MOST.0 && area.columns.end <= MOST.1).then_some(area)
    }

    /// `B2`, or `B2:C5` for more than one.
    pub fn name(&self) -> String {
        let (first, last) = (self.first(), self.last());
        let own = name_of(first.0, first.1);
        if first == last {
            own
        } else {
            format!("{own}:{}", name_of(last.0, last.1))
        }
    }

    /// All of its rows, such as `2:5`.
    pub fn rows_name(&self) -> String {
        format!("{}:{}", self.rows.start + 1, self.last().0 + 1)
    }

    /// All of its columns, such as `B:C`.
    pub fn columns_name(&self) -> String {
        format!("{}:{}", letters(self.columns.start), letters(self.last().1))
    }

    /// How many cells it has.
    pub fn count(&self) -> usize {
        self.rows.len().saturating_mul(self.columns.len())
    }

    /// The smallest one that has both in it.
    fn with(&self, other: &Self) -> Self {
        let both = |a: &Range<usize>, b: &Range<usize>| a.start.min(b.start)..a.end.max(b.end);
        Self::new(
            both(&self.rows, &other.rows),
            both(&self.columns, &other.columns),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() || self.columns.is_empty()
    }

    pub fn has(&self, (row, column): (usize, usize)) -> bool {
        self.rows.contains(&row) && self.columns.contains(&column)
    }

    pub fn holds(&self, other: &Self) -> bool {
        let inside =
            |all: &Range<usize>, own: &Range<usize>| all.start <= own.start && own.end <= all.end;
        other.is_empty() || inside(&self.rows, &other.rows) && inside(&self.columns, &other.columns)
    }

    pub fn meets(&self, other: &Self) -> bool {
        let both = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
        both(&self.rows, &other.rows) && both(&self.columns, &other.columns)
    }

    /// Its upper left cell, which says what all of them show.
    pub fn first(&self) -> (usize, usize) {
        (self.rows.start, self.columns.start)
    }

    pub fn last(&self) -> (usize, usize) {
        let last = |own: &Range<usize>| own.end.saturating_sub(1).max(own.start);
        (last(&self.rows), last(&self.columns))
    }
}

/// How a table is laid out.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub rows: Rc<Lines>,
    pub columns: Rc<Lines>,
    /// So many rows and columns stay in sight.
    pub frozen: (usize, usize),
    /// Cells that are shown as one.
    pub merged: Vec<Area>,
}

impl Default for Layout {
    fn default() -> Self {
        Self::of(None, BTreeMap::new())
    }
}

impl Layout {
    /// Of the sheet with this name. All lines are alike in a table that says nothing of them.
    pub fn named(content: &Content, name: &str) -> Self {
        let Content::Workbook(book) = content else {
            return Self::default();
        };
        let mut sheets = book.sheets.iter();
        let found = sheets.position(|sheet| sheet.cells && sheet.name == name);
        let Some(at) = found else {
            return Self::default();
        };
        Self::of(Some(&book.sheets[at]), grown(book, at))
    }

    /// `rows` are those that are higher because of what is in them.
    fn of(sheet: Option<&Sheet>, mut rows: BTreeMap<usize, f64>) -> Self {
        let mut columns = BTreeMap::new();
        for row in sheet.map(|sheet| &sheet.rows).into_iter().flatten() {
            let height = row.height.map(|points| {
                let height = points * USUAL.0 / POINTS;
                height.clamp(HEIGHTS.0, HEIGHTS.1)
            });
            let size = if row.hidden { Some(0.) } else { height };
            let index = (row.row as usize).checked_sub(1);
            if let (Some(size), Some(index)) = (size, index.filter(|index| *index < MOST.0)) {
                rows.insert(index, size);
            }
        }
        // Each column once, however often a file names it.
        let mut next = 0;
        for column in sheet.map(|sheet| &sheet.columns).into_iter().flatten() {
            let width = column.width.map(|letters| {
                let width = letters * LETTER + BESIDE;
                width.clamp(WIDTHS.0, WIDTHS.1)
            });
            let size = if column.hidden { Some(0.) } else { width };
            let first = (column.first as usize).saturating_sub(1).max(next);
            let end = (column.last as usize).min(MOST.1);
            if let Some(size) = size {
                columns.extend((first..end).map(|index| (index, size)));
            }
            next = next.max(end);
        }
        let merged = sheet.map(|sheet| &sheet.merged).into_iter().flatten();
        let frozen = sheet.map_or((0, 0), |sheet| sheet.frozen);
        Self {
            rows: Rc::new(Lines::new(USUAL.0, &rows)),
            columns: Rc::new(Lines::new(USUAL.1, &columns)),
            frozen: (frozen.0 as usize, frozen.1 as usize),
            merged: merged.filter_map(|name| Area::named(name)).collect(),
        }
    }

    /// Only this area is said by the new one, such as a part of a large sheet. What is around it
    /// stays as it was, or everything would jump.
    pub fn over(self, old: &Self, area: &Area) -> Self {
        let both = |new: &Lines, old: &Lines, own: &Range<usize>| {
            let mut all: BTreeMap<usize, f64> = old.sizes().collect();
            all.retain(|index, _| !own.contains(index));
            all.extend(new.sizes());
            Rc::new(Lines::new(new.one, &all))
        };
        Self {
            rows: both(&self.rows, &old.rows, &area.rows),
            columns: both(&self.columns, &old.columns, &area.columns),
            ..self
        }
    }

    /// All that is shown together with this cell.
    pub fn around(&self, cell: (usize, usize)) -> Area {
        let mut merged = self.merged.iter();
        let found = merged.find(|area| area.has(cell)).cloned();
        found.unwrap_or_else(|| Area::cell(cell))
    }

    /// All between two cells, from whichever corners. Cells that are shown as one are in it as a
    /// whole.
    pub fn between(&self, one: (usize, usize), other: (usize, usize)) -> Area {
        let mut area = self.around(one).with(&self.around(other));
        loop {
            let met = self.merged.iter().filter(|own| own.meets(&area));
            let grown = met.fold(area.clone(), |all, own| all.with(own));
            if grown == area {
                return area;
            }
            area = grown;
        }
    }

    /// How wide a column is, in the letters that a workbook counts in.
    pub fn width(&self, column: usize) -> f64 {
        ((self.columns.size(column) - BESIDE) / LETTER).max(0.)
    }

    /// How high a row is, in points.
    pub fn height(&self, row: usize) -> f64 {
        self.rows.size(row) * POINTS / USUAL.0
    }
}

/// Rows with letters that are larger than usual. Cells that are shown as one don't count.
fn grown(book: &Workbook, sheet: usize) -> BTreeMap<usize, f64> {
    let larger = |format: &CellFormat| format.size.filter(|size| *size > LETTERS);
    let sizes: Vec<Option<f64>> = book.formats.iter().map(larger).collect();
    let mut rows = BTreeMap::new();
    if sizes.iter().all(Option::is_none) {
        return rows;
    }
    let merged = book.sheets[sheet].merged.iter();
    let merged: Vec<Area> = merged.filter_map(|name| Area::named(name)).collect();
    let cells = book.cells.iter().filter(|cells| cells.sheet == sheet);
    for cell in cells.flat_map(|cells| &cells.cells) {
        let size = sizes.get(cell.format as usize).copied().flatten();
        let (Some(size), Some(at)) = (size, place(&cell.at)) else {
            continue;
        };
        if cell.holds == CellContent::Empty || merged.iter().any(|area| area.has(at)) {
            continue;
        }
        let height = (USUAL.0 * size / LETTERS).min(HEIGHTS.1);
        let own = rows.entry(at.0).or_insert(height);
        *own = own.max(height);
    }
    rows
}

/// The rows or the columns, with how much room there is for them.
#[derive(Clone, Debug)]
pub struct Axis {
    lines: Rc<Lines>,
    count: usize,
    /// The first of them, which stay in sight.
    pub frozen: usize,
    /// How much larger everything is with this text size.
    scale: f64,
    room: f64,
}

impl Axis {
    pub fn new(lines: &Rc<Lines>, count: usize, frozen: usize, scale: f64, room: f64) -> Self {
        let frozen = frozen.min(count);
        let fits = lines.offset(frozen) * scale <= room * STAYS;
        Self {
            lines: lines.clone(),
            count,
            frozen: if fits { frozen } else { 0 },
            scale,
            room,
        }
    }

    pub fn offset(&self, index: usize) -> f64 {
        self.lines.offset(index) * self.scale
    }

    pub fn size(&self, index: usize) -> f64 {
        self.lines.size(index) * self.scale
    }

    /// What the lines take that stay in sight, and what is left for the others.
    pub fn fixed(&self) -> f64 {
        self.offset(self.frozen)
    }

    pub fn free(&self) -> f64 {
        (self.room - self.fixed()).max(0.)
    }

    /// As far as it goes.
    pub fn end(&self) -> f64 {
        (self.offset(self.count) - self.room).max(0.)
    }

    pub fn within(&self, at: f64) -> f64 {
        at.clamp(0., self.end())
    }

    /// Those that are in view beside the ones that stay, also in part.
    pub fn visible(&self, at: f64) -> Range<usize> {
        if self.free() <= 0. {
            return self.frozen..self.frozen;
        }
        let first = self.lines.at((self.fixed() + at) / self.scale);
        let last = self.lines.at((self.room + at) / self.scale) + 1;
        let first = first.clamp(self.frozen, self.count);
        first..last.clamp(first, self.count)
    }

    /// The one that is this far from the edge of the view, or the nearest one.
    pub fn under(&self, from: f64, at: f64) -> usize {
        if self.count == 0 {
            return 0;
        }
        let from = from.clamp(0., self.room);
        let from = if from < self.fixed() { from } else { from + at };
        let there = self.lines.at(from / self.scale);
        self.go(there, there)
    }

    /// The nearest place where all of this one is in view.
    pub fn showing(&self, at: f64, index: usize) -> f64 {
        if index < self.frozen {
            return self.within(at);
        }
        let from = self.offset(index) - self.fixed();
        let to = from + self.size(index);
        let near = if to > at + self.free() {
            to - self.free()
        } else {
            at
        };
        self.within(near.min(from))
    }

    /// The same line stays on top although the sizes have changed.
    pub fn kept(&self, at: f64, new: &Self) -> f64 {
        let top = self.fixed() + at;
        let index = self.lines.at(top / self.scale);
        let inside = (top - self.offset(index)).min(new.size(index));
        new.within(new.offset(index) + inside - new.fixed())
    }

    /// Where the handle of the bar begins, and how long it is. Nothing if everything fits.
    pub fn handle(&self, at: f64, least: f64) -> Option<(f64, f64)> {
        let (end, free) = (self.end(), self.free());
        if end <= 0. || free <= 0. {
            return None;
        }
        let long = (free * free / (end + free)).max(least).min(free);
        Some(((free - long) * at / end, long))
    }

    /// The other way round: the place for a handle that begins here.
    pub fn pulled(&self, handle: f64, least: f64) -> f64 {
        let Some((_, long)) = self.handle(0., least) else {
            return 0.;
        };
        let way = self.free() - long;
        if way <= 0. {
            return 0.;
        }
        self.within(handle / way * self.end())
    }

    /// This one, or the nearest before it that isn't hidden.
    pub fn up_to(&self, index: usize) -> usize {
        match self.count {
            0 => 0,
            _ => self.go(index + 1, index),
        }
    }

    /// From `index` to this one, or to the next that isn't hidden.
    fn go(&self, index: usize, to: usize) -> usize {
        let (back, to) = (to < index, to.min(self.count - 1));
        let there = self.lines.shown(to, back, self.count);
        there
            .or_else(|| self.lines.shown(to, !back, self.count))
            .unwrap_or(index)
    }

    fn page(&self, index: usize, back: bool) -> usize {
        let from = self.lines.offset(index);
        let page = self.free() / self.scale;
        if back && from <= page {
            0
        } else if back {
            // The one there can be cut off.
            let there = self.lines.at(from - page) + 1;
            there.min(index.saturating_sub(1))
        } else {
            let there = self.lines.at(from + page);
            there.saturating_sub(1).max(index + 1)
        }
    }
}

/// The cell that a key leads to from `here`. `far` goes to the end, and `aside` turns pages
/// sideways. Nothing if the key isn't one of the table's.
pub fn next(
    key: &str,
    here: &Area,
    (down, right): (&Axis, &Axis),
    far: bool,
    aside: bool,
) -> Option<(usize, usize)> {
    if down.count == 0 || right.count == 0 {
        return None;
    }
    let (row, column) = here.first();
    let after = (here.rows.end, here.columns.end);
    let last = (down.count - 1, right.count - 1);
    let to = match key {
        "up" if far => (0, column),
        "down" if far => (last.0, column),
        "left" if far => (row, 0),
        "right" if far => (row, last.1),
        "up" => (row.saturating_sub(1), column),
        "down" => (after.0, column),
        "left" => (row, column.saturating_sub(1)),
        "right" => (row, after.1),
        "home" if far => (0, 0),
        "end" if far => last,
        "home" => (row, 0),
        "end" => (row, last.1),
        "pageup" if aside => (row, right.page(column, true)),
        "pagedown" if aside => (row, right.page(column, false)),
        "pageup" => (down.page(row, true), column),
        "pagedown" => (down.page(row, false), column),
        _ => return None,
    };
    Some((down.go(row, to.0), right.go(column, to.1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Cell, Cells, Column, Row};

    fn lines(one: f64, own: &[(usize, f64)]) -> Rc<Lines> {
        Rc::new(Lines::new(one, &own.iter().copied().collect()))
    }

    fn rows() -> Axis {
        Axis::new(&lines(32., &[]), MOST.0, 0, 1., 600.)
    }

    fn columns() -> Axis {
        Axis::new(&lines(120., &[]), MOST.1, 0, 1., 1_000.)
    }

    #[test]
    fn every_line_is_found_where_it_begins() {
        // The third is hidden, the fifth is large, and the sixth is small.
        let all = lines(10., &[(2, 0.), (4, 50.), (5, 1.)]);
        let from = [0., 10., 20., 20., 30., 80., 81., 91.];
        for (index, from) in from.into_iter().enumerate() {
            assert_eq!(all.offset(index), from, "{index}");
            if all.size(index) > 0. {
                assert_eq!(all.at(from), index);
                assert_eq!(all.at(from + all.size(index) - 0.5), index);
            }
        }
        assert_eq!(all.shown(2, false, 9), Some(3));
        assert_eq!(all.shown(2, true, 9), Some(1));
        assert_eq!(all.shown(2, false, 3), None);
    }

    #[test]
    fn the_last_row_of_the_largest_sheet_is_reached_exactly() {
        let rows = rows();
        let end = rows.end();
        assert_eq!(end, 1_048_576. * 32. - 600.);
        let seen = rows.visible(end);
        assert_eq!((seen.end, seen.len()), (1_048_576, 19));
        assert_eq!(rows.showing(0., 1_048_575), end);
        assert_eq!(rows.showing(end, 0), 0.);
        // What is in view already stays where it is.
        assert_eq!(rows.showing(100., 5), 100.);
        assert_eq!(rows.within(end + 1.), end);
    }

    #[test]
    fn a_table_that_fits_does_not_scroll() {
        let small = Axis::new(&lines(32., &[]), 3, 0, 1., 600.);
        assert_eq!((small.end(), small.visible(0.)), (0., 0..3));
        assert_eq!(small.handle(0., 24.), None);
        assert_eq!(small.pulled(50., 24.), 0.);
        let empty = Axis::new(&lines(32., &[]), 0, 0, 1., 600.);
        assert_eq!(empty.visible(0.), 0..0);
        let here = Area::cell((0, 0));
        assert_eq!(next("down", &here, (&empty, &small), false, false), None);
        // Nobody knows the room before the first frame.
        let unknown = Axis::new(&lines(32., &[]), 9, 0, 1., 0.);
        assert_eq!(unknown.handle(0., 24.), None);
    }

    #[test]
    fn lines_stay_in_sight_while_the_others_scroll() {
        let all = lines(10., &[(1, 30.)]);
        let own = Axis::new(&all, 100, 2, 2., 200.);
        assert_eq!((own.fixed(), own.free()), (80., 120.));
        assert_eq!(own.visible(0.), 2..9);
        assert_eq!(own.visible(own.end()).end, 100);
        // The first below them is brought in from under them, and they themselves are there.
        assert_eq!(own.showing(500., 2), 0.);
        assert_eq!(own.showing(500., 1), 500.);
        assert_eq!(own.showing(0., 99), own.end());
        // In a small window they scroll with the rest.
        assert_eq!(Axis::new(&all, 100, 2, 2., 100.).frozen, 0);
    }

    #[test]
    fn the_bar_goes_from_one_end_to_the_other() {
        let frozen = Axis::new(&lines(32., &[]), 40, 3, 1., 600.);
        for axis in [rows(), columns(), frozen] {
            let (first, long) = axis.handle(0., 24.).unwrap();
            let (last, _) = axis.handle(axis.end(), 24.).unwrap();
            // Far less than a pixel of the bar, and of the table.
            let same = |one: f64, other: f64| (one - other).abs() < 1e-3;
            assert!(first == 0. && same(last + long, axis.free()));
            assert!(axis.pulled(first, 24.) == 0.);
            assert!(same(axis.pulled(last, 24.), axis.end()));
            // Beyond both ends of the bar as well.
            assert_eq!(axis.pulled(-50., 24.), 0.);
            assert_eq!(axis.pulled(9e9, 24.), axis.end());
            assert!(long >= 24.);
        }
    }

    #[test]
    fn every_cell_can_be_reached_with_the_keyboard() {
        let (rows, columns) = (rows(), columns());
        let go = |key, from, far, aside| {
            next(key, &Area::cell(from), (&rows, &columns), far, aside).unwrap()
        };
        assert_eq!(go("down", (4, 2), false, false), (5, 2));
        assert_eq!(go("left", (4, 0), false, false), (4, 0));
        assert_eq!(go("end", (4, 2), true, false), (1_048_575, 16_383));
        assert_eq!(go("right", (4, 2), true, false), (4, 16_383));
        assert_eq!(go("home", (4, 2), false, false), (4, 0));
        assert_eq!(go("pagedown", (0, 0), false, false), (17, 0));
        assert_eq!(go("pageup", (17, 0), false, false), (0, 0));
        assert_eq!(go("pagedown", (0, 0), false, true), (0, 7));
        assert_eq!(go("pagedown", (1_048_570, 0), false, false), (1_048_575, 0));
        let here = Area::cell((0, 0));
        assert_eq!(next("a", &here, (&rows, &columns), false, false), None);
    }

    #[test]
    fn the_keyboard_passes_hidden_lines_and_cells_shown_as_one() {
        // Rows 3 and 4 are hidden, and so is everything behind column 5, as many files do.
        let down = Axis::new(&lines(32., &[(2, 0.), (3, 0.)]), 100, 0, 1., 600.);
        let rest: Vec<_> = (5..MOST.1).map(|index| (index, 0.)).collect();
        let right = Axis::new(&lines(120., &rest), MOST.1, 0, 1., 1_000.);
        let go = |key, here: &Area| next(key, here, (&down, &right), false, false).unwrap();
        assert_eq!(go("down", &Area::cell((1, 0))), (4, 0));
        assert_eq!(go("up", &Area::cell((4, 0))), (1, 0));
        assert_eq!(go("right", &Area::cell((1, 4))), (1, 4));
        assert_eq!(go("end", &Area::cell((1, 0))), (1, 4));
        let one = Area::new(5..8, 1..4);
        assert_eq!(go("down", &one), (8, 1));
        assert_eq!(go("right", &one), (5, 4));
        assert_eq!(go("left", &one), (5, 0));
    }

    fn sheet() -> Sheet {
        let column = |first, last, width, hidden| Column {
            first,
            last,
            width,
            hidden,
        };
        Sheet {
            name: "Tides".into(),
            hidden: false,
            cells: true,
            columns: vec![
                column(1, 2, Some(20.), false),
                column(2, 4, None, true),
                column(6, u32::MAX, Some(1e9), false),
            ],
            rows: vec![
                Row {
                    row: 1,
                    height: Some(30.),
                    hidden: false,
                },
                Row {
                    row: 0,
                    height: Some(30.),
                    hidden: true,
                },
            ],
            merged: vec!["C5:B2".into(), "A1".into(), "A1:ZZZZ9".into()],
            frozen: (1, 2),
        }
    }

    #[test]
    fn a_sheet_looks_as_its_file_says() {
        let book = Content::Workbook(Workbook {
            sheets: vec![sheet()],
            ..Workbook::default()
        });
        let found = Layout::named(&book, "Tides");
        assert_eq!((found.rows.size(0), found.rows.size(1)), (64., 32.));
        let widths = [176., 176., 0., 0., 120., 1_600.];
        for (column, width) in widths.into_iter().enumerate() {
            assert_eq!(found.columns.size(column), width, "{column}");
        }
        assert_eq!(found.columns.size(MOST.1), 120.);
        assert_eq!(found.frozen, (1, 2));
        // Names that are no area of a sheet are left out.
        assert_eq!(found.merged, [Area::new(1..5, 1..3)]);
        assert_eq!(found.around((3, 2)).first(), (1, 1));
        assert_eq!(found.around((0, 0)), Area::cell((0, 0)));
        assert_eq!(Layout::named(&book, "Other"), Layout::default());
    }

    #[test]
    fn all_between_two_cells_is_chosen_with_whole_ones() {
        let layout = Layout {
            merged: vec![Area::new(1..3, 1..3), Area::new(2..4, 3..4)],
            ..Layout::default()
        };
        let names = |one, other| layout.between(one, other).name();
        assert_eq!(names((0, 0), (0, 0)), "A1");
        assert_eq!(names((5, 1), (4, 0)), "A5:B6");
        assert_eq!(names((1, 0), (1, 1)), "A2:C3");
        assert_eq!(names((2, 0), (2, 3)), "A2:D4");
        let area = Area::new(1..4, 25..28);
        assert_eq!((area.rows_name().as_str(), area.count()), ("2:4", 9));
        assert_eq!(area.columns_name(), "Z:AB");
    }

    #[test]
    fn the_last_line_that_can_be_seen_is_found() {
        let own = Axis::new(&lines(10., &[(3, 0.), (4, 0.)]), 5, 0, 1., 200.);
        assert_eq!((own.up_to(1), own.up_to(4), own.up_to(9)), (1, 2, 2));
        let empty = Axis::new(&lines(10., &[]), 0, 0, 1., 200.);
        assert_eq!(empty.up_to(0), 0);
    }

    #[test]
    fn the_pointer_finds_the_cell_that_is_there() {
        let all = lines(10., &[(1, 30.), (4, 0.)]);
        let own = Axis::new(&all, 100, 2, 2., 200.);
        // Those that stay in sight are there wherever the others are.
        for at in [0., 100.] {
            assert_eq!((own.under(10., at), own.under(30., at)), (0, 1));
        }
        assert_eq!(own.under(90., 0.), 2);
        assert_eq!(own.under(90., 100.), 8);
        // Beyond the edge it is the last one in view.
        assert_eq!((own.under(-5., 100.), own.under(999., 0.)), (0, 9));
        let empty = Axis::new(&lines(10., &[]), 0, 0, 1., 200.);
        assert_eq!(empty.under(50., 0.), 0);
    }

    #[test]
    fn a_row_is_as_high_as_its_letters_need() {
        let cell = |at: &str, format| Cell {
            at: at.into(),
            holds: CellContent::Number(1.),
            result: None,
            format,
        };
        let size = |size| CellFormat {
            size,
            ..CellFormat::default()
        };
        let mut own = sheet();
        own.rows = vec![Row {
            row: 3,
            height: Some(15.),
            hidden: false,
        }];
        let book = Content::Workbook(Workbook {
            sheets: vec![own],
            formats: vec![size(None), size(Some(22.)), size(Some(8.))],
            cells: vec![Cells {
                sheet: 0,
                cells: vec![
                    cell("A1", 0),
                    cell("B1", 1),
                    cell("F2", 2),
                    cell("F3", 1),
                    // This one is a part of `B2:C5`, which has room.
                    cell("B4", 1),
                ],
                parted: vec![],
            }],
            ..Workbook::default()
        });
        let found = Layout::named(&book, "Tides");
        // Where the file says a height, that counts.
        let heights = [64., 32., 32., 32.];
        for (row, height) in heights.into_iter().enumerate() {
            assert_eq!(found.rows.size(row), height, "{row}");
        }
    }

    #[test]
    fn a_part_of_a_sheet_says_nothing_of_the_rest() {
        let with = |own: &[(usize, f64)]| Layout {
            rows: lines(32., own),
            ..Layout::default()
        };
        let old = with(&[(3, 64.), (150, 64.)]);
        let new = with(&[(160, 0.)]).over(&old, &Area::new(100..200, 0..9));
        assert_eq!(new, with(&[(3, 64.), (160, 0.)]));
        // The row on top stays there although one above it has grown.
        let axis = |own: &Layout| Axis::new(&own.rows, 1_000, 0, 1., 600.);
        let (before, after) = (axis(&with(&[])), axis(&old));
        assert_eq!(before.kept(320. + 5., &after), 352. + 5.);
    }
}
