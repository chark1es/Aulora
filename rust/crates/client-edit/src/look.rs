//! What a file holds, as lines and tables that can be drawn, and what a change on screen is for
//! the server. Nothing here draws.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use crate::{
    compare::hunks,
    dates::{EARLY, Moment, moment},
    format::{Marks, of_cell, of_style},
    grid::Area,
    numbers,
    region::Region,
    typed::{Around, field, meant_with, read, told},
};

use aulora_api::documents::{
    Block, CellContent, CellFormat, CellResult, Content, Edits, GridEdit, Horizontal, Link,
    ListKind, Paragraph, Run, SheetEdit, SlideEdit, TextEdit, TextFormat, Word, WordEdit, Workbook,
};

/// Where a line is, in the words of an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    /// Of a Word document.
    Paragraph(usize),
    /// Of a presentation.
    Slide {
        slide: usize,
        text: usize,
        paragraph: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    /// A heading of this level, from 1.
    Heading(u8),
    /// So far in, from 0.
    Item(u8),
    /// It stands in a table.
    Cell,
    /// The beginning of this slide, from 1. Nobody can change it.
    Slide(usize),
    /// Something that isn't shown here, such as a picture.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Nothing for a line that is no text of the file.
    pub spot: Option<Spot>,
    pub text: String,
    pub look: Look,
    /// Why it can't be changed here.
    pub locked: Option<String>,
    /// How it looks where a part says nothing else.
    pub marks: Marks,
    pub parts: Vec<Part>,
}

/// Letters that say something of their own look, counted in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub range: Range<usize>,
    pub format: TextFormat,
}

/// The runs with a line under each link, which can have that from a style that isn't told.
fn underlined(runs: &[Run], links: &[Link]) -> Vec<Run> {
    let mut all = vec![];
    for run in runs {
        let piece = |start: usize, end: usize, format: TextFormat| Run { start, end, format };
        let mut at = run.start;
        for link in links {
            let (start, end) = (link.start.max(at), link.end.min(run.end));
            if start >= end {
                continue;
            }
            all.push(piece(at, start, run.format.clone()));
            let underline = run.format.underline.or(Some(true));
            all.push(piece(
                start,
                end,
                TextFormat {
                    underline,
                    ..run.format.clone()
                },
            ));
            at = end;
        }
        all.push(piece(at, run.end, run.format.clone()));
    }
    all
}

/// The server counts letters, and what is drawn counts bytes.
fn parts(text: &str, runs: &[Run], links: &[Link]) -> Vec<Part> {
    let runs = underlined(runs, links);
    let own = |run: &&Run| run.start < run.end && run.format != TextFormat::default();
    let mut own = runs.iter().filter(own).peekable();
    if own.peek().is_none() {
        return vec![];
    }
    let mut ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    ends.push(text.len());
    let byte = |at: usize| ends[at.min(ends.len() - 1)];
    let mut done = 0;
    let all = own.filter_map(|run| {
        let range = byte(run.start).max(done)..byte(run.end);
        done = done.max(range.end);
        (!range.is_empty()).then(|| Part {
            range,
            format: run.format.clone(),
        })
    });
    all.collect()
}

fn plain(text: &str, look: Look) -> Line {
    Line {
        spot: None,
        text: text.to_owned(),
        look,
        locked: None,
        marks: Marks::default(),
        parts: vec![],
    }
}

fn paragraph(of: &Paragraph, heading: Option<u8>, cell: bool, marks: Marks) -> Line {
    let look = match (heading, &of.list) {
        (Some(level), _) => Look::Heading(level),
        (None, Some(item)) => Look::Item(item.level),
        (None, None) if cell => Look::Cell,
        (None, None) => Look::Plain,
    };
    Line {
        spot: Some(Spot::Paragraph(of.index)),
        text: of.text.clone(),
        look,
        locked: of.locked.first().map(|locked| locked.reason.clone()),
        marks,
        parts: parts(&of.text, &of.runs, &of.links),
    }
}

/// A document or a presentation, line by line.
pub fn lines(content: &Content) -> Vec<Line> {
    match content {
        Content::Word(word) => {
            let heading = |style: Option<&String>| {
                let own = word.styles.iter().find(|own| Some(&own.id) == style)?;
                own.heading
            };
            let mut all = vec![];
            for block in &word.blocks {
                block_lines(word, block, false, &heading, &mut all);
            }
            all
        }
        Content::Deck(deck) => {
            let mut all = vec![];
            for (slide, of) in deck.slides.iter().enumerate() {
                let hidden = if of.hidden { ", hidden" } else { "" };
                let words = format!("Slide {}{hidden}", slide + 1);
                all.push(plain(&words, Look::Slide(slide + 1)));
                for shape in &of.shapes {
                    let Some(text) = shape.text else {
                        all.push(plain(&shape.name, Look::Missing));
                        continue;
                    };
                    let title = matches!(shape.placeholder.as_deref(), Some("title" | "ctrTitle"));
                    for (paragraph, own) in shape.paragraphs.iter().enumerate() {
                        let look = match (title, own.list) {
                            (true, _) => Look::Heading(1),
                            (_, Some(ListKind::Bullet | ListKind::Number | ListKind::Check)) => {
                                Look::Item(own.level)
                            }
                            _ => Look::Plain,
                        };
                        all.push(Line {
                            spot: Some(Spot::Slide {
                                slide,
                                text,
                                paragraph,
                            }),
                            text: own.text.clone(),
                            look,
                            locked: own.locked.first().map(|locked| locked.reason.clone()),
                            marks: Marks::default(),
                            parts: parts(&own.text, &own.runs, &[]),
                        });
                    }
                }
            }
            all
        }
        _ => vec![],
    }
}

fn block_lines(
    word: &Word,
    block: &Block,
    cell: bool,
    heading: &impl Fn(Option<&String>) -> Option<u8>,
    all: &mut Vec<Line>,
) {
    match block {
        Block::Paragraph(own) => {
            let marks = of_style(word, own.style.as_ref());
            all.push(paragraph(own, heading(own.style.as_ref()), cell, marks));
        }
        Block::Table(table) => {
            let cells = table.rows.iter().flat_map(|row| &row.cells);
            for block in cells.flat_map(|cell| &cell.blocks) {
                block_lines(word, block, true, heading, all);
            }
        }
        Block::Other => all.push(plain("Something that isn’t shown here", Look::Missing)),
    }
}

/// What whole rows and columns of a sheet give to cells that aren't there. The row counts first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Beneath<F> {
    rows: Vec<(Range<usize>, F)>,
    columns: Vec<(Range<usize>, F)>,
}

impl<F> Beneath<F> {
    /// Of the sheet at this place of the workbook. `format` has what counts of a format.
    pub fn new(book: &Workbook, sheet: usize, format: impl Fn(u32) -> Option<F>) -> Self {
        let mut made = Self {
            rows: vec![],
            columns: vec![],
        };
        for own in book.lines.iter().filter(|own| own.sheet == sheet) {
            let first = (own.first as usize).saturating_sub(1);
            let Some(format) = format(own.format) else {
                continue;
            };
            let lines = match own.rows {
                true => &mut made.rows,
                false => &mut made.columns,
            };
            lines.push((first..own.last as usize, format));
        }
        made.rows.sort_by_key(|own| own.0.start);
        made.columns.sort_by_key(|own| own.0.start);
        made
    }

    pub fn get(&self, row: usize, column: usize) -> Option<&F> {
        fn at<F>(all: &[(Range<usize>, F)], at: usize) -> Option<&F> {
            let next = all.partition_point(|own| own.0.start <= at);
            let own = &all[next.checked_sub(1)?];
            own.0.contains(&at).then_some(&own.1)
        }
        at(&self.rows, row).or_else(|| at(&self.columns, column))
    }
}

/// A sheet of a workbook, or a CSV file.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    /// So many of both reach to its last filled cell.
    pub rows: usize,
    pub columns: usize,
    /// Those that are filled or look in some way. A large sheet can be almost empty.
    cells: HashMap<(usize, usize), TableCell>,
    /// What stands in all others of a CSV file, which can have millions of them.
    texts: Texts,
    /// How all others of a workbook look.
    beneath: Beneath<Arc<CellFormat>>,
    region: Region,
    from_1904: bool,
}

/// The texts of many cells one behind the other, since each of them alone would need far more
/// memory than its few letters.
#[derive(Clone, Debug, Default, PartialEq)]
struct Texts {
    all: String,
    /// Where each cell ends in it.
    ends: Vec<usize>,
    /// How many cells there are up to the end of each row.
    rows: Vec<usize>,
}

impl Texts {
    fn add(&mut self, row: &[String]) {
        for text in row {
            self.all.push_str(text);
            self.ends.push(self.all.len());
        }
        self.rows.push(self.ends.len());
    }

    fn get(&self, row: usize, column: usize) -> Option<&str> {
        let before = |at: usize| at.checked_sub(1);
        let first = before(row).map_or(Some(0), |row| self.rows.get(row).copied())?;
        let own = first + column;
        if own >= *self.rows.get(row)? {
            return None;
        }
        let from = before(own).map_or(0, |own| self.ends[own]);
        Some(&self.all[from..self.ends[own]])
    }

    fn each(&self) -> impl Iterator<Item = ((usize, usize), &str)> {
        let row = move |row: usize| {
            let first = row.checked_sub(1).map_or(0, |before| self.rows[before]);
            (first..self.rows[row]).map(move |own| {
                let from = own.checked_sub(1).map_or(0, |before| self.ends[before]);
                ((row, own - first), &self.all[from..self.ends[own]])
            })
        };
        (0..self.rows.len()).flat_map(row)
    }

    /// The rows in which anything stands.
    fn filled(&self) -> impl Iterator<Item = usize> {
        let end = |cells: usize| cells.checked_sub(1).map_or(0, |last| self.ends[last]);
        let mut before = 0;
        let rows = self.rows.iter().enumerate();
        rows.filter_map(move |(row, cells)| {
            let from = std::mem::replace(&mut before, end(*cells));
            (before > from).then_some(row)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableCell {
    /// What it shows.
    pub shown: String,
    /// What it holds, for a sheet. Nothing for a cell that was never filled.
    pub holds: Option<CellContent>,
    /// What to say about its result.
    pub note: Option<String>,
    pub locked: bool,
    pub marks: Marks,
    /// All that is said of its look, for a workbook.
    pub format: Option<Arc<CellFormat>>,
    /// Which side it is on. Without a word it is the left.
    pub side: Option<Horizontal>,
    /// Its text looks one way in one part and another way in the next.
    pub is_parted: bool,
}

const PARTED: &str =
    "Parts of this text look different. If you change it, all of it gets one look.";

/// `B7` as the row and column, from zero.
pub fn place(at: &str) -> Option<(usize, usize)> {
    let split = at.find(|letter: char| letter.is_ascii_digit())?;
    let (letters, digits) = at.split_at(split);
    let mut column = 0_usize;
    for letter in letters.bytes() {
        let value = usize::from(letter.to_ascii_uppercase().checked_sub(b'A')?);
        if value > 25 {
            return None;
        }
        column = column.checked_mul(26)?.checked_add(value + 1)?;
    }
    let row: usize = digits.parse().ok()?;
    Some((row.checked_sub(1)?, column.checked_sub(1)?))
}

/// The letters over a column.
pub fn letters(mut column: usize) -> String {
    let mut name = vec![];
    loop {
        name.push(char::from(b'A' + (column % 26) as u8));
        match (column / 26).checked_sub(1) {
            Some(rest) => column = rest,
            None => break,
        }
    }
    name.iter().rev().collect()
}

pub fn name_of(row: usize, column: usize) -> String {
    format!("{}{}", letters(column), row + 1)
}

/// What a cell holds, as it is: a formula, or a number without its format.
pub fn words(content: &CellContent) -> String {
    match content {
        CellContent::Empty => String::new(),
        CellContent::Number(number) => number.to_string(),
        CellContent::Text(text) | CellContent::Error(text) => text.clone(),
        CellContent::Bool(is) => if *is { "TRUE" } else { "FALSE" }.to_owned(),
        CellContent::Formula(formula) => format!("={formula}"),
        CellContent::Unreadable => "(a formula that isn’t shown here)".to_owned(),
    }
}

/// `format` is that of its numbers, and `from_1904` how the workbook counts days.
fn cell(
    holds: &CellContent,
    result: Option<&CellResult>,
    format: Option<&str>,
    region: Region,
    from_1904: bool,
) -> TableCell {
    let words = |content: &CellContent| match content {
        CellContent::Number(number) => region.number(*number),
        content => words(content),
    };
    let (mut shown, mut note) = match result {
        Some(CellResult::Known { value, differs }) => {
            let note = (!differs.is_empty()).then(|| differs.join(" "));
            (words(value), note)
        }
        Some(CellResult::Unknown { why }) => (words(holds), Some(why.clone())),
        None => (words(holds), None),
    };
    let value = match result {
        Some(CellResult::Known { value, .. }) => Some(value),
        Some(CellResult::Unknown { .. }) => None,
        None => Some(holds),
    };
    if let (Some(CellContent::Number(number)), Some(format)) = (value, format) {
        match moment(*number, format, from_1904) {
            Some(Moment::Shown(day)) => shown = day,
            Some(Moment::Early) => {
                note = Some(note.map_or(EARLY.into(), |note: String| format!("{note} {EARLY}")));
            }
            None => {
                if let Some(own) = numbers::number(*number, format, region) {
                    shown = own;
                }
            }
        }
    }
    // Where the format doesn't say it, numbers are to the right.
    let side = match value {
        Some(CellContent::Number(_)) => Some(Horizontal::Right),
        Some(CellContent::Bool(_) | CellContent::Error(_)) => Some(Horizontal::Center),
        _ => None,
    };
    TableCell {
        shown,
        holds: Some(holds.clone()),
        note,
        locked: *holds == CellContent::Unreadable,
        marks: Marks::default(),
        format: None,
        side,
        is_parted: false,
    }
}

/// A cell with the look that its format gives it.
fn dressed(cell: TableCell, format: Option<&Arc<CellFormat>>) -> TableCell {
    let side = format.and_then(|format| format.align);
    TableCell {
        marks: of_cell(format.map(|format| &**format)),
        side: side
            .filter(|side| *side != Horizontal::General)
            .or(cell.side),
        format: format.cloned(),
        ..cell
    }
}

/// The sheets of a workbook, or the one table of a CSV file, as people write numbers there. The
/// texts of a CSV file are shown as they are.
pub fn tables(content: &Content, region: Region) -> Vec<Table> {
    match content {
        Content::Workbook(book) => {
            let sheets = book.sheets.iter().enumerate();
            // Many cells have the same one.
            let formats: Vec<_> = book.formats.iter().cloned().map(Arc::new).collect();
            let shown = sheets.filter(|(_, sheet)| sheet.cells && !sheet.hidden);
            let table = |(at, sheet): (usize, &aulora_api::documents::Sheet)| {
                let mut table = Table::new(sheet.name.clone(), region);
                table.from_1904 = book.from_1904;
                table.beneath = Beneath::new(book, at, |own| formats.get(own as usize).cloned());
                let cells = book.cells.iter().filter(|cells| cells.sheet == at);
                let parted = cells.clone().flat_map(|cells| &cells.parted);
                let parted: HashSet<&str> = parted.map(String::as_str).collect();
                for own in cells.flat_map(|cells| &cells.cells) {
                    let Some((row, column)) = place(&own.at) else {
                        continue;
                    };
                    let format = formats.get(own.format as usize);
                    let cell = cell(
                        &own.holds,
                        own.result.as_ref(),
                        format.and_then(|format| format.number.as_deref()),
                        region,
                        book.from_1904,
                    );
                    let mut cell = dressed(cell, format);
                    cell.is_parted = parted.contains(own.at.as_str());
                    table.put(row, column, cell);
                }
                table
            };
            shown.map(table).collect()
        }
        Content::Grid(grid) => {
            let mut table = Table::new(String::new(), region);
            // One without any cells is a row all the same.
            table.rows = grid.rows.len();
            table.columns = grid.rows.iter().map(Vec::len).max().unwrap_or(0);
            for row in &grid.rows {
                table.texts.add(row);
            }
            vec![table]
        }
        _ => vec![],
    }
}

impl Table {
    /// An empty one.
    pub fn new(name: String, region: Region) -> Self {
        Self {
            name,
            rows: 0,
            columns: 0,
            cells: HashMap::new(),
            texts: Texts::default(),
            beneath: Beneath::default(),
            region,
            from_1904: false,
        }
    }

    pub fn region(&self) -> Region {
        self.region
    }

    fn around<'a>(&self, cell: Option<&'a TableCell>) -> Around<'a> {
        let format = cell.and_then(|cell| cell.format.as_ref());
        Around {
            format: format.and_then(|format| format.number.as_deref()),
            is_number: cell.is_some_and(|cell| matches!(cell.holds, Some(CellContent::Number(_)))),
            region: self.region,
            from_1904: self.from_1904,
        }
    }

    /// What stands in the field for changing a cell.
    pub fn typed(&self, row: usize, column: usize) -> String {
        let cell = self.get(row, column);
        let cell = cell.as_deref();
        let Some(own) = cell else {
            return String::new();
        };
        match &own.holds {
            Some(holds) => field(holds, self.around(cell)),
            None => own.shown.clone(),
        }
    }

    /// What somebody should know before they change what is in this cell.
    pub fn warning(&self, row: usize, column: usize) -> Option<&'static str> {
        let cell = self.cells.get(&(row, column))?;
        cell.is_parted.then_some(PARTED)
    }

    /// Shows what somebody has typed into a cell before the server has said what it comes to. For
    /// a workbook it says what became of the text, if that reads differently, and which steps
    /// make a text of it after all.
    pub fn type_in(
        &mut self,
        (row, column): (usize, usize),
        text: &str,
        is_book: bool,
    ) -> Option<(String, Edits)> {
        let old = self.get(row, column).map(Cow::into_owned);
        let old = old.unwrap_or_default();
        if !is_book {
            let shown = text.to_owned();
            self.put(
                row,
                column,
                TableCell {
                    shown,
                    note: None,
                    ..old
                },
            );
            return None;
        }
        let around = self.around(Some(&old));
        let read = read(text, around);
        let became = told(text, &read, around).map(|words| {
            let had = around.format.unwrap_or("General").to_owned();
            let had = read.format.is_some().then_some(had);
            let kept = CellContent::Text(text.to_owned());
            let steps = self.steps((row, column), read.content.clone(), (kept, None), had);
            (words, Edits::Workbook(steps))
        });
        let format = match (&read.format, &old.format) {
            (Some(number), format) => {
                let own = format.as_ref().map(|own| (**own).clone());
                Some(Arc::new(CellFormat {
                    number: Some(number.clone()),
                    ..own.unwrap_or_default()
                }))
            }
            (None, format) => format.clone(),
        };
        let number = format.as_ref().and_then(|format| format.number.as_deref());
        let new = cell(&read.content, None, number, self.region, self.from_1904);
        self.put(row, column, dressed(new, format.as_ref()));
        became
    }

    fn steps(
        &self,
        (row, column): (usize, usize),
        seen: CellContent,
        // With the format that it is meant with, if it counts.
        (content, meant): (CellContent, Option<String>),
        number: Option<String>,
    ) -> Vec<SheetEdit> {
        let set = SheetEdit::Set {
            sheet: self.name.clone(),
            cell: name_of(row, column),
            seen,
            content,
            number: meant,
        };
        let format = number.map(|number| SheetEdit::FormatCells {
            sheet: self.name.clone(),
            range: name_of(row, column),
            format: CellFormat {
                number: Some(number),
                ..CellFormat::default()
            },
        });
        std::iter::once(set).chain(format).collect()
    }

    pub fn put(&mut self, row: usize, column: usize, cell: TableCell) {
        // A sheet can be coloured down to its last row. It doesn't get longer by that.
        if cell.holds != Some(CellContent::Empty) {
            self.rows = self.rows.max(row + 1);
            self.columns = self.columns.max(column + 1);
        }
        self.cells.insert((row, column), cell);
    }

    /// Takes over the cells of this area that aren't in the part that came last.
    pub fn keep(&mut self, old: &Self, area: &Area, new: &Area) {
        for row in area.rows.clone() {
            for column in area
                .columns
                .clone()
                .filter(|&column| !new.has((row, column)))
            {
                if let Some(cell) = old.cells.get(&(row, column)) {
                    self.cells.insert((row, column), cell.clone());
                }
            }
        }
    }

    /// The cells of a sheet that hold something there, from the first to the last.
    pub fn held_in(&self, area: &Area) -> Vec<((usize, usize), &TableCell)> {
        let is = |cell: &TableCell| !matches!(cell.holds, None | Some(CellContent::Empty));
        let mut all: Vec<_> = if area.count() <= self.cells.len() {
            let rows = area.rows.clone();
            let places = rows.flat_map(|row| area.columns.clone().map(move |column| (row, column)));
            let cells = places.filter_map(|place| Some((place, self.cells.get(&place)?)));
            cells.filter(|(_, cell)| is(cell)).collect()
        } else {
            let cells = self.cells.iter().map(|(place, cell)| (*place, cell));
            cells
                .filter(|(place, cell)| area.has(*place) && is(cell))
                .collect()
        };
        all.sort_unstable_by_key(|(place, _)| *place);
        all
    }

    /// Each cell that shows something, with its row and column, in no order.
    pub fn shown(&self) -> impl Iterator<Item = ((usize, usize), &str)> {
        let cells = self.cells.iter();
        let cells = cells.map(|(at, cell)| (*at, cell.shown.as_str()));
        let texts = self.texts.each();
        let texts = texts.filter(move |(at, _)| !self.cells.contains_key(at));
        cells.chain(texts).filter(|(_, text)| !text.is_empty())
    }

    /// The first `most` rows that show anything, in order. Only what is there is looked at: a sheet
    /// can have a million rows with one cell in the last of them.
    pub fn filled(&self, most: usize) -> Vec<usize> {
        let cells = self.cells.iter().filter(|(_, cell)| !cell.shown.is_empty());
        let mut rows: BTreeSet<usize> = cells.map(|((row, _), _)| *row).collect();
        rows.extend(self.texts.filled().take(most));
        rows.into_iter().take(most).collect()
    }

    pub fn get(&self, row: usize, column: usize) -> Option<Cow<'_, TableCell>> {
        if let Some(cell) = self.cells.get(&(row, column)) {
            return Some(Cow::Borrowed(cell));
        }
        if let Some(text) = self.texts.get(row, column) {
            return Some(Cow::Owned(TableCell {
                shown: text.to_owned(),
                ..TableCell::default()
            }));
        }
        // It isn't there, and what is typed into it gets this look all the same.
        let format = self.beneath.get(row, column)?;
        let empty = TableCell {
            holds: Some(CellContent::Empty),
            ..TableCell::default()
        };
        Some(Cow::Owned(dressed(empty, Some(format))))
    }
}

/// The steps that set a cell. Nothing if it holds that already.
pub fn cell_change(
    content: &Content,
    table: &Table,
    (row, column): (usize, usize),
    new: &str,
) -> Option<Edits> {
    let old = table.get(row, column);
    let old = old.as_deref();
    let typed = table.typed(row, column);
    if typed == new || old.is_some_and(|cell| cell.locked) {
        return None;
    }
    match content {
        Content::Workbook(_) => {
            let seen = old.and_then(|cell| cell.holds.clone());
            let seen = seen.unwrap_or(CellContent::Empty);
            let around = table.around(old);
            let read = read(new, around);
            let meant = meant_with(&read, around);
            // The same in other words, such as `1.50`.
            if read.content == seen && read.format.is_none() {
                return None;
            }
            let steps = table.steps((row, column), seen, (read.content, meant), read.format);
            Some(Edits::Workbook(steps))
        }
        Content::Grid(_) if old.is_some() => Some(Edits::Grid(vec![GridEdit::Set {
            row,
            column,
            seen: typed,
            value: new.to_owned(),
        }])),
        _ => None,
    }
}

/// Which bytes of `old` have become which text of `new`. Nothing if both are the same.
pub fn differ<'a>(old: &str, new: &'a str) -> Option<(Range<usize>, &'a str)> {
    if old == new {
        return None;
    }
    let same = |(a, b): &(char, char)| a == b;
    let front: usize = old
        .chars()
        .zip(new.chars())
        .take_while(same)
        .map(|(letter, _)| letter.len_utf8())
        .sum();
    let back: usize = old[front..]
        .chars()
        .rev()
        .zip(new[front..].chars().rev())
        .take_while(same)
        .map(|(letter, _)| letter.len_utf8())
        .sum();
    Some((front..old.len() - back, &new[front..new.len() - back]))
}

/// The step that makes one text file of another.
pub fn text_change(old: &str, new: &str) -> Option<Edits> {
    let (range, typed) = differ(old, new)?;
    Some(Edits::Text(vec![TextEdit {
        start: range.start,
        end: range.end,
        seen: old[range].to_owned(),
        new: typed.to_owned(),
    }]))
}

/// The steps that make one text file of another, one for each stretch of lines that differs, and the
/// text after them. That is exactly what the server has then: `text` keeps the breaks of all lines
/// that stay, and new ones get those of the lines around. Nothing if the breaks would make other
/// lines of it.
pub fn text_changes(text: &str, new: &str) -> Option<(Vec<TextEdit>, String)> {
    /// With more of them it is one step. The server takes only so many at once.
    const MOST: usize = 50;
    let (mut shown, wanted) = (with_plain_breaks(text), with_plain_breaks(new));
    let mut stretches: Vec<(Range<usize>, String)> = vec![];
    {
        let (old, now): (Vec<&str>, Vec<&str>) =
            (shown.split('\n').collect(), wanted.split('\n').collect());
        let mut known = HashMap::new();
        let mut numbers = vec![];
        for line in old.iter().chain(&now) {
            let next = known.len() as u32;
            numbers.push(*known.entry(*line).or_insert(next));
        }
        let mut starts = vec![0];
        for line in &old {
            starts.push(starts[starts.len() - 1] + line.len() + 1);
        }
        let (old_is, now_is) = numbers.split_at(old.len());
        for (from, to) in hunks(old_is, now_is) {
            let lines = &now[to];
            stretches.push(if from.end < old.len() {
                let lines = lines.iter().flat_map(|line| [*line, "\n"]);
                (starts[from.start]..starts[from.end], lines.collect())
            } else if from.start == 0 {
                (0..shown.len(), lines.join("\n"))
            } else {
                // The last line has no break of its own, so it is the one before that comes or goes.
                let lines = lines.iter().flat_map(|line| ["\n", *line]);
                (starts[from.start] - 1..shown.len(), lines.collect())
            });
        }
        if stretches.len() > MOST {
            stretches = vec![(0..shown.len(), wanted.clone())];
        }
    }
    let (mut after, mut steps) = (text.to_owned(), vec![]);
    // From the last to the first, so that none moves the place of another.
    for (range, new) in stretches.into_iter().rev() {
        shown.replace_range(range, &new);
        let Some((range, new, next)) = rejoined(&after, &shown) else {
            continue;
        };
        if with_plain_breaks(&next) != shown {
            return None;
        }
        steps.push(TextEdit {
            start: range.start,
            end: range.end,
            seen: after[range].to_owned(),
            new,
        });
        after = next;
    }
    Some((steps, after))
}

/// A text as a field shows it: every line break is one `\n`, however the file writes it.
pub fn with_plain_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// How the line that `at` is in ends, or else the one before it. The server has the same rule for
/// a break that somebody types.
fn break_at(text: &str, at: usize) -> &'static str {
    const BREAKS: [char; 2] = ['\r', '\n'];
    let after = text[at..].find(BREAKS).map(|next| at + next);
    let found = after.or_else(|| {
        let last = text[..at].rfind(BREAKS)?;
        Some(last - usize::from(text[..=last].ends_with("\r\n")))
    });
    match found.map(|found| &text[found..]) {
        Some(rest) if rest.starts_with("\r\n") => "\r\n",
        Some(rest) if rest.starts_with('\r') => "\r",
        _ => "\n",
    }
}

/// Where a place of the text with plain breaks is in the text itself.
fn place_of(text: &str, plain: usize) -> usize {
    let bytes = text.as_bytes();
    let mut at = 0;
    for _ in 0..plain {
        at += if bytes[at..].starts_with(b"\r\n") {
            2
        } else {
            1
        };
    }
    at
}

/// Which bytes of a text somebody has changed in a field with plain breaks, what they are now, and
/// the whole text after it. Nothing if both say the same.
fn rejoined(text: &str, shown: &str) -> Option<(Range<usize>, String, String)> {
    let old = with_plain_breaks(text);
    let (range, typed) = differ(&old, shown)?;
    let (start, end) = (place_of(text, range.start), place_of(text, range.end));
    let new = typed.replace('\n', break_at(text, start));
    let after = [&text[..start], &new, &text[end..]].concat();
    Some((start..end, new, after))
}

/// What a line or a cell says after somebody has changed it in a field, which shows
/// [`with_plain_breaks`] of it. All breaks that they haven't touched stay as they were.
pub fn with_breaks_of(text: &str, shown: &str) -> String {
    match rejoined(text, shown) {
        None => text.to_owned(),
        Some((.., after)) if with_plain_breaks(&after) == shown => after,
        Some(_) => shown.to_owned(),
    }
}

/// The step that somebody has typed, and the text after it. `text` is what the server has with all
/// steps until now, and `shown` what stands in the field, which knows only one kind of break.
/// Nothing if both say the same.
///
/// The step has to be in the server's own words. If it had a `\n` where the server puts `\r\n`,
/// all that is typed behind it would land in the wrong place.
pub fn typed_change(text: &str, shown: &str) -> Result<Option<(Edits, String)>, &'static str> {
    let Some((Range { start, end }, new, after)) = rejoined(text, shown) else {
        return Ok(None);
    };
    if with_plain_breaks(&after) != shown {
        return Err(
            "Two different line breaks would become one there. Change the line as a whole.",
        );
    }
    let edit = TextEdit {
        start,
        end,
        seen: text[start..end].to_owned(),
        new,
    };
    Ok(Some((Edits::Text(vec![edit]), after)))
}

/// A text with these steps in it, such as those that weren't saved before a restart. Nothing if
/// they don't fit.
pub fn with_steps(text: &str, edits: &Edits) -> Option<String> {
    let Edits::Text(steps) = edits else {
        return None;
    };
    let mut text = text.to_owned();
    for step in steps {
        if text.get(step.start..step.end)? != step.seen {
            return None;
        }
        text.replace_range(step.start..step.end, &step.new);
    }
    Some(text)
}

/// The text as it was before these steps, or nothing if they didn't lead to it.
pub fn without_steps(text: &str, edits: &Edits) -> Option<String> {
    let Edits::Text(steps) = edits else {
        return None;
    };
    let mut text = text.to_owned();
    for step in steps.iter().rev() {
        let there = step.start..step.start + step.new.len();
        if text.get(there.clone())? != step.new {
            return None;
        }
        text.replace_range(there, &step.seen);
    }
    Some(text)
}

/// The step that changes one line. Offsets there count characters.
pub fn line_change(spot: Spot, old: &str, new: &str) -> Option<Edits> {
    let (range, typed) = differ(old, new)?;
    let start = old[..range.start].chars().count();
    let end = start + old[range].chars().count();
    let (seen, new) = (old.to_owned(), typed.to_owned());
    Some(match spot {
        Spot::Paragraph(paragraph) => Edits::Word(vec![WordEdit::Type {
            paragraph,
            seen,
            start,
            end,
            new,
        }]),
        Spot::Slide {
            slide,
            text,
            paragraph,
        } => Edits::Deck(vec![SlideEdit::Type {
            slide,
            text,
            paragraph,
            seen,
            start,
            end,
            new,
        }]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Cell, Cells, Grid, Lined, Locked, Sheet, Style};

    fn own(index: usize, text: &str, style: Option<&str>) -> Paragraph {
        Paragraph {
            index,
            text: text.into(),
            locked: vec![],
            runs: vec![],
            links: vec![],
            style: style.map(Into::into),
            align: None,
            list: None,
        }
    }

    #[test]
    fn only_rows_that_show_something_are_filled() {
        let row = |cells: &[&str]| cells.iter().map(|&own| own.to_owned()).collect();
        let rows = vec![row(&["", ""]), row(&["", "a"]), row(&[]), row(&["b"])];
        let grid = Content::Grid(aulora_api::documents::Grid { rows });
        let table = &mut tables(&grid, Region::default())[0];
        assert_eq!(table.filled(9), [1, 3]);
        assert_eq!(table.filled(1), [1]);
        let cell = TableCell {
            shown: "c".into(),
            ..TableCell::default()
        };
        table.put(900_000, 3, cell);
        assert_eq!(table.filled(9), [1, 3, 900_000]);
    }

    #[test]
    fn a_document_is_shown_line_by_line_with_what_is_locked() {
        let mut locked = own(1, "\u{fffc}", None);
        locked.locked.push(Locked {
            start: 0,
            end: 1,
            reason: "A picture.".into(),
        });
        let title = Style {
            id: "H1".into(),
            name: "Heading 1".into(),
            kind: "paragraph".into(),
            based_on: None,
            heading: Some(1),
            format: aulora_api::documents::TextFormat::default(),
        };
        let word = Content::Word(Word {
            styles: vec![title],
            blocks: vec![
                Block::Paragraph(own(0, "Trail", Some("H1"))),
                Block::Paragraph(locked),
                Block::Other,
            ],
        });
        let lines = lines(&word);
        assert_eq!(lines[0].look, Look::Heading(1));
        assert_eq!(lines[1].locked.as_deref(), Some("A picture."));
        assert_eq!((lines[2].look, lines[2].spot), (Look::Missing, None));
    }

    #[test]
    fn cells_have_names_and_places() {
        for (at, there) in [
            ("A1", (0, 0)),
            ("Z2", (1, 25)),
            ("AA10", (9, 26)),
            ("ZZ1", (0, 701)),
        ] {
            assert_eq!(place(at), Some(there));
            assert_eq!(name_of(there.0, there.1), at);
        }
        for odd in ["", "7", "A", "A0", "Ä1", "A-1"] {
            assert_eq!(place(odd), None, "{odd}");
        }
    }

    #[test]
    fn a_sheet_shows_results_and_changes_what_was_seen() {
        let sheet = Sheet {
            name: "Costs".into(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let sum = Cell {
            at: "B2".into(),
            holds: CellContent::Formula("A1*2".into()),
            result: Some(CellResult::Known {
                value: CellContent::Number(4.5),
                differs: vec![],
            }),
            format: 0,
        };
        let book = Content::Workbook(Workbook {
            sheets: vec![sheet],
            formats: vec![],
            cells: vec![Cells {
                sheet: 0,
                cells: vec![sum],
                parted: vec![],
            }],
            lines: vec![],
            from_1904: false,
        });
        let table = tables(&book, Region::default()).remove(0);
        let cell = table.get(1, 1).unwrap();
        assert_eq!(cell.shown, "4.5");
        assert_eq!(table.typed(1, 1), "=A1*2");
        assert_eq!(cell_change(&book, &table, (1, 1), "=A1*2"), None);
        let set = |at, new: &str| match cell_change(&book, &table, at, new) {
            Some(Edits::Workbook(mut all)) => match all.remove(0) {
                SheetEdit::Set {
                    cell,
                    seen,
                    content,
                    ..
                } => (cell, seen, content),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let (at, seen, content) = set((1, 1), "7");
        assert_eq!(at, "B2");
        assert_eq!(seen, CellContent::Formula("A1*2".into()));
        assert_eq!(content, CellContent::Number(7.));
        // One that was empty until now.
        assert_eq!(set((8, 0), "x").1, CellContent::Empty);
    }

    #[test]
    fn a_large_sheet_is_here_to_its_last_cell() {
        let cell = |at: &str, holds| Cell {
            at: at.into(),
            holds,
            result: None,
            format: 0,
        };
        let sheet = Sheet {
            name: "Tides".into(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let cells = vec![
            cell("A1", CellContent::Number(1.)),
            cell("XEZ900000", CellContent::Text("last".into())),
            // Only coloured.
            cell("XFD1048576", CellContent::Empty),
        ];
        let book = Content::Workbook(Workbook {
            sheets: vec![sheet],
            formats: vec![],
            cells: vec![Cells {
                sheet: 0,
                cells,
                parted: vec!["XEZ900000".into()],
            }],
            lines: vec![],
            from_1904: false,
        });
        let mut table = tables(&book, Region::default()).remove(0);
        assert_eq!((table.rows, table.columns), (900_000, 16_380));
        assert_eq!(table.get(899_999, 16_379).unwrap().shown, "last");
        assert_eq!(table.get(5, 5), None);

        // Whoever changes a text with two looks is told before, and it has one from then on.
        assert_eq!((table.warning(0, 0), table.warning(5, 5)), (None, None));
        assert_eq!(table.warning(899_999, 16_379), Some(PARTED));
        table.type_in((899_999, 16_379), "the end", true);
        assert_eq!(table.warning(899_999, 16_379), None);
    }

    #[test]
    fn a_date_is_shown_and_typed_as_one() {
        let day = CellFormat {
            number: Some("yyyy-mm-dd".into()),
            ..CellFormat::default()
        };
        let cell = |at: &str, holds, result| Cell {
            at: at.into(),
            holds,
            result,
            format: 1,
        };
        let known = |value| CellResult::Known {
            value,
            differs: vec![],
        };
        let next = CellContent::Formula("A1+1".into());
        let number = CellContent::Number;
        let cells = vec![
            cell("A1", number(44_922.), None),
            cell("B1", next, Some(known(number(44_923.)))),
            cell("C1", CellContent::Text("soon".into()), None),
        ];
        let sheet = Sheet {
            name: "Trips".into(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let mut book = Workbook {
            sheets: vec![sheet],
            formats: vec![CellFormat::default(), day],
            cells: vec![Cells {
                sheet: 0,
                cells,
                parted: vec![],
            }],
            lines: vec![],
            from_1904: true,
        };
        let shown = |book: &Workbook, column| {
            let table = tables(&Content::Workbook(book.clone()), Region::default()).remove(0);
            let typed = table.typed(0, column);
            (table.get(0, column).unwrap().into_owned(), typed)
        };
        let (first, typed) = shown(&book, 0);
        assert_eq!((first.shown.as_str(), first.note), ("2026-12-28", None));
        assert_eq!(typed, "2026-12-28");
        let (next, typed) = shown(&book, 1);
        assert_eq!(
            (next.shown.as_str(), typed.as_str()),
            ("2026-12-29", "=A1+1")
        );
        assert_eq!(shown(&book, 2).0.shown, "soon");
        // The same numbers mean other days where the count begins in 1900.
        book.from_1904 = false;
        assert_eq!(shown(&book, 0).0.shown, "2022-12-27");
        book.cells[0].cells[0].holds = CellContent::Number(12.);
        let early = shown(&book, 0).0;
        assert_eq!(early.shown, "12");
        assert_eq!(early.note.as_deref(), Some(EARLY));
    }

    #[test]
    fn an_empty_cell_has_the_format_of_its_row_or_its_column() {
        let format = |number: &str| CellFormat {
            number: Some(number.into()),
            fill: Some("FFFF00".into()),
            ..CellFormat::default()
        };
        let line = |rows, at, format| Lined {
            sheet: 0,
            rows,
            first: at,
            last: at + 1,
            format,
        };
        let book = Content::Workbook(Workbook {
            sheets: vec![Sheet {
                name: "Rates".into(),
                hidden: false,
                cells: true,
                columns: vec![],
                rows: vec![],
                merged: vec![],
                frozen: (0, 0),
            }],
            formats: vec![CellFormat::default(), format("0%"), format("\"$\"0")],
            cells: vec![],
            // Rows 5 and 6, and the columns B and C.
            lines: vec![line(true, 5, 2), line(false, 2, 1)],
            from_1904: false,
        });
        let table = tables(&book, Region::default()).remove(0);
        // It doesn't get longer by that, and nothing stands there.
        assert_eq!((table.rows, table.columns), (0, 0));
        assert_eq!(table.typed(8, 1), "");
        assert_eq!((table.get(8, 0), table.get(8, 3)), (None, None));
        let own = table.get(8, 2).unwrap();
        assert_eq!(own.format.as_ref().unwrap().fill.as_deref(), Some("FFFF00"));
        let typed = |at| match cell_change(&book, &table, at, "5") {
            Some(Edits::Workbook(all)) => match all.as_slice() {
                [
                    SheetEdit::Set {
                        seen,
                        content,
                        number,
                        ..
                    },
                ] => {
                    assert_eq!(*seen, CellContent::Empty);
                    (content.clone(), number.clone().unwrap())
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        // It would show 500% otherwise.
        assert_eq!(typed((8, 1)), (CellContent::Number(0.05), "0%".into()));
        assert_eq!(typed((4, 1)), (CellContent::Number(5.), "\"$\"0".into()));
        assert_eq!(typed((8, 3)), (CellContent::Number(5.), "General".into()));
        // The same before the server has answered.
        let mut table = table.clone();
        table.type_in((8, 1), "5", true);
        assert_eq!(table.get(8, 1).unwrap().shown, "5%");
    }

    #[test]
    fn a_table_of_text_stays_text() {
        let grid = Content::Grid(Grid {
            rows: vec![
                vec!["=1+1".into(), "b".into()],
                vec![],
                vec!["".into(), "ç".into()],
                vec!["c".into()],
            ],
        });
        let mut table = tables(&grid, Region::default()).remove(0);
        assert_eq!((table.columns, table.rows), (2, 4));
        let shown = |table: &Table, row, column| table.get(row, column).map(|it| it.shown.clone());
        for (row, column, text) in [
            (0, 0, "=1+1"),
            (0, 1, "b"),
            (2, 0, ""),
            (2, 1, "ç"),
            (3, 0, "c"),
        ] {
            assert_eq!(shown(&table, row, column).as_deref(), Some(text));
        }
        for (row, column) in [(0, 2), (1, 0), (3, 1), (4, 0)] {
            assert_eq!(shown(&table, row, column), None);
        }
        let edit = cell_change(&grid, &table, (0, 1), "x");
        assert!(matches!(edit, Some(Edits::Grid(_))));
        // There is no cell there, and the server would refuse to set one.
        assert_eq!(cell_change(&grid, &table, (3, 1), "x"), None);
        // What somebody has typed stands over what the file had.
        let new = TableCell {
            shown: "x".into(),
            ..TableCell::default()
        };
        table.put(0, 1, new);
        assert_eq!(shown(&table, 0, 1).as_deref(), Some("x"));
        assert_eq!(shown(&table, 0, 0).as_deref(), Some("=1+1"));
    }

    #[test]
    fn what_is_typed_shows_what_it_became_and_can_be_a_text_after_all() {
        let sheet = Sheet {
            name: "Tides".into(),
            hidden: false,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let book = Content::Workbook(Workbook {
            sheets: vec![sheet],
            ..Workbook::default()
        });
        let mut table = tables(&book, Region::of("de_DE")).remove(0);
        let set = |seen, content| SheetEdit::Set {
            sheet: "Tides".into(),
            cell: "B2".into(),
            seen,
            content,
            number: None,
        };
        let format = |number: &str| SheetEdit::FormatCells {
            sheet: "Tides".into(),
            range: "B2".into(),
            format: CellFormat {
                number: Some(number.into()),
                ..CellFormat::default()
            },
        };
        let quarter = CellContent::Number(0.25);
        let steps = vec![set(CellContent::Empty, quarter.clone()), format("0%")];
        let change = cell_change(&book, &table, (1, 1), "25%");
        assert_eq!(change, Some(Edits::Workbook(steps)));
        let (words, back) = table.type_in((1, 1), "25%", true).unwrap();
        assert_eq!(words, "25%, which is the number 0,25");
        let cell = table.get(1, 1).unwrap().into_owned();
        assert_eq!(
            (cell.shown.as_str(), table.typed(1, 1)),
            ("25%", "25%".into())
        );
        assert_eq!(cell.side, Some(Horizontal::Right));
        // As text it is what was typed, and the cell looks as before.
        let text = CellContent::Text("25%".into());
        let steps = vec![set(quarter, text), format("General")];
        assert_eq!(back, Edits::Workbook(steps));
        assert!(table.type_in((1, 1), "'25%", true).is_none());
        assert_eq!(table.get(1, 1).unwrap().shown, "25%");
        // The same number in other words changes nothing.
        table.type_in((2, 2), "1,5", true);
        assert_eq!(table.typed(2, 2), "1,5");
        assert_eq!(cell_change(&book, &table, (2, 2), "1,50"), None);
        // A number that brings no format says with which one it is meant.
        let meant = |table: &Table, at, text: &str| match cell_change(&book, table, at, text) {
            Some(Edits::Workbook(all)) => match all.as_slice() {
                [SheetEdit::Set { number, .. }] => number.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert_eq!(meant(&table, (2, 2), "2").as_deref(), Some("General"));
        table.type_in((3, 3), "10 €", true);
        let euros = "#,##0 \"€\"";
        for text in ["20", "20 €"] {
            assert_eq!(
                meant(&table, (3, 3), text).as_deref(),
                Some(euros),
                "{text}"
            );
        }
        assert_eq!(meant(&table, (3, 3), "words"), None);
    }

    #[test]
    fn steps_that_were_not_saved_are_put_into_the_text_again() {
        let mut edits = vec![];
        let mut text = "one".to_owned();
        for new in ["one two", "öne two", "öne"] {
            let Some(Edits::Text(step)) = text_change(&text, new) else {
                unreachable!()
            };
            edits.extend(step);
            text = new.to_owned();
        }
        let edits = Edits::Text(edits);
        assert_eq!(with_steps("one", &edits).as_deref(), Some("öne"));
        // Somebody else has changed it since.
        assert_eq!(with_steps("two", &edits), None);
        // The same way back.
        assert_eq!(without_steps("öne", &edits).as_deref(), Some("one"));
        assert_eq!(without_steps("one", &edits), None);
    }

    #[test]
    fn lines_that_stay_keep_their_own_breaks() {
        let changed = |text: &str, new: &str| {
            let (steps, after) = text_changes(text, new).unwrap();
            let edits = Edits::Text(steps.clone());
            assert_eq!(with_steps(text, &edits).as_deref(), Some(&*after));
            assert_eq!(with_plain_breaks(&after), with_plain_breaks(new));
            // As the server writes them: no step brings another break than the lines around have.
            let mut before = text.to_owned();
            for step in &steps {
                let plain = with_plain_breaks(&step.new);
                assert_eq!(step.new, plain.replace('\n', break_at(&before, step.start)));
                before.replace_range(step.start..step.end, &step.new);
            }
            (steps.len(), after)
        };
        let mixed = "ONE\ntwo\nTHREE\r\nfour\nABCDE";
        let wanted = "ONE\nXtwo\nTHREE\r\nfourY\nABCDE";
        assert_eq!(changed(mixed, wanted), (2, wanted.to_owned()));
        // Another version of the whole text, which had only one kind.
        let plain = with_plain_breaks(wanted);
        assert_eq!(changed(mixed, &plain), (2, wanted.to_owned()));
        // At the end, at the beginning, and all of it.
        for (text, new, wanted) in [
            ("a\r\nb", "a\nb\nc", "a\r\nb\r\nc"),
            ("a\r\nb\r\nc", "a\nb", "a\r\nb"),
            ("a\nb\r\nc", "x\na\nb\nc", "x\na\nb\r\nc"),
            ("a\r\nb", "c", "c"),
            ("", "a\nb", "a\nb"),
            ("a\nb", "", ""),
            ("a\n\r\nb", "a\n\nc", "a\n\r\nc"),
        ] {
            assert_eq!(changed(text, new).1, wanted, "{text:?}");
        }
        assert_eq!(changed("a\r\nb", "a\nb"), (0, "a\r\nb".to_owned()));
        let many: Vec<String> = (0..200).map(|line| line.to_string()).collect();
        let other: Vec<String> = (0..200).map(|line| (line * line + 7).to_string()).collect();
        let (many, other) = (many.join("\r\nsame\r\n"), other.join("\nsame\n"));
        let (steps, _) = changed(&many, &other);
        assert_eq!(steps, 1, "more than the server takes at once");
    }

    #[test]
    fn what_is_typed_has_the_line_breaks_of_the_file() {
        let step = |text: &str, shown: &str| {
            let (edits, after) = typed_change(text, shown).unwrap().unwrap();
            let Edits::Text(mut steps) = edits else {
                panic!("not a text");
            };
            let own = steps.remove(0);
            assert_eq!(
                with_steps(text, &Edits::Text(vec![own.clone()])).unwrap(),
                after
            );
            assert_eq!(with_plain_breaks(&after), shown);
            ((own.start, own.end, own.seen, own.new), after)
        };
        // Enter in the second line, a letter behind it, and one in the line after that.
        let (own, text) = step("one\r\ntwo\r\nthree\r\n", "one\ntw\no\nthree\n");
        assert_eq!(own, (7, 7, String::new(), "\r\n".into()));
        let (own, text) = step(&text, "one\ntw\nxo\nthree\n");
        assert_eq!(own, (9, 9, String::new(), "x".into()));
        let (own, text) = step(&text, "one\ntw\nxo\nthree!\n");
        assert_eq!(
            (own.0, text.as_str()),
            (18, "one\r\ntw\r\nxo\r\nthree!\r\n")
        );
        // Two lines become one again.
        let (own, _) = step(&text, "one\ntwxo\nthree!\n");
        assert_eq!(own, (7, 9, "\r\n".into(), String::new()));
        // Every line keeps its own break, and one without any gets the one before.
        assert_eq!(step("a\nb\r\nc\n", "a\nb1\n2\nc\n").1, "a\nb1\r\n2\r\nc\n");
        assert_eq!(step("a\rb", "a\nb\nc").1, "a\rb\rc");
        assert_eq!(step("ü", "ü\n").1, "ü\n");
        assert_eq!(typed_change("a\r\nb", "a\nb"), Ok(None));
        // The same for what is changed as a whole, such as a cell.
        assert_eq!(with_breaks_of("a\r\nb", "a\nb"), "a\r\nb");
        assert_eq!(with_breaks_of("a\r\nb", "a\nb\nc"), "a\r\nb\r\nc");
        assert_eq!(with_breaks_of("a\rb\nc", "a\n\nc"), "a\n\nc");
        assert_eq!(with_breaks_of("a", "a\nb"), "a\nb");
        // One `\r` and one `\n` with nothing between them would be a single break.
        assert!(typed_change("a\rb\nc", "a\n\nc").is_err());
    }

    #[test]
    fn a_change_is_as_small_as_it_can_be() {
        assert_eq!(differ("same", "same"), None);
        assert_eq!(differ("one two", "one new two"), Some((4..4, "new ")));
        // Letters of several bytes are never cut.
        assert_eq!(differ("aäb", "aöb"), Some((1..3, "ö")));
        assert_eq!(differ("aa", "aaa"), Some((2..2, "a")));
        assert_eq!(differ("abab", "ab"), Some((2..4, "")));
        let Some(Edits::Word(edit)) = line_change(Spot::Paragraph(3), "äö x", "äö y") else {
            unreachable!()
        };
        // Characters there, and bytes in a text file.
        assert!(matches!(
            edit[0],
            WordEdit::Type {
                start: 3,
                end: 4,
                ..
            }
        ));
        let Some(Edits::Text(edit)) = text_change("äö x", "äö y") else {
            unreachable!()
        };
        assert_eq!(
            (edit[0].start, edit[0].end, edit[0].seen.as_str()),
            (5, 6, "x")
        );
    }
}
