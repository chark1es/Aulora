//! Two versions of a file next to each other: where they differ, who changed what, and the steps
//! that make one version of both. Everything is compared by its words and values. Formats, pictures
//! and widths aren't, and stay as they are in the version that the steps begin with. Only a number
//! brings its own format along: without that a day would be a number of five digits.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use aulora_api::{
    documents::{
        CellContent, Content, Edits, GridEdit, SheetEdit, SlideEdit, TextEdit, WordEdit, Workbook,
    },
    files::{Decision, Side},
};

use crate::{
    dates::is_moment,
    look::{Beneath, Look, Spot, differ, line_change, lines, name_of, place},
    region,
    typed::{Around, meaning, means_same, numbered, said, usual},
};

/// So many steps the server makes in one edit. Each writes the file anew.
const STEPS: usize = 100;
/// Two parts with up to so many pairs of lines are compared exactly.
const EXACT: usize = 1_000_000;
/// So many letters of each version are read out.
const SPOKEN: usize = 300;

const IN_TABLE: &str = "A paragraph more or less in a table can’t be taken over by itself.";
const HIDDEN: &str = "It is next to something that isn’t shown here, so it can’t be taken over.";
const LOCKED: &str = "Part of it can’t be changed here, so it can’t be taken over by itself.";
const SLIDES: &str = "A line more or less on a slide can’t be taken over by itself.";
const NO_SHEET: &str = "Only one version has this sheet. It can’t be taken over by itself.";
const DAYS: &str =
    "The two versions count their days from different years, so this day would be another one.";
const FORMULA: &str = "Both versions have changes. A formula can read other cells in a version made of both, because \
                       rows and columns can have moved in one of them. Look at what it reads before you choose.";
const PARTED: &str = "Parts of this text look different in one of the versions. Another text written over it has one look.";
const NO_VALUE: &str = "What this cell holds can’t be written into another version.";
/// Say it with every file that has more than words.
pub const WORDS_ONLY: &str = "Only words and values are compared, and the money that an amount is in. Other formats, pictures \
                              and widths stay as in the version that the new one begins with. Only a number brings its format along, such as that of a date.";
/// Both are the same, as far as can be seen here.
pub const NO_CHANGES: &str = "Both versions have the same words and values. They differ in something that isn’t compared here, \
                              such as formats or line ends.";

/// Who has changed something since the version that both come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Current,
    Other,
    /// Both have, and each in another way.
    Both,
    /// The version that both come from isn't here any more.
    Unknown,
}

/// What can be changed where a unit stands.
#[derive(Clone, Debug, PartialEq)]
enum At {
    /// Of a text: its first byte, and the break behind it, if there is one.
    Text(usize, &'static str),
    Row(Vec<String>),
    Line {
        spot: Option<Spot>,
        locked: bool,
        in_table: bool,
    },
    Cell {
        sheet: String,
        cell: String,
        holds: CellContent,
        /// The format of its number.
        number: Option<String>,
        from_1904: bool,
        /// Parts of its text look different.
        is_parted: bool,
    },
    /// A sheet that only one version has.
    Sheet,
}

/// A line, a row, a paragraph or a cell.
#[derive(Clone, Debug, PartialEq)]
struct Unit {
    text: String,
    at: At,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Region {
    pub current: Range<usize>,
    pub other: Range<usize>,
    pub by: By,
}

impl Region {
    fn of(&self, side: Side) -> Range<usize> {
        match side {
            Side::Current => self.current.clone(),
            Side::Other => self.other.clone(),
        }
    }
}

/// A line of the picture with both versions. One side is empty where the other has more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub current: Option<usize>,
    pub other: Option<usize>,
    /// The change that it belongs to.
    pub change: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Grid,
    Word,
    Deck,
    Workbook,
}

/// Why no version can be made of both yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Nobody has chosen for this change.
    Choice(usize),
    /// This one can't be put into the other version.
    Way(usize, &'static str),
    /// What would have to be written is larger than what can be sent at once, or has more steps than
    /// the server makes.
    Room,
}

/// The units of both sides at one change, as [`key`] has them.
type BothSides<'a> = [Vec<(&'a str, &'a [String])>; 2];

/// Two versions of a file, and where they differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    kind: Kind,
    current: Vec<Unit>,
    other: Vec<Unit>,
    regions: Vec<Region>,
    rows: Vec<Row>,
}

/// A text as it is read out, and not all of a long one.
pub(crate) fn quoted(text: &str) -> String {
    let text = text.replace('\n', ". ");
    match text.char_indices().nth(SPOKEN) {
        _ if text.is_empty() => "nothing".to_owned(),
        Some((end, _)) => format!("“{}…”", &text[..end]),
        None => format!("“{text}”"),
    }
}

fn other(side: Side) -> Side {
    match side {
        Side::Current => Side::Other,
        Side::Other => Side::Current,
    }
}

// What a version consists of.

fn units(content: &Content) -> Option<(Kind, Vec<Unit>)> {
    Some(match content {
        Content::Text(text) => {
            let mut from = 0;
            let text = text.text.concat();
            let line = |line: &str| {
                let ends = ["\r\n", "\n"].into_iter().find(|own| line.ends_with(own));
                let ends = ends.unwrap_or_default();
                let at = At::Text(from, ends);
                from += line.len();
                Unit {
                    text: line[..line.len() - ends.len()].to_owned(),
                    at,
                }
            };
            (Kind::Text, text.split_inclusive('\n').map(line).collect())
        }
        Content::Grid(grid) => {
            let row = |row: &Vec<String>| Unit {
                text: row.join(" | "),
                at: At::Row(row.clone()),
            };
            (Kind::Grid, grid.rows.iter().map(row).collect())
        }
        Content::Word(_) | Content::Deck(_) => {
            let kind = match content {
                Content::Word(_) => Kind::Word,
                _ => Kind::Deck,
            };
            let line = |line: crate::look::Line| Unit {
                at: At::Line {
                    spot: line.spot,
                    locked: line.locked.is_some(),
                    in_table: line.look == Look::Cell,
                },
                text: line.text,
            };
            (kind, lines(content).into_iter().map(line).collect())
        }
        Content::Workbook(_) | Content::Pdf(_) | Content::Picture(_) => return None,
    })
}

/// Whether two units are the same. The fields of a row count, and not how they are joined.
fn key(unit: &Unit) -> (&str, &[String]) {
    match &unit.at {
        At::Row(row) => ("", row),
        _ => (&unit.text, &[]),
    }
}

/// The same number for the same units.
fn numbers<'a>(units: &'a [Unit], known: &mut HashMap<(&'a str, &'a [String]), u32>) -> Vec<u32> {
    let mut all = Vec::with_capacity(units.len());
    for unit in units {
        let next = known.len() as u32;
        all.push(*known.entry(key(unit)).or_insert(next));
    }
    all
}

// Where two lists are the same.

/// Pairs of equal places, in order.
fn pairs(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let mut found = vec![];
    let mut open = vec![(0..a.len(), 0..b.len())];
    while let Some((mut left, mut right)) = open.pop() {
        while !left.is_empty() && !right.is_empty() && a[left.start] == b[right.start] {
            found.push((left.start, right.start));
            (left.start, right.start) = (left.start + 1, right.start + 1);
        }
        while !left.is_empty() && !right.is_empty() && a[left.end - 1] == b[right.end - 1] {
            (left.end, right.end) = (left.end - 1, right.end - 1);
            found.push((left.end, right.end));
        }
        if left.is_empty() || right.is_empty() {
            continue;
        }
        if left.len().saturating_mul(right.len()) <= EXACT {
            exact(a, b, left, right, &mut found);
            continue;
        }
        // What stands exactly once on each side holds the rest in place.
        let anchors = anchors(a, b, &left, &right);
        if anchors.is_empty() {
            continue;
        }
        let (mut from, mut to) = (left.start, right.start);
        for (at, there) in anchors {
            open.push((from..at, to..there));
            found.push((at, there));
            (from, to) = (at + 1, there + 1);
        }
        open.push((from..left.end, to..right.end));
    }
    found.sort_unstable();
    found
}

/// The longest common part, by a table of all pairs.
fn exact(
    a: &[u32],
    b: &[u32],
    left: Range<usize>,
    right: Range<usize>,
    found: &mut Vec<(usize, usize)>,
) {
    let (high, wide) = (left.len(), right.len() + 1);
    let mut longest = vec![0_u32; (high + 1) * wide];
    for row in (0..high).rev() {
        for column in (0..right.len()).rev() {
            longest[row * wide + column] = if a[left.start + row] == b[right.start + column] {
                longest[(row + 1) * wide + column + 1] + 1
            } else {
                longest[(row + 1) * wide + column].max(longest[row * wide + column + 1])
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    while row < high && column < right.len() {
        if a[left.start + row] == b[right.start + column] {
            found.push((left.start + row, right.start + column));
            (row, column) = (row + 1, column + 1);
        } else if longest[(row + 1) * wide + column] >= longest[row * wide + column + 1] {
            row += 1;
        } else {
            column += 1;
        }
    }
}

/// What stands once on each side, as many as are in the same order.
fn anchors(a: &[u32], b: &[u32], left: &Range<usize>, right: &Range<usize>) -> Vec<(usize, usize)> {
    let once = |list: &[u32], range: &Range<usize>| {
        let mut places: HashMap<u32, Option<usize>> = HashMap::new();
        for at in range.clone() {
            let place = places.entry(list[at]).or_insert(Some(at));
            if *place != Some(at) {
                *place = None;
            }
        }
        places
    };
    let there = once(b, right);
    let mut both: Vec<(usize, usize)> = once(a, left)
        .into_iter()
        .filter_map(|(id, at)| Some((at?, (*there.get(&id)?)?)))
        .collect();
    both.sort_unstable();
    // The longest run whose second places grow too: each pile's top, and what lay on the pile
    // before when it came.
    let (mut tops, mut before): (Vec<usize>, Vec<Option<usize>>) = (vec![], vec![]);
    for (at, pair) in both.iter().enumerate() {
        let pile = tops.partition_point(|top| both[*top].1 < pair.1);
        before.push(pile.checked_sub(1).map(|pile| tops[pile]));
        match tops.get_mut(pile) {
            Some(top) => *top = at,
            None => tops.push(at),
        }
    }
    let mut run = vec![];
    let mut next = tops.last().copied();
    while let Some(at) = next {
        run.push(both[at]);
        next = before[at];
    }
    run.reverse();
    run
}

pub(crate) type Hunk = (Range<usize>, Range<usize>);

/// Where two lists differ.
pub(crate) fn hunks(a: &[u32], b: &[u32]) -> Vec<Hunk> {
    let (mut from, mut to) = (0, 0);
    let mut all = vec![];
    for (at, there) in pairs(a, b).into_iter().chain([(a.len(), b.len())]) {
        if at > from || there > to {
            all.push((from..at, to..there));
        }
        (from, to) = (at + 1, there + 1);
    }
    all
}

/// Changes of both sides against the version that they come from, put together where they touch.
pub(crate) fn together(current: &[Hunk], other: &[Hunk]) -> Vec<Region> {
    let (mut mine, mut theirs) = (current.iter().peekable(), other.iter().peekable());
    // How far each side has moved on against the old version, before and after this place.
    let (mut here, mut there) = ((0, 0), (0, 0));
    let mut all = vec![];
    loop {
        let next = [mine.peek(), theirs.peek()].into_iter().flatten();
        let Some(start) = next.map(|hunk| hunk.0.start).min() else {
            return all;
        };
        let (from_here, from_there) = (here, there);
        let (mut end, mut by) = (start, None);
        loop {
            let (hunk, side, moved) = if let Some(hunk) = mine.next_if(|it| it.0.start <= end) {
                (hunk, By::Current, &mut here)
            } else if let Some(hunk) = theirs.next_if(|it| it.0.start <= end) {
                (hunk, By::Other, &mut there)
            } else {
                break;
            };
            end = end.max(hunk.0.end);
            *moved = (hunk.0.end, hunk.1.end);
            by = match by {
                None => Some(side),
                Some(known) if known == side => by,
                Some(_) => Some(By::Both),
            };
        }
        // A place of the old version, counted from the last change of this side before it.
        let on = |(old, new): (usize, usize), at: usize| new + (at - old);
        all.push(Region {
            current: on(from_here, start)..on(here, end),
            other: on(from_there, start)..on(there, end),
            by: by.unwrap_or(By::Unknown),
        });
    }
}

// Workbooks: cell by cell.

/// Each filled cell of a sheet by its place.
type Cells<'a> = HashMap<&'a str, &'a CellContent>;

fn sheets(book: &Workbook) -> Vec<(&str, Cells<'_>)> {
    let mut all: Vec<(&str, Cells<'_>)> = vec![];
    for (at, sheet) in book.sheets.iter().enumerate().filter(|(_, it)| it.cells) {
        let own = book.cells.iter().filter(|cells| cells.sheet == at);
        let filled = own
            .flat_map(|cells| &cells.cells)
            .filter(|cell| cell.holds != CellContent::Empty)
            .map(|cell| (cell.at.as_str(), &cell.holds));
        all.push((&sheet.name, filled.collect()));
    }
    all
}

/// The formats of numbers.
#[derive(Default)]
struct Numbers<'a> {
    /// By the sheet and the place of the cell.
    cells: HashMap<(&'a str, &'a str), Option<&'a str>>,
    /// What a sheet gives to cells that it doesn't have.
    beneath: HashMap<&'a str, Beneath<Option<&'a str>>>,
}

impl<'a> Numbers<'a> {
    fn get(&self, of: (&'a str, &'a str)) -> Option<&'a str> {
        if let Some(own) = self.cells.get(&of) {
            return *own;
        }
        let (row, column) = place(of.1)?;
        *self.beneath.get(of.0)?.get(row, column)?
    }
}

fn number_formats(book: &Workbook) -> Numbers<'_> {
    let number = |format: u32| {
        let format = book.formats.get(format as usize);
        format.and_then(|format| format.number.as_deref())
    };
    let mut all = Numbers::default();
    for own in &book.cells {
        let Some(sheet) = book.sheets.get(own.sheet) else {
            continue;
        };
        for cell in &own.cells {
            let of = (sheet.name.as_str(), cell.at.as_str());
            all.cells.insert(of, number(cell.format));
        }
    }
    for (at, sheet) in book.sheets.iter().enumerate() {
        let beneath = Beneath::new(book, at, |format| Some(number(format)));
        all.beneath.insert(&sheet.name, beneath);
    }
    all
}

fn value(content: &CellContent, around: Around) -> String {
    let own = match content {
        CellContent::Unreadable => "A formula that can’t be shown".into(),
        _ => said(content, around),
    };
    // What it gives isn't told here, but its format says what that is of.
    let of = meaning(around.format);
    match content {
        CellContent::Formula(_) if !of.is_empty() => format!("{own}, shown as {of}"),
        _ => own,
    }
}

/// Whether the format of a cell says something about what it holds.
fn counts(content: &CellContent) -> bool {
    matches!(content, CellContent::Number(_) | CellContent::Formula(_))
}

/// The cells whose text has parts that look differently, by the sheet and the place.
fn parted(book: &Workbook) -> HashSet<(&str, &str)> {
    let mut all = HashSet::new();
    for own in &book.cells {
        if let Some(sheet) = book.sheets.get(own.sheet) {
            let places = own.parted.iter();
            all.extend(places.map(|at| (sheet.name.as_str(), at.as_str())));
        }
    }
    all
}

/// What a cell of one version holds, and what that means there.
#[derive(Clone, Copy)]
struct Held<'a> {
    holds: &'a CellContent,
    is_parted: bool,
    number: Option<&'a str>,
    from_1904: bool,
}

impl Held<'_> {
    /// The same number can be another amount or another day.
    fn means_same(&self, other: &Self) -> bool {
        if self.holds != other.holds || !counts(self.holds) {
            return self.holds == other.holds;
        }
        let is_of = means_same(self.holds, self.number, other.number);
        let is_counted = self.from_1904 == other.from_1904 || !self.number.is_some_and(is_moment);
        is_of && is_counted
    }
}

fn by<T: PartialEq>(current: &T, other: &T, base: Option<&T>) -> By {
    match base {
        None => By::Unknown,
        Some(base) if base == other => By::Current,
        Some(base) if base == current => By::Other,
        Some(_) => By::Both,
    }
}

fn workbooks(
    current: &Workbook,
    other: &Workbook,
    base: Option<&Workbook>,
    region: region::Region,
) -> Comparison {
    const EMPTY: &CellContent = &CellContent::Empty;
    let (here, there) = (sheets(current), sheets(other));
    let old = base.map(sheets);
    let (mine_are, theirs_are) = (number_formats(current), number_formats(other));
    let old_are = base.map(number_formats).unwrap_or_default();
    let (mine_look, theirs_look) = (parted(current), parted(other));
    let mut made = Comparison {
        kind: Kind::Workbook,
        current: vec![],
        other: vec![],
        regions: vec![],
        rows: vec![],
    };
    let mut add = |left: Unit, right: Unit, by: By| {
        let at = made.regions.len();
        made.current.push(left);
        made.other.push(right);
        made.regions.push(Region {
            current: at..at + 1,
            other: at..at + 1,
            by,
        });
    };
    let known: BTreeSet<&str> = here.iter().map(|(name, _)| *name).collect();
    let new = there.iter().filter(|(name, _)| !known.contains(name));
    for (name, _) in here.iter().chain(new) {
        let cells = |all: &[(&str, Cells<'_>)]| {
            let own = all.iter().find(|(own, _)| own == name)?;
            let cells = own
                .1
                .iter()
                .map(|(at, holds)| ((*at).to_owned(), (*holds).clone()));
            Some(cells.collect::<HashMap<String, CellContent>>())
        };
        let (left, right) = (cells(&here), cells(&there));
        let before = old.as_deref().map(cells);
        let (Some(left), Some(right)) = (&left, &right) else {
            let sheet = |is: bool| Unit {
                text: if is {
                    format!("Sheet “{name}”")
                } else {
                    String::new()
                },
                at: At::Sheet,
            };
            let was = before.as_ref().map(Option::is_some);
            let by = by(&left.is_some(), &right.is_some(), was.as_ref());
            add(sheet(left.is_some()), sheet(right.is_some()), by);
            continue;
        };
        let places: BTreeSet<(usize, usize, &String)> = left
            .keys()
            .chain(right.keys())
            .filter_map(|at| place(at).map(|(row, column)| (row, column, at)))
            .collect();
        for (_, _, at) in places {
            let place = (*name, at.as_str());
            let mine = Held {
                holds: left.get(at).unwrap_or(EMPTY),
                is_parted: mine_look.contains(&place),
                number: mine_are.get(place),
                from_1904: current.from_1904,
            };
            let theirs = Held {
                holds: right.get(at).unwrap_or(EMPTY),
                is_parted: theirs_look.contains(&place),
                number: theirs_are.get(place),
                from_1904: other.from_1904,
            };
            if mine.means_same(&theirs) {
                continue;
            }
            // A sheet that is new since then was empty before.
            let was = before.as_ref().map(|cells| Held {
                holds: cells
                    .as_ref()
                    .and_then(|cells| cells.get(at))
                    .unwrap_or(EMPTY),
                is_parted: false,
                number: old_are.get(place),
                from_1904: base.is_some_and(|base| base.from_1904),
            });
            // One can have changed the amount, and the other the money that it is in.
            let is_number = counts(mine.holds) || counts(theirs.holds);
            let key = |own: Held<'_>| {
                let format = is_number.then(|| usual(own.number).to_owned());
                let is_counted = is_number && own.from_1904;
                (own.holds.clone(), format, is_counted)
            };
            // A new text drops the looks of the old one's parts, and which those are isn't known here.
            let is_parted = mine.is_parted || theirs.is_parted;
            let was = was.filter(|_| !is_parted).map(key);
            let by = by(&key(mine), &key(theirs), was.as_ref());
            let unit = |own: Held<'_>| {
                let around = Around {
                    format: own.number,
                    region,
                    from_1904: own.from_1904,
                    ..Around::default()
                };
                Unit {
                    text: value(own.holds, around),
                    at: At::Cell {
                        sheet: (*name).to_owned(),
                        cell: at.clone(),
                        holds: own.holds.clone(),
                        number: own.number.map(str::to_owned),
                        from_1904: own.from_1904,
                        is_parted: own.is_parted,
                    },
                }
            };
            add(unit(mine), unit(theirs), by);
        }
    }
    made.rows = (0..made.regions.len())
        .map(|at| Row {
            current: Some(at),
            other: Some(at),
            change: Some(at),
        })
        .collect();
    made
}

impl Comparison {
    /// Compares two whole versions. `base` is the one that both come from, if it is still there.
    /// Nothing for what has no words or values, such as a picture.
    /// Numbers have a point, for whoever doesn't know the region.
    pub fn new(current: &Content, other: &Content, base: Option<&Content>) -> Option<Self> {
        Self::in_region(current, other, base, region::Region::default())
    }

    /// The same with numbers as people write them there.
    pub fn in_region(
        current: &Content,
        other: &Content,
        base: Option<&Content>,
        region: region::Region,
    ) -> Option<Self> {
        if let (Content::Workbook(current), Content::Workbook(other)) = (current, other) {
            let base = base.and_then(|base| match base {
                Content::Workbook(base) => Some(base),
                _ => None,
            });
            return Some(workbooks(current, other, base, region));
        }
        let ((kind, current), (same, other)) = (units(current)?, units(other)?);
        if kind != same {
            return None;
        }
        let base = base.and_then(units).filter(|(own, _)| *own == kind);
        let (here, there, old) = {
            let mut known = HashMap::new();
            let here = numbers(&current, &mut known);
            let there = numbers(&other, &mut known);
            let old = base.as_ref().map(|(_, base)| numbers(base, &mut known));
            (here, there, old)
        };
        let mut regions = match &old {
            Some(old) => together(&hunks(old, &here), &hunks(old, &there)),
            None => {
                let region = |(current, other)| Region {
                    current,
                    other,
                    by: By::Unknown,
                };
                hunks(&here, &there).into_iter().map(region).collect()
            }
        };
        // Both have made the same change.
        regions.retain(|it| here[it.current.clone()] != there[it.other.clone()]);
        let mut rows = vec![];
        let (mut left, mut right) = (0, 0);
        for (at, region) in regions.iter().enumerate() {
            rows.extend(
                (left..region.current.start)
                    .zip(right..region.other.start)
                    .map(alike),
            );
            let (mine, theirs) = (region.current.clone(), region.other.clone());
            rows.extend((0..mine.len().max(theirs.len())).map(|nth| Row {
                current: mine.clone().nth(nth),
                other: theirs.clone().nth(nth),
                change: Some(at),
            }));
            (left, right) = (mine.end, theirs.end);
        }
        rows.extend((left..current.len()).zip(right..other.len()).map(alike));
        Some(Self {
            kind,
            current,
            other,
            regions,
            rows,
        })
    }

    /// How many places differ.
    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The first row of a change.
    pub fn row_of(&self, change: usize) -> Option<usize> {
        self.rows.iter().position(|row| row.change == Some(change))
    }

    fn side(&self, side: Side) -> &[Unit] {
        match side {
            Side::Current => &self.current,
            Side::Other => &self.other,
        }
    }

    /// The words of a line, from a [`Row`].
    pub fn line(&self, side: Side, at: usize) -> &str {
        self.side(side).get(at).map_or("", |unit| &unit.text)
    }

    pub fn by(&self, change: usize) -> By {
        self.regions.get(change).map_or(By::Unknown, |it| it.by)
    }

    /// What a side has at a change, line by line.
    pub fn text(&self, change: usize, side: Side) -> String {
        let Some(region) = self.regions.get(change) else {
            return String::new();
        };
        let units = self.side(side)[region.of(side)].iter();
        let texts: Vec<&str> = units.map(|unit| unit.text.as_str()).collect();
        texts.join("\n")
    }

    /// Where the text of a change differs, in bytes of each side's [`text`](Self::text).
    pub fn apart(&self, change: usize) -> (Range<usize>, Range<usize>) {
        let (old, new) = (
            self.text(change, Side::Current),
            self.text(change, Side::Other),
        );
        let Some((range, typed)) = differ(&old, &new) else {
            return (0..0, 0..0);
        };
        let there = range.start..range.start + typed.len();
        (range, there)
    }

    /// Where a change is, such as `Line 12` or `Budget, B7`.
    pub fn place(&self, change: usize) -> String {
        let Some(region) = self.regions.get(change) else {
            return String::new();
        };
        let unit = self.current.get(region.current.start);
        if let Some(At::Cell { sheet, cell, .. }) = unit.map(|unit| &unit.at) {
            return format!("{sheet}, {cell}");
        }
        let name = match self.kind {
            Kind::Workbook => return "A whole sheet".into(),
            Kind::Text => "Line",
            Kind::Grid => "Row",
            Kind::Word => "Paragraph",
            Kind::Deck => "Line",
        };
        let Range { start, end } = region.current;
        match end - start {
            0 if start == 0 => "At the beginning".into(),
            0 => format!("After {} {start}", name.to_lowercase()),
            1 => format!("{name} {end}"),
            _ => format!("{name}s {} to {end}", start + 1),
        }
    }

    /// All about a change in one sentence, for a screen reader.
    pub fn spoken(&self, change: usize, pick: Option<Side>) -> String {
        let who = match self.by(change) {
            By::Current => "Only the current version has changed this.",
            By::Other => "Only the other version has changed this.",
            By::Both => "Both versions have changed this.",
            By::Unknown => "The versions differ here.",
        };
        let read = |side| quoted(&self.text(change, side));
        let warning = self.warning(change);
        let warning = warning.map_or(String::new(), |words| format!(" {words}"));
        let taken = match pick {
            Some(Side::Current) => "The current one is taken.",
            Some(Side::Other) => "The other one is taken.",
            None => "Nothing is chosen yet.",
        };
        format!(
            "Change {} of {}, {}. {who}{warning} Current: {}. Other: {}. {taken}",
            change + 1,
            self.len(),
            self.place(change),
            read(Side::Current),
            read(Side::Other),
        )
    }

    /// Whether to say [`WORDS_ONLY`].
    pub fn has_more_than_words(&self) -> bool {
        !matches!(self.kind, Kind::Text | Kind::Grid)
    }

    /// Whether a version made of both can have changes of each. Then a formula of one meets cells
    /// of the other.
    fn is_mixed(&self) -> bool {
        let changed = |side: By| {
            let mut all = self.regions.iter();
            all.any(|region| {
                !matches!(
                    (region.by, side),
                    (By::Current, By::Other) | (By::Other, By::Current)
                )
            })
        };
        self.len() > 1 && changed(By::Current) && changed(By::Other)
    }

    fn has_formula(&self, region: &Region, side: Side) -> bool {
        self.side(side)[region.of(side)].iter().any(|unit| {
            matches!(
                unit.at,
                At::Cell {
                    holds: CellContent::Formula(_),
                    ..
                }
            )
        })
    }

    /// What somebody should know before they choose. The server looks once more at what each formula
    /// reads, and says so if that would be something else.
    pub fn warning(&self, change: usize) -> Option<&'static str> {
        let region = self.regions.get(change)?;
        let is = [Side::Current, Side::Other]
            .into_iter()
            .any(|side| self.has_formula(region, side));
        if is && self.is_mixed() {
            return Some(FORMULA);
        }
        let is_parted = |unit: &Unit| {
            matches!(
                unit.at,
                At::Cell {
                    is_parted: true,
                    ..
                }
            )
        };
        let mut both = [Side::Current, Side::Other].into_iter();
        both.any(|side| self.side(side)[region.of(side)].iter().any(is_parted))
            .then_some(PARTED)
    }

    /// What is chosen before anybody has looked: a change that only one side has made. Where both
    /// have changed the same, somebody has to say, and also for a formula that would meet changes
    /// of the other side.
    pub fn first_picks(&self) -> Vec<Option<Side>> {
        let is_mixed = self.is_mixed();
        let pick = |region: &Region| {
            let side = match region.by {
                By::Current => Side::Current,
                By::Other => Side::Other,
                By::Both | By::Unknown => return None,
            };
            (!is_mixed || !self.has_formula(region, side)).then_some(side)
        };
        self.regions.iter().map(pick).collect()
    }

    /// The choices for a newer comparison of the same file. Whatever somebody has chosen stays for
    /// the same place, if both sides still have the same there. Where that isn't certain, the choice
    /// begins anew: one that goes elsewhere would be nobody's.
    pub fn carry(&self, picks: &[Option<Side>], new: &Self) -> Vec<Option<Side>> {
        let (before, first) = (self.first_picks(), new.first_picks());
        let pick = |(known, first): (Option<usize>, Option<Side>)| {
            let kept = known.and_then(|at| {
                let pick = picks.get(at).copied().flatten()?;
                // What was chosen by itself isn't once somebody has to say.
                (first.is_some() || before[at] != Some(pick)).then_some(pick)
            });
            kept.or(first)
        };
        self.found_in(new)
            .into_iter()
            .zip(first)
            .map(pick)
            .collect()
    }

    /// For each change of a newer comparison the one of this that it is, if that is certain.
    fn found_in(&self, new: &Self) -> Vec<Option<usize>> {
        if self.kind != new.kind {
            return vec![None; new.len()];
        }
        if self.kind == Kind::Workbook {
            let known: HashMap<(&str, &str), usize> =
                (0..self.len()).map(|at| (self.cell_of(at), at)).collect();
            let found = |at: usize| {
                let old = *known.get(&new.cell_of(at))?;
                let both = |of: &Self, at: usize| {
                    let region = &of.regions[at];
                    [Side::Current, Side::Other].map(|side| of.side(side)[region.of(side)].to_vec())
                };
                // With the values themselves: `1` can be a number or a text.
                (both(self, old) == both(new, at)).then_some(old)
            };
            return (0..new.len()).map(found).collect();
        }
        // Most of the time only one side has moved on. Places of the other one are still the same.
        let still = [Side::Other, Side::Current];
        let still = still
            .into_iter()
            .find(|side| self.side(*side) == new.side(*side));
        if let Some(side) = still {
            let place = |of: &Self, at: usize| {
                let Range { start, end } = of.regions[at].of(side);
                (start, end)
            };
            let known: HashMap<(usize, usize), usize> =
                (0..self.len()).map(|at| (place(self, at), at)).collect();
            let found = |at: usize| {
                let old = *known.get(&place(new, at))?;
                (self.words_of(old) == new.words_of(at)).then_some(old)
            };
            return (0..new.len()).map(found).collect();
        }
        // Otherwise only what there is once can be told from everything else.
        fn once(of: &Comparison) -> HashMap<BothSides<'_>, Option<usize>> {
            let mut all = HashMap::new();
            for at in 0..of.len() {
                all.entry(of.words_of(at))
                    .and_modify(|known| *known = None)
                    .or_insert(Some(at));
            }
            all
        }
        let (known, now) = (once(self), once(new));
        let found = |at: usize| {
            let words = new.words_of(at);
            now.get(&words).copied().flatten()?;
            known.get(&words).copied().flatten()
        };
        (0..new.len()).map(found).collect()
    }

    /// Which cell a change of a workbook is, or which sheet.
    fn cell_of(&self, change: usize) -> (&str, &str) {
        let region = &self.regions[change];
        let (left, right) = (
            &self.current[region.current.start],
            &self.other[region.other.start],
        );
        match &left.at {
            At::Cell { sheet, cell, .. } => (sheet, cell),
            _ if left.text.is_empty() => ("", &right.text),
            _ => ("", &left.text),
        }
    }

    /// What both sides have at a change, field by field.
    fn words_of(&self, change: usize) -> BothSides<'_> {
        let region = &self.regions[change];
        let words = |side: Side| self.side(side)[region.of(side)].iter().map(key).collect();
        [words(Side::Current), words(Side::Other)]
    }

    /// What to send so that the file becomes what was chosen. It begins with the side on which
    /// everything chosen from the other one can be written.
    pub fn decision(&self, picks: &[Option<Side>]) -> Result<Decision, Missing> {
        self.decision_within(picks, usize::MAX)
    }

    /// The same if the steps may have only so many bytes. If they are too many on one side, it begins
    /// with the other: what is large can stand there already.
    pub fn decision_within(
        &self,
        picks: &[Option<Side>],
        most: usize,
    ) -> Result<Decision, Missing> {
        let mut chosen = vec![];
        for at in 0..self.len() {
            let pick = picks.get(at).copied().flatten();
            chosen.push(pick.ok_or(Missing::Choice(at))?);
        }
        for side in [Side::Current, Side::Other] {
            if !chosen.is_empty() && chosen.iter().all(|pick| *pick == side) {
                return Ok(Decision::Keep { side });
            }
        }
        let begin = |side| {
            let edits = self.steps(&chosen, side)?;
            let size = || serde_json::to_string(&edits).map_or(usize::MAX, |text| text.len());
            if rounds(&edits) > STEPS || most < usize::MAX && size() > most {
                return Err(Missing::Room);
            }
            Ok(Decision::Edited { side, edits })
        };
        let from_current = begin(Side::Current);
        if from_current.is_ok() {
            return from_current;
        }
        match begin(Side::Other) {
            Err(Missing::Room) => Err(Missing::Room),
            Err(_) => from_current,
            from_other => from_other,
        }
    }

    /// From the last change to the first, so that none moves the place of another.
    fn steps(&self, chosen: &[Side], onto: Side) -> Result<Edits, Missing> {
        let mut all = match self.kind {
            Kind::Text => Edits::Text(vec![]),
            Kind::Grid => Edits::Grid(vec![]),
            Kind::Word => Edits::Word(vec![]),
            Kind::Deck => Edits::Deck(vec![]),
            Kind::Workbook => Edits::Workbook(vec![]),
        };
        for (at, region) in self.regions.iter().enumerate().rev() {
            if chosen[at] != onto {
                let way = self.over(region, onto, &mut all);
                way.map_err(|why| Missing::Way(at, why))?;
            }
        }
        if let Edits::Workbook(steps) = &mut all {
            *steps = arranged(std::mem::take(steps));
        }
        Ok(all)
    }

    /// Writes what the other side has at a place over what `onto` has there.
    fn over(&self, region: &Region, onto: Side, all: &mut Edits) -> Result<(), &'static str> {
        let own = region.of(onto);
        let (mine, theirs) = (self.side(onto), self.side(other(onto)));
        let new = &theirs[region.of(other(onto))];
        match all {
            Edits::Text(steps) => steps.push(text_over(mine, own, new)),
            Edits::Grid(steps) => {
                let row = own.start;
                steps.extend(own.map(|_| GridEdit::RemoveRow { row }));
                steps.extend(new.iter().rev().filter_map(|unit| match &unit.at {
                    At::Row(values) => Some(GridEdit::InsertRow {
                        row,
                        values: values.clone(),
                    }),
                    _ => None,
                }));
            }
            Edits::Workbook(steps) => {
                for (old, new) in mine[own].iter().zip(new) {
                    steps.extend(cell_over(old, new)?);
                }
            }
            Edits::Word(_) | Edits::Deck(_) => lines_over(mine, own, new, all)?,
            Edits::Pdf(_) | Edits::Picture(_) => return Err(HIDDEN),
        }
        Ok(())
    }
}

/// How many steps the server makes of these. What is typed or set in different places right after
/// each other is one, see `steps` in the engine's `change.rs`. A text has no such limit.
fn rounds(edits: &Edits) -> usize {
    let places: Vec<Option<String>> = match edits {
        Edits::Grid(all) => return all.len(),
        Edits::Word(all) => {
            let place = |edit: &WordEdit| match edit {
                WordEdit::Type { paragraph, .. } => Some(paragraph.to_string()),
                _ => None,
            };
            all.iter().map(place).collect()
        }
        Edits::Deck(all) => {
            let place = |edit: &SlideEdit| match edit {
                SlideEdit::Type {
                    slide,
                    text,
                    paragraph,
                    ..
                } => Some(format!("{slide} {text} {paragraph}")),
                _ => None,
            };
            all.iter().map(place).collect()
        }
        Edits::Workbook(all) => {
            let place = |edit: &SheetEdit| match edit {
                SheetEdit::Set { sheet, cell, .. } => {
                    Some(format!("{}!{}", sheet.to_lowercase(), cell.to_uppercase()))
                }
                _ => None,
            };
            all.iter().map(place).collect()
        }
        _ => return 0,
    };
    let (mut taken, mut count) = (HashSet::<String>::new(), 0);
    for place in places {
        let joins = |place: &String| !taken.is_empty() && !taken.contains(place);
        if !place.as_ref().is_some_and(joins) {
            taken.clear();
            count += 1;
        }
        taken.extend(place);
    }
    count
}

/// The same steps with all values first, which are one step for the server, and the formats of cells
/// below each other as one.
fn arranged(steps: Vec<SheetEdit>) -> Vec<SheetEdit> {
    let mut all = vec![];
    let mut formats = BTreeMap::<(String, usize, String), Vec<usize>>::new();
    for step in steps {
        if let SheetEdit::FormatCells {
            sheet,
            range,
            format,
        } = &step
            && let (Some(number), Some((row, column))) = (&format.number, place(range))
        {
            let key = (sheet.clone(), column, number.clone());
            formats.entry(key).or_default().push(row);
        } else {
            all.push(step);
        }
    }
    for ((sheet, column, number), mut rows) in formats {
        rows.sort_unstable();
        for run in rows.chunk_by(|a, b| *a + 1 == *b) {
            let range = match run {
                [one] => name_of(*one, column),
                _ => {
                    let last = name_of(run[run.len() - 1], column);
                    format!("{}:{last}", name_of(run[0], column))
                }
            };
            all.push(numbered(&sheet, &range, Some(&number)));
        }
    }
    all
}

fn alike((current, other): (usize, usize)) -> Row {
    Row {
        current: Some(current),
        other: Some(other),
        change: None,
    }
}

/// The server writes breaks as the lines around have them.
fn text_over(mine: &[Unit], own: Range<usize>, new: &[Unit]) -> TextEdit {
    let ends = |unit: &Unit| match unit.at {
        At::Text(_, ends) => ends,
        _ => "",
    };
    let end_of = |unit: &Unit| match unit.at {
        At::Text(from, ends) => from + unit.text.len() + ends.len(),
        _ => 0,
    };
    let before = own.start.checked_sub(1).map(|at| &mine[at]);
    let start = before.map_or(0, end_of);
    let last = own.end == mine.len();
    let mut text = String::new();
    // The file's last line can have no break of its own.
    if before.is_some_and(|unit| ends(unit).is_empty()) && !new.is_empty() {
        text.push('\n');
    }
    for (nth, unit) in new.iter().enumerate() {
        text.push_str(&unit.text);
        if nth + 1 < new.len() || !last || !ends(unit).is_empty() {
            text.push('\n');
        }
    }
    let seen: String = mine[own]
        .iter()
        .flat_map(|unit| [unit.text.as_str(), ends(unit)])
        .collect();
    TextEdit {
        start,
        end: start + seen.len(),
        seen,
        new: text,
    }
}

fn cell_over(old: &Unit, new: &Unit) -> Result<Vec<SheetEdit>, &'static str> {
    let (
        At::Cell {
            sheet,
            cell,
            holds,
            number,
            from_1904,
            ..
        },
        At::Cell {
            holds: content,
            number: theirs,
            from_1904: there,
            ..
        },
    ) = (&old.at, &new.at)
    else {
        return Err(NO_SHEET);
    };
    let odd = matches!(holds, CellContent::Unreadable)
        || matches!(content, CellContent::Unreadable | CellContent::Error(_));
    if odd {
        return Err(NO_VALUE);
    }
    let mut steps = vec![];
    // Only what it is of can be another one.
    if holds != content {
        steps.push(SheetEdit::Set {
            sheet: sheet.clone(),
            cell: cell.clone(),
            seen: holds.clone(),
            content: content.clone(),
            number: None,
        });
    }
    let counts = counts(content);
    if counts && from_1904 != there && theirs.as_deref().is_some_and(is_moment) {
        return Err(DAYS);
    }
    if counts && number != theirs {
        steps.push(numbered(sheet, cell, theirs.as_deref()));
    }
    Ok(steps)
}

/// The number of a paragraph that can get another beside it, or go.
fn paragraph(unit: &Unit) -> Result<usize, &'static str> {
    match unit.at {
        At::Line { in_table: true, .. } => Err(IN_TABLE),
        At::Line {
            spot: Some(Spot::Paragraph(index)),
            ..
        } => Ok(index),
        _ => Err(HIDDEN),
    }
}

/// Paragraphs of Word and lines of slides. What comes last in the file is written first.
fn lines_over(
    mine: &[Unit],
    own: Range<usize>,
    new: &[Unit],
    all: &mut Edits,
) -> Result<(), &'static str> {
    let common = own.len().min(new.len());
    let (pairs, rest) = (own.start..own.start + common, own.start + common..own.end);
    if new.len() != own.len() {
        let Edits::Word(steps) = all else {
            return Err(SLIDES);
        };
        for unit in new[common..].iter().rev() {
            paragraph(unit)?;
            if matches!(unit.at, At::Line { locked: true, .. }) {
                return Err(LOCKED);
            }
            // Behind the one before it, or in front of the first of all.
            let (beside, front) = match pairs.end.checked_sub(1) {
                Some(before) => (&mine[before], false),
                None => (mine.first().ok_or(HIDDEN)?, true),
            };
            let index = paragraph(beside)?;
            steps.push(WordEdit::SplitParagraph {
                paragraph: index,
                seen: beside.text.clone(),
                at: if front {
                    0
                } else {
                    beside.text.chars().count()
                },
            });
            if !unit.text.is_empty() {
                steps.push(WordEdit::Type {
                    paragraph: if front { index } else { index + 1 },
                    seen: String::new(),
                    start: 0,
                    end: 0,
                    new: unit.text.clone(),
                });
            }
        }
        for unit in mine[rest].iter().rev() {
            steps.push(WordEdit::RemoveParagraph {
                paragraph: paragraph(unit)?,
                seen: unit.text.clone(),
            });
        }
    }
    for (old, new) in mine[pairs].iter().zip(new).rev() {
        if old.text == new.text {
            continue;
        }
        let (
            At::Line { spot, locked, .. },
            At::Line {
                spot: there,
                locked: held,
                ..
            },
        ) = (&old.at, &new.at)
        else {
            return Err(HIDDEN);
        };
        let (Some(spot), Some(_)) = (spot, there) else {
            return Err(HIDDEN);
        };
        if *locked || *held {
            return Err(LOCKED);
        }
        match (&mut *all, line_change(*spot, &old.text, &new.text)) {
            (Edits::Word(steps), Some(Edits::Word(more))) => steps.extend(more),
            (Edits::Deck(steps), Some(Edits::Deck(more))) => steps.extend(more),
            _ => return Err(HIDDEN),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::with_steps;
    use aulora_api::documents::{
        Block, Cell, CellFormat, Grid, Lined, Locked, Paragraph, Sheet, Text, Word,
    };
    use aulora_api::documents::{Cells as Filled, Table, TableCell, TableRow};

    fn text(text: &str) -> Content {
        Content::Text(Text {
            text: vec![text.into()],
            ..Text::default()
        })
    }

    fn compared(current: &str, other: &str, base: Option<&str>) -> Comparison {
        let base = base.map(text);
        Comparison::new(&text(current), &text(other), base.as_ref()).unwrap()
    }

    /// The text that these choices make, as the server would.
    fn made(current: &str, other: &str, both: &Comparison, picks: &[Option<Side>]) -> String {
        match both.decision(picks).unwrap() {
            Decision::Keep { side } => match side {
                Side::Current => current.to_owned(),
                Side::Other => other.to_owned(),
            },
            Decision::Edited { side, edits } => {
                let begin = if side == Side::Current {
                    current
                } else {
                    other
                };
                with_steps(begin, &edits).expect("each step fits")
            }
            decision => panic!("{decision:?}"),
        }
    }

    const CURRENT: Option<Side> = Some(Side::Current);
    const OTHER: Option<Side> = Some(Side::Other);

    #[test]
    fn a_change_of_one_side_alone_is_chosen_and_nobody_s_is_lost() {
        let base = "one\ntwo\nthree\nfour\nfive\n";
        let current = "ONE\ntwo\nthree\nfour\nfive\n";
        let other = "one\ntwo\nthree\nfour\nfive\nsix\n";
        let both = compared(current, other, Some(base));
        assert_eq!(
            (both.len(), both.by(0), both.by(1)),
            (2, By::Current, By::Other)
        );
        let picks = both.first_picks();
        assert_eq!(picks, [CURRENT, OTHER]);
        let new = made(current, other, &both, &picks);
        assert_eq!(new, "ONE\ntwo\nthree\nfour\nfive\nsix\n");
        // And the other way round.
        assert_eq!(made(current, other, &both, &[OTHER, CURRENT]), base);
        assert_eq!(
            (both.place(0), both.place(1)),
            ("Line 1".into(), "After line 5".into())
        );
    }

    #[test]
    fn where_both_have_changed_the_same_somebody_has_to_say() {
        let both = compared("a\nred\nb\n", "a\nblue\nb\n", Some("a\ngreen\nb\n"));
        assert_eq!((both.len(), both.by(0)), (1, By::Both));
        assert_eq!(both.first_picks(), [None]);
        assert_eq!(both.decision(&[None]).unwrap_err(), Missing::Choice(0));
        // Whoever takes all of one side gets that very version, with all that isn't compared.
        let keep = both.decision(&[OTHER]).unwrap();
        assert!(matches!(keep, Decision::Keep { side: Side::Other }));
        // The same change on both sides is none.
        let same = compared("a\nred\n", "a\nred\n", Some("a\ngreen\n"));
        assert!(same.is_empty());
        // Without the old version nobody can say who it was.
        let unknown = compared("a\nred\n", "a\nblue\n", None);
        assert_eq!(
            (unknown.by(0), unknown.first_picks()),
            (By::Unknown, vec![None])
        );
    }

    #[test]
    fn a_large_part_is_not_written_if_one_side_has_it_already() {
        let large = |letter: &str| letter.repeat(6_000);
        let current = format!("{}\nsame\none\n", large("a"));
        let other = format!("{}\nsame\ntwo\n", large("b"));
        let both = compared(&current, &other, None);
        let picks = [OTHER, CURRENT];
        let side_of = |decision: Result<Decision, Missing>| match decision {
            Ok(Decision::Edited { side, .. }) => Ok(side),
            Ok(other) => panic!("{other:?}"),
            Err(why) => Err(why),
        };
        // The first line of the other one is large, and so is what it would take the place of.
        assert_eq!(side_of(both.decision(&picks)), Ok(Side::Current));
        let within = both.decision_within(&picks, 10_000);
        assert_eq!(side_of(within), Ok(Side::Other));
        assert_eq!(
            side_of(both.decision_within(&picks, 10)),
            Err(Missing::Room)
        );
        // One version as a whole needs no steps.
        let whole = both.decision_within(&[OTHER, OTHER], 10);
        assert!(matches!(whole, Ok(Decision::Keep { side: Side::Other })));
    }

    /// Every choice of every pair of small texts makes a text that has exactly what was chosen.
    #[test]
    fn any_choice_makes_what_it_says() {
        let texts = [
            "",
            "a",
            "a\n",
            "b\n",
            "a\nb",
            "a\nb\n",
            "b\na\n",
            "a\nc\nb\n",
            "c\nb\nd",
            "a\r\nb\r\n",
            "x\na\nb\n",
            "a\nb\nx\ny\n",
        ];
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        for current in texts {
            for other in texts {
                for base in [None, Some("a\nb\n"), Some("")] {
                    let both = compared(current, other, base);
                    for choice in 0..1_usize << both.len() {
                        let pick = |at| {
                            Some(if choice >> at & 1 == 1 {
                                Side::Other
                            } else {
                                Side::Current
                            })
                        };
                        let picks: Vec<Option<Side>> = (0..both.len()).map(pick).collect();
                        let mut wanted = vec![];
                        for row in both.rows() {
                            let side = row.change.map_or(Side::Current, |at| picks[at].unwrap());
                            let line = match side {
                                Side::Current => row.current,
                                Side::Other => row.other,
                            };
                            wanted.extend(line.map(|at| both.line(side, at).to_owned()));
                        }
                        let new = made(current, other, &both, &picks);
                        let from = format!("{current:?} {other:?} {base:?} {picks:?} {new:?}");
                        assert_eq!(lines(&new), wanted, "{from}");
                    }
                }
            }
        }
    }

    #[test]
    fn long_texts_are_compared_by_what_stands_there_once() {
        let line = |at: usize| format!("line {at}\n");
        let old: String = (0..5_000).map(line).collect();
        let current = old.replace("line 20\n", "line twenty\n");
        let other = old
            .replace("line 100\n", "")
            .replace("line 4500\n", "a\nb\n");
        let both = compared(&current, &other, Some(&old));
        assert_eq!(both.len(), 3);
        assert_eq!(both.place(0), "Line 21");
        let new = made(&current, &other, &both, &both.first_picks());
        assert!(new.contains("line twenty\n") && new.contains("a\nb\n"));
        assert!(!new.contains("line 100\n"));
        // Without anything that stands there once, it is one large change.
        let (many, more) = ("x\n".repeat(3_000), "y\nx\n".repeat(1_500) + "z\n");
        let both = compared(&many, &more, None);
        assert!(!both.is_empty());
        let all = vec![OTHER; both.len()];
        assert_eq!(made(&many, &more, &both, &all), more);
    }

    #[test]
    fn a_change_is_read_out_with_its_place_and_both_sides() {
        let both = compared("a\nred tiles\n", "a\nred slate\nnew\n", Some("a\nred\n"));
        assert_eq!(
            both.spoken(0, None),
            "Change 1 of 1, Line 2. Both versions have changed this. Current: “red tiles”. \
             Other: “red slate. new”. Nothing is chosen yet."
        );
        assert!(both.spoken(0, OTHER).ends_with("The other one is taken."));
        let long = "é".repeat(SPOKEN + 1);
        let both = compared(&long, "", None);
        assert!(
            both.spoken(0, None)
                .contains(&format!("“{}…”", "é".repeat(SPOKEN)))
        );
        assert!(both.spoken(0, None).contains("Other: nothing."));
    }

    #[test]
    fn what_differs_inside_a_line_is_marked() {
        let both = compared("blue tiles\n", "blue slates\n", None);
        let (here, there) = both.apart(0);
        let (current, other) = (both.text(0, Side::Current), both.text(0, Side::Other));
        assert_eq!((&current[here], &other[there]), ("til", "slat"));
    }

    #[test]
    fn choices_stay_when_a_newer_version_comes() {
        let base = "a\nb\nc\nd\ne\n";
        let other = "A2\nb\nC2\nd\ne\n";
        let old = compared("A1\nb\nC1\nd\ne\n", other, Some(base));
        let picks = [OTHER, CURRENT];
        // Somebody has saved another first line meanwhile, and one at the end.
        let new = compared("A3\nb\nC1\nd\nE3\n", other, Some(base));
        assert_eq!(new.len(), 3);
        assert_eq!(old.carry(&picks, &new), [None, CURRENT, CURRENT]);
    }

    #[test]
    fn a_choice_never_goes_to_another_place_that_reads_the_same() {
        // Mira takes the other one's first line and leaves the second one.
        let (base, other) = ("0\nm\n0\n", "2\nm\n2\n");
        let old = compared("1\nm\n1\n", other, Some(base));
        // Then the first one is the same on both sides, and only the second one is left.
        let new = compared("2\nm\n1\n", other, Some(base));
        assert_eq!(
            (old.len(), new.len(), new.place(0)),
            (2, 1, "Line 3".into())
        );
        assert_eq!(old.carry(&[OTHER, CURRENT], &new), [CURRENT]);
        assert_eq!(old.carry(&[CURRENT, OTHER], &new), [OTHER]);
        // If both have moved on, nobody can say which of the two it was.
        let both = compared("2\nm\n1\nend\n", "2\nm\n2\nlast\n", Some(base));
        assert_eq!(old.carry(&[OTHER, CURRENT], &both), [None]);
    }

    #[test]
    fn rows_of_a_csv_file_are_taken_as_they_are() {
        let grid = |rows: &[&[&str]]| {
            let row = |row: &&[&str]| row.iter().map(|text| (*text).to_owned()).collect();
            Content::Grid(Grid {
                rows: rows.iter().map(row).collect(),
            })
        };
        let base = grid(&[&["Item", "Cost"], &["Tiles", "12"]]);
        let current = grid(&[&["Item", "Cost"], &["Tiles", "14"]]);
        let other = grid(&[&["Item", "Cost"], &["Nails", "3"], &["Tiles", "12"]]);
        let both = Comparison::new(&current, &other, Some(&base)).unwrap();
        assert_eq!(both.first_picks(), [None], "they touch each other");
        let both = Comparison::new(&current, &other, None).unwrap();
        assert_eq!(both.text(0, Side::Other), "Nails | 3\nTiles | 12");
        // Fields that read alike and are others.
        let one = grid(&[&["a | b"], &["x"]]);
        let two = grid(&[&["a", "b"], &["y"]]);
        let both = Comparison::new(&one, &two, None).unwrap();
        assert_eq!(both.len(), 1);
        let both = Comparison::new(
            &grid(&[&["1"], &["2"], &["3"]]),
            &grid(&[&["0"], &["2"], &["4"]]),
            None,
        );
        let both = both.unwrap();
        let Decision::Edited { side, edits } = both.decision(&[OTHER, CURRENT]).unwrap() else {
            panic!("a mixed one");
        };
        let insert = GridEdit::InsertRow {
            row: 0,
            values: vec!["0".into()],
        };
        assert_eq!(side, Side::Current);
        assert_eq!(
            edits,
            Edits::Grid(vec![GridEdit::RemoveRow { row: 0 }, insert])
        );
    }

    fn book(sheets: &[(&str, &[(&str, CellContent)])]) -> Content {
        let sheet = |name: &str| Sheet {
            name: name.into(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let cell = |(at, holds): &(&str, CellContent)| Cell {
            at: (*at).into(),
            holds: holds.clone(),
            result: None,
            format: 0,
        };
        let filled = sheets.iter().enumerate();
        let filled = filled.map(|(sheet, (_, cells))| Filled {
            sheet,
            cells: cells.iter().map(cell).collect(),
            parted: vec![],
        });
        Content::Workbook(Workbook {
            sheets: sheets.iter().map(|(name, _)| sheet(name)).collect(),
            formats: vec![],
            cells: filled.collect(),
            lines: vec![],
            from_1904: false,
        })
    }

    #[test]
    fn a_workbook_is_compared_cell_by_cell() {
        let number = CellContent::Number;
        let sum = || CellContent::Formula("SUM(B1:B2)".into());
        let base = book(&[(
            "Costs",
            &[("B1", number(10.)), ("B2", number(5.)), ("B10", sum())],
        )]);
        let current = book(&[(
            "Costs",
            &[("B1", number(12.)), ("B2", number(5.)), ("B10", sum())],
        )]);
        let other = book(&[(
            "Costs",
            &[("B1", number(10.)), ("B2", number(6.)), ("C1", number(1.))],
        )]);
        let both = Comparison::new(&current, &other, Some(&base)).unwrap();
        let places: Vec<String> = (0..both.len()).map(|at| both.place(at)).collect();
        assert_eq!(
            places,
            ["Costs, B1", "Costs, C1", "Costs, B2", "Costs, B10"]
        );
        assert_eq!(both.first_picks(), [CURRENT, OTHER, OTHER, OTHER]);
        assert_eq!(both.text(3, Side::Current), "=SUM(B1:B2)");
        // Somebody wants the sum all the same.
        let made = both.decision(&[CURRENT, OTHER, CURRENT, CURRENT]).unwrap();
        let Decision::Edited { side, edits } = made else {
            panic!("a mixed one");
        };
        let set = SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "C1".into(),
            seen: CellContent::Empty,
            content: number(1.),
            number: None,
        };
        assert_eq!((side, edits), (Side::Current, Edits::Workbook(vec![set])));
    }

    #[test]
    fn a_choice_for_a_cell_stays_with_that_cell() {
        let number = CellContent::Number;
        let costs = |a, b| book(&[("Costs", &[("A1", a), ("B1", b)])]);
        let (base, other) = (costs(number(0.), number(0.)), costs(number(2.), number(2.)));
        let old = costs(number(1.), number(1.));
        let old = Comparison::new(&old, &other, Some(&base)).unwrap();
        let picks = [OTHER, CURRENT];
        let new = |a, b| Comparison::new(&costs(a, b), &other, Some(&base)).unwrap();
        let after = new(number(2.), number(1.));
        assert_eq!((after.len(), after.place(0)), (1, "Costs, B1".into()));
        assert_eq!(old.carry(&picks, &after), [CURRENT]);
        // It reads the same and is a text now.
        let after = new(number(1.), CellContent::Text("1".into()));
        assert_eq!(old.carry(&picks, &after), [OTHER, None]);
    }

    #[test]
    fn a_formula_that_meets_the_other_side_s_changes_is_never_chosen_by_itself() {
        let number = CellContent::Number;
        let reads = || CellContent::Formula("Costs!B7*5".into());
        let base = book(&[("Costs", &[("B7", number(10.))]), ("Summary", &[])]);
        // Bob has put two rows above the amount, and Alice's formula still names its old place.
        let bob = book(&[("Costs", &[("B9", number(10.))]), ("Summary", &[])]);
        let alice = book(&[
            ("Costs", &[("B7", number(10.))]),
            ("Summary", &[("A1", reads())]),
        ]);
        let both = Comparison::new(&bob, &alice, Some(&base)).unwrap();
        assert_eq!((both.len(), both.place(2)), (3, "Summary, A1".into()));
        assert_eq!(both.first_picks(), [CURRENT, CURRENT, None]);
        assert_eq!((both.warning(0), both.warning(2)), (None, Some(FORMULA)));
        assert!(both.spoken(2, None).contains(FORMULA));
        assert_eq!(
            both.decision(&both.first_picks()).unwrap_err(),
            Missing::Choice(2)
        );
        // As long as only one side has changed anything, that very version is kept.
        let alone = Comparison::new(&base, &alice, Some(&base)).unwrap();
        assert_eq!((alone.first_picks(), alone.warning(0)), (vec![OTHER], None));
        // What was chosen by itself then is asked about once the other side has changes too.
        assert_eq!(alone.carry(&[OTHER], &both), [CURRENT, CURRENT, None]);
        // And what somebody has said stays.
        assert_eq!(
            both.carry(&[CURRENT, CURRENT, OTHER], &both),
            [CURRENT, CURRENT, OTHER]
        );
    }

    #[test]
    fn a_day_is_shown_as_one_and_brings_its_format_along() {
        let number = CellContent::Number;
        let plan = |first: f64, second: f64, format: Option<&str>| {
            let cells = [("A1", number(first)), ("B1", number(second))];
            let mut plan = book(&[("Plan", &cells)]);
            if let Content::Workbook(own) = &mut plan {
                let second = CellFormat {
                    number: format.map(Into::into),
                    ..CellFormat::default()
                };
                own.formats = vec![CellFormat::default(), second];
                own.cells[0].cells[1].format = 1;
            }
            plan
        };
        let current = plan(1.5, 5., None);
        let other = plan(2.5, 46_384., Some("dd/mm/yyyy"));
        let both = Comparison::new(&current, &other, None).unwrap();
        // With the year first, so that nobody takes the day for the month.
        let texts = (both.text(1, Side::Current), both.text(1, Side::Other));
        assert_eq!(texts, ("5".into(), "2026-12-28".into()));
        let made = both.decision(&[CURRENT, OTHER]).unwrap();
        let Decision::Edited { side, edits } = made else {
            panic!("a mixed one");
        };
        let set = SheetEdit::Set {
            sheet: "Plan".into(),
            cell: "B1".into(),
            seen: number(5.),
            content: number(46_384.),
            number: None,
        };
        let steps = vec![set, numbered("Plan", "B1", Some("dd/mm/yyyy"))];
        assert_eq!((side, edits), (Side::Current, Edits::Workbook(steps)));
        let region = region::Region::of("de_DE");
        let both = Comparison::in_region(&current, &other, None, region).unwrap();
        assert_eq!(both.text(0, Side::Current), "1,5");
        // The same number is another day there.
        let mut old = other;
        if let Content::Workbook(own) = &mut old {
            own.from_1904 = true;
        }
        let both = Comparison::new(&current, &old, None).unwrap();
        let refused = both.steps(&[Side::Current, Side::Other], Side::Current);
        assert_eq!(refused.unwrap_err(), Missing::Way(1, DAYS));
    }

    /// `Costs` with these cells, each with the format of its number.
    fn amounts(cells: &[(&str, CellContent, &str)]) -> Content {
        let held: Vec<_> = cells.iter().map(|own| (own.0, own.1.clone())).collect();
        let mut made = book(&[("Costs", held.as_slice())]);
        if let Content::Workbook(book) = &mut made {
            for (at, (_, _, format)) in cells.iter().enumerate() {
                book.formats.push(CellFormat {
                    number: Some((*format).into()),
                    ..CellFormat::default()
                });
                book.cells[0].cells[at].format = at as u32;
            }
        }
        made
    }

    const DOLLARS: &str = "\"$\"#,##0";
    const EUROS: &str = "#,##0 \"€\"";

    #[test]
    fn another_money_is_never_undone_by_itself() {
        let number = CellContent::Number;
        let plan = |amount: CellContent, format: &str, count: f64| {
            amounts(&[("A2", amount, format), ("B2", number(count), "General")])
        };
        let base = plan(number(10.), DOLLARS, 1.);
        // Bob makes euros of it, and Alice another amount.
        let bob = plan(number(10.), EUROS, 2.);
        let alice = plan(number(20.), DOLLARS, 1.);
        let both = Comparison::new(&bob, &alice, Some(&base)).unwrap();
        assert_eq!((both.len(), both.place(0)), (2, "Costs, A2".into()));
        assert_eq!((both.by(0), both.by(1)), (By::Both, By::Current));
        assert_eq!(both.first_picks(), [None, CURRENT]);
        let texts = (both.text(0, Side::Current), both.text(0, Side::Other));
        assert_eq!(texts, ("10 €".into(), "$20".into()));
        // Whoever has seen both can still take her dollars.
        let Decision::Edited { side, edits } = both.decision(&[OTHER, CURRENT]).unwrap() else {
            panic!("a mixed one");
        };
        let set = SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "A2".into(),
            seen: number(10.),
            content: number(20.),
            number: None,
        };
        let steps = vec![set, numbered("Costs", "A2", Some(DOLLARS))];
        assert_eq!((side, edits), (Side::Current, Edits::Workbook(steps)));
        // The same if the cell was empty, and he only got it ready for euros.
        let (empty, ready) = (
            plan(CellContent::Empty, DOLLARS, 1.),
            plan(CellContent::Empty, EUROS, 2.),
        );
        let both = Comparison::new(&ready, &alice, Some(&empty)).unwrap();
        assert_eq!(both.first_picks(), [None, CURRENT]);
        // And for a formula.
        let sum = |text: &str| CellContent::Formula(text.into());
        let (old, euros, new) = (
            plan(sum("1+1"), DOLLARS, 1.),
            plan(sum("1+1"), EUROS, 1.),
            plan(sum("1+2"), DOLLARS, 1.),
        );
        let both = Comparison::new(&euros, &new, Some(&old)).unwrap();
        assert_eq!((both.by(0), both.first_picks()), (By::Both, vec![None]));
        assert_eq!(both.text(0, Side::Current), "=1+1, shown as €");
    }

    #[test]
    fn a_number_that_comes_into_a_formatted_column_keeps_its_own_format() {
        let number = CellContent::Number;
        let base = amounts(&[("A1", number(1.), "General")]);
        let alice = amounts(&[("A1", number(1.), "General"), ("B9", number(5.), "General")]);
        // Bob has made percentages of the whole column, and changed the first cell.
        let mut bob = amounts(&[("A1", number(2.), "General")]);
        if let Content::Workbook(book) = &mut bob {
            book.formats.push(CellFormat {
                number: Some("0%".into()),
                ..CellFormat::default()
            });
            book.lines = vec![Lined {
                sheet: 0,
                rows: false,
                first: 2,
                last: 2,
                format: 1,
            }];
        }
        let both = Comparison::new(&bob, &alice, Some(&base)).unwrap();
        assert_eq!(both.place(1), "Costs, B9");
        // He changed what a number means there, and she wrote one.
        assert_eq!(both.first_picks(), [CURRENT, None]);
        let made = both.decision(&[CURRENT, OTHER]).unwrap();
        let Decision::Edited { side, edits } = made else {
            panic!("a mixed one");
        };
        let set = SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "B9".into(),
            seen: CellContent::Empty,
            content: number(5.),
            number: None,
        };
        let steps = vec![set, numbered("Costs", "B9", Some("General"))];
        assert_eq!((side, edits), (Side::Current, Edits::Workbook(steps)));
    }

    #[test]
    fn a_word_that_got_a_look_is_not_dropped_by_itself() {
        let plan = |text: &str, is_parted: bool, count: f64| {
            let held = [
                ("A1", CellContent::Text(text.into())),
                ("B1", CellContent::Number(count)),
            ];
            let mut made = book(&[("Costs", &held)]);
            if let Content::Workbook(book) = &mut made
                && is_parted
            {
                book.cells[0].parted = vec!["A1".into()];
            }
            made
        };
        let base = plan("high tide", false, 1.);
        let (bob, alice) = (plan("high tide", true, 2.), plan("low tide", false, 1.));
        let both = Comparison::new(&bob, &alice, Some(&base)).unwrap();
        assert_eq!((both.by(0), both.by(1)), (By::Unknown, By::Current));
        assert_eq!(both.first_picks(), [None, CURRENT]);
        assert_eq!((both.warning(0), both.warning(1)), (Some(PARTED), None));
        // Which parts those are isn't known, so he can have changed them if she saw some, too.
        let both = Comparison::new(&bob, &alice, Some(&plan("high tide", true, 1.))).unwrap();
        assert_eq!(both.first_picks(), [None, CURRENT]);
    }

    #[test]
    fn another_money_alone_is_a_change_too() {
        let number = CellContent::Number;
        let plan = |format: &str, count: f64| {
            amounts(&[
                ("A2", number(10.), format),
                ("B2", number(count), "General"),
            ])
        };
        let (base, bob, alice) = (plan(DOLLARS, 1.), plan(EUROS, 1.), plan(DOLLARS, 2.));
        // Otherwise her version would be kept as a whole, and his euros would be gone.
        let both = Comparison::new(&bob, &alice, Some(&base)).unwrap();
        assert_eq!(both.first_picks(), [CURRENT, OTHER]);
        let set = SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "B2".into(),
            seen: number(1.),
            content: number(2.),
            number: None,
        };
        let made = both.decision(&both.first_picks()).unwrap();
        let Decision::Edited { side, edits } = made else {
            panic!("a mixed one");
        };
        assert_eq!((side, edits), (Side::Current, Edits::Workbook(vec![set])));
        // The amount itself isn't written again.
        let made = both.decision(&[OTHER, CURRENT]).unwrap();
        let Decision::Edited { edits, .. } = made else {
            panic!("a mixed one");
        };
        let step = numbered("Costs", "A2", Some(DOLLARS));
        assert_eq!(edits, Edits::Workbook(vec![step]));
        // One more digit is the same amount of the same money.
        let digits = plan("\"$\"#,##0.00", 1.);
        assert!(Comparison::new(&digits, &base, None).unwrap().is_empty());
        // The same number is another day in a file that counts from another year.
        let day = plan("yyyy-mm-dd", 1.);
        let mut old = day.clone();
        if let Content::Workbook(book) = &mut old {
            book.from_1904 = true;
        }
        let both = Comparison::new(&day, &old, Some(&day)).unwrap();
        assert_eq!((both.len(), both.by(0)), (1, By::Other));
    }

    #[test]
    fn a_percentage_and_a_number_with_its_sign_are_not_the_same() {
        let number = CellContent::Number;
        let plan = |format: &str, count: f64| {
            amounts(&[
                ("A1", number(0.25), format),
                ("B1", number(count), "General"),
            ])
        };
        let (sign, percent) = (plan("0.00\"%\"", 1.), plan("0.00%", 1.));
        let both = Comparison::new(&percent, &plan("0.00\"%\"", 2.), Some(&sign)).unwrap();
        assert_eq!(both.first_picks(), [CURRENT, OTHER]);
        let texts = (both.text(0, Side::Current), both.text(0, Side::Other));
        assert_eq!(texts, ("25%".into(), "0.25 %".into()));
    }

    /// A table with the rows that a side has changed.
    fn table(changed: Range<usize>) -> Content {
        let row = |at: usize| {
            let count = if changed.contains(&at) { "new" } else { "old" };
            vec![format!("row {at}"), count.to_owned()]
        };
        Content::Grid(Grid {
            rows: (0..200).map(row).collect(),
        })
    }

    #[test]
    fn a_decision_has_no_more_steps_than_the_server_makes() {
        let base = table(0..0);
        // A row is replaced by two steps, so what has 51 of them is where it begins.
        for (current, other, side) in [
            (table(0..51), table(100..101), Side::Current),
            (table(100..101), table(0..51), Side::Other),
        ] {
            let both = Comparison::new(&current, &other, Some(&base)).unwrap();
            let made = both.decision(&both.first_picks()).unwrap();
            let Decision::Edited { side: from, edits } = made else {
                panic!("a mixed one");
            };
            assert_eq!((from, rounds(&edits)), (side, 2));
        }
        let both = Comparison::new(&table(0..51), &table(100..151), Some(&base)).unwrap();
        let refused = both.decision(&both.first_picks()).unwrap_err();
        assert_eq!(refused, Missing::Room);
    }

    #[test]
    fn many_cells_with_another_money_are_a_few_steps() {
        let names: Vec<String> = (2..80).map(|row| format!("A{row}")).collect();
        let plan = |amount: f64, format: &str, count: f64| {
            let number = CellContent::Number;
            let own = names
                .iter()
                .map(|name| (name.as_str(), number(amount), format));
            let last = ("C1", number(count), "General");
            amounts(&own.chain([last]).collect::<Vec<_>>())
        };
        let (current, other) = (plan(10., DOLLARS, 1.), plan(20., EUROS, 2.));
        let both = Comparison::new(&current, &other, None).unwrap();
        let mut picks = vec![OTHER; both.len()];
        picks[0] = CURRENT;
        assert_eq!(both.place(0), "Costs, C1");
        let made = both.decision(&picks).unwrap();
        let Decision::Edited { side, edits } = made else {
            panic!("a mixed one");
        };
        assert_eq!((side, rounds(&edits)), (Side::Current, 2));
        let Edits::Workbook(steps) = edits else {
            panic!("a workbook");
        };
        let format = numbered("Costs", "A2:A79", Some(EUROS));
        assert_eq!((steps.len(), steps.last()), (79, Some(&format)));
    }

    #[test]
    fn a_sheet_of_one_version_only_decides_with_which_it_begins() {
        let number = CellContent::Number;
        let current = book(&[("Costs", &[("A1", number(1.))])]);
        let other = book(&[
            ("Costs", &[("A1", number(2.))]),
            ("Plan", &[("A1", number(9.))]),
        ]);
        let both = Comparison::new(&current, &other, None).unwrap();
        assert_eq!(
            (both.len(), both.text(1, Side::Other)),
            (2, "Sheet “Plan”".into())
        );
        // The new sheet and the current number: it begins with the other version.
        let made = both.decision(&[CURRENT, OTHER]).unwrap();
        assert!(matches!(
            made,
            Decision::Edited {
                side: Side::Other,
                ..
            }
        ));
        let without = both.decision(&[OTHER, CURRENT]).unwrap();
        assert!(matches!(
            without,
            Decision::Edited {
                side: Side::Current,
                ..
            }
        ));
    }

    fn own(index: usize, text: &str) -> Block {
        Block::Paragraph(Paragraph {
            index,
            text: text.into(),
            locked: vec![],
            runs: vec![],
            links: vec![],
            style: None,
            align: None,
            list: None,
        })
    }

    fn word(paragraphs: &[&str]) -> Content {
        let blocks = paragraphs.iter().enumerate();
        Content::Word(Word {
            styles: vec![],
            blocks: blocks.map(|(at, text)| own(at, text)).collect(),
        })
    }

    #[test]
    fn paragraphs_are_typed_added_and_deleted() {
        let base = word(&["Title", "one", "two", "three", "end"]);
        let current = word(&["Title", "one", "two", "three", "The end"]);
        let other = word(&["Title", "ONE", "new", "newer", "two", "end"]);
        let both = Comparison::new(&current, &other, Some(&base)).unwrap();
        assert_eq!((both.len(), both.by(1)), (2, By::Both), "they touch");
        let Decision::Edited { side, edits } = both.decision(&[OTHER, CURRENT]).unwrap() else {
            panic!("a mixed one");
        };
        let split = |paragraph, seen: &str, at| WordEdit::SplitParagraph {
            paragraph,
            seen: seen.into(),
            at,
        };
        let types = |paragraph, seen: &str, end, new: &str| WordEdit::Type {
            paragraph,
            seen: seen.into(),
            start: 0,
            end,
            new: new.into(),
        };
        let steps = vec![
            split(1, "one", 3),
            types(2, "", 0, "newer"),
            split(1, "one", 3),
            types(2, "", 0, "new"),
            types(1, "one", 3, "ONE"),
        ];
        assert_eq!((side, edits), (Side::Current, Edits::Word(steps)));

        // One less, and one more before the first.
        let both = Comparison::new(&word(&["a", "b", "c"]), &word(&["b", "c", "d"]), None).unwrap();
        let Decision::Edited { edits, .. } = both.decision(&[OTHER, CURRENT]).unwrap() else {
            panic!("a mixed one");
        };
        let gone = WordEdit::RemoveParagraph {
            paragraph: 0,
            seen: "a".into(),
        };
        assert_eq!(edits, Edits::Word(vec![gone]));
        let both = Comparison::new(&word(&["b", "c"]), &word(&["a", "b", "C"]), None).unwrap();
        let Decision::Edited { edits, .. } = both.decision(&[OTHER, CURRENT]).unwrap() else {
            panic!("a mixed one");
        };
        let front = vec![split(0, "b", 0), types(0, "", 0, "a")];
        assert_eq!(edits, Edits::Word(front));
    }

    #[test]
    fn what_can_t_be_taken_over_says_why() {
        let table = |cells: &[&str]| {
            let cell = |(at, text): (usize, &&str)| TableCell {
                span: 1,
                continues: false,
                blocks: vec![own(at + 1, text)],
            };
            let rows = vec![TableRow {
                cells: cells.iter().enumerate().map(cell).collect(),
            }];
            let blocks = vec![
                own(0, "a"),
                Block::Table(Table { index: 0, rows }),
                own(9, "z"),
            ];
            Content::Word(Word {
                styles: vec![],
                blocks,
            })
        };
        // The same cells: what they say can be taken over.
        let (here, there) = (table(&["x", "y", "w"]), table(&["X", "y", "W"]));
        let both = Comparison::new(&here, &there, None).unwrap();
        assert!(both.decision(&[OTHER, CURRENT]).is_ok());
        let (few, many) = (table(&["x"]), table(&["x", "y", "w"]));
        let both = Comparison::new(&few, &many, None).unwrap();
        assert_eq!(both.len(), 1);
        let two = Comparison::new(&few, &table(&["1", "x", "2"]), None).unwrap();
        let refused = two.decision(&[OTHER, CURRENT]).unwrap_err();
        assert!(matches!(refused, Missing::Way(_, IN_TABLE)), "{refused:?}");

        // Pictures in two paragraphs, so that no version can be the beginning.
        let mut held = word(&["a", "b\u{fffc}", "c", "d\u{fffc}"]);
        if let Content::Word(word) = &mut held {
            for at in [1, 3] {
                let Block::Paragraph(own) = &mut word.blocks[at] else {
                    panic!("only paragraphs");
                };
                own.locked.push(Locked {
                    start: 1,
                    end: 2,
                    reason: "It is a picture".into(),
                });
            }
        }
        let both = Comparison::new(&held, &word(&["a", "b", "c", "d"]), None).unwrap();
        let refused = both.decision(&[OTHER, CURRENT]).unwrap_err();
        assert!(matches!(refused, Missing::Way(_, LOCKED)), "{refused:?}");
        // All of one side is always possible.
        assert!(both.decision(&[OTHER, OTHER]).is_ok());
    }

    #[test]
    fn a_picture_has_no_words_to_compare() {
        let picture = Content::Picture(aulora_api::documents::Picture::default());
        assert!(Comparison::new(&picture, &picture, None).is_none());
        // One of them can't be read as a table any more.
        assert!(Comparison::new(&text("a"), &Content::Grid(Grid::default()), None).is_none());
    }
}
