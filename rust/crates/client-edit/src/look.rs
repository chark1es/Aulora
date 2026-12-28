//! What a file holds, as lines and tables that can be drawn, and what a change on screen is for
//! the server. Nothing here draws.

use std::{borrow::Cow, collections::HashMap, ops::Range, sync::Arc};

use crate::{
    dates::{EARLY, Moment, moment},
    format::{Marks, of_cell, of_style},
    grid::Area,
    numbers,
};

use aulora_api::documents::{
    Block, CellContent, CellFormat, CellResult, Content, Edits, GridEdit, Horizontal, Link,
    ListKind, Paragraph, Run, SheetEdit, SlideEdit, TextEdit, TextFormat, Word, WordEdit,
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableCell {
    /// What it shows.
    pub shown: String,
    /// What stands in the field for changing it.
    pub typed: String,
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
}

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

fn words(content: &CellContent) -> String {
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
    from_1904: bool,
) -> TableCell {
    let typed = words(holds);
    let (mut shown, mut note) = match result {
        Some(CellResult::Known { value, differs }) => {
            let note = (!differs.is_empty()).then(|| differs.join(" "));
            (words(value), note)
        }
        Some(CellResult::Unknown { why }) => (typed.clone(), Some(why.clone())),
        None => (typed.clone(), None),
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
                if let Some(own) = numbers::number(*number, format) {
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
        typed,
        holds: Some(holds.clone()),
        note,
        locked: *holds == CellContent::Unreadable,
        marks: Marks::default(),
        format: None,
        side,
    }
}

/// The sheets of a workbook, or the one table of a CSV file.
pub fn tables(content: &Content) -> Vec<Table> {
    match content {
        Content::Workbook(book) => {
            let sheets = book.sheets.iter().enumerate();
            // Many cells have the same one.
            let formats: Vec<_> = book.formats.iter().cloned().map(Arc::new).collect();
            let shown = sheets.filter(|(_, sheet)| sheet.cells && !sheet.hidden);
            let table = |(at, sheet): (usize, &aulora_api::documents::Sheet)| {
                let mut table = Table::new(sheet.name.clone());
                let cells = book.cells.iter().filter(|cells| cells.sheet == at);
                for own in cells.flat_map(|cells| &cells.cells) {
                    let Some((row, column)) = place(&own.at) else {
                        continue;
                    };
                    let format = formats.get(own.format as usize);
                    let mut cell = cell(
                        &own.holds,
                        own.result.as_ref(),
                        format.and_then(|format| format.number.as_deref()),
                        book.from_1904,
                    );
                    cell.marks = of_cell(format.map(|format| &**format));
                    let side = format.and_then(|format| format.align);
                    cell.side = side
                        .filter(|side| *side != Horizontal::General)
                        .or(cell.side);
                    cell.format = format.cloned();
                    table.put(row, column, cell);
                }
                table
            };
            shown.map(table).collect()
        }
        Content::Grid(grid) => {
            let mut table = Table::new(String::new());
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
    pub fn new(name: String) -> Self {
        Self {
            name,
            rows: 0,
            columns: 0,
            cells: HashMap::new(),
            texts: Texts::default(),
        }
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
    pub fn filled(&self, area: &Area) -> Vec<((usize, usize), &TableCell)> {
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

    /// What each cell shows that isn't empty, by its row and column, from the first to the last.
    pub fn shown(&self) -> Vec<((usize, usize), &str)> {
        let own = self.cells.iter();
        let own = own.map(|(place, cell)| (*place, cell.shown.as_str()));
        let rows = 0..self.texts.rows.len();
        let texts = rows.flat_map(|row| {
            let columns =
                (0..).map_while(move |column| Some((column, self.texts.get(row, column)?)));
            columns.map(move |(column, text)| ((row, column), text))
        });
        // What somebody has typed stands over what the file had.
        let texts = texts.filter(|(place, _)| !self.cells.contains_key(place));
        let mut all: Vec<_> = own
            .chain(texts)
            .filter(|(_, text)| !text.is_empty())
            .collect();
        all.sort_unstable_by_key(|(place, _)| *place);
        all
    }

    pub fn get(&self, row: usize, column: usize) -> Option<Cow<'_, TableCell>> {
        if let Some(cell) = self.cells.get(&(row, column)) {
            return Some(Cow::Borrowed(cell));
        }
        let text = self.texts.get(row, column)?;
        Some(Cow::Owned(TableCell {
            shown: text.to_owned(),
            typed: text.to_owned(),
            ..TableCell::default()
        }))
    }
}

/// What somebody means by what they type into a cell.
pub fn meant(text: &str) -> CellContent {
    let trimmed = text.trim();
    if text.is_empty() {
        CellContent::Empty
    } else if let Some(formula) = trimmed.strip_prefix('=').filter(|rest| !rest.is_empty()) {
        CellContent::Formula(formula.to_owned())
    } else if let Some(number) = number(trimmed) {
        CellContent::Number(number)
    } else {
        match trimmed.to_ascii_uppercase().as_str() {
            "TRUE" => CellContent::Bool(true),
            "FALSE" => CellContent::Bool(false),
            _ => CellContent::Text(text.to_owned()),
        }
    }
}

/// Only what reads the same as a number again. `007` and a telephone number stay text.
fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let whole = digits.split('.').next().unwrap_or_default();
    let plain = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let padded = whole.len() > 1 && whole.starts_with('0');
    let short = digits.len() <= 15;
    (plain && !whole.is_empty() && !padded && short)
        .then(|| text.parse().ok())
        .flatten()
}

/// The step that sets a cell. Nothing if it holds that already.
pub fn cell_change(
    content: &Content,
    table: &Table,
    (row, column): (usize, usize),
    new: &str,
) -> Option<Edits> {
    let old = table.get(row, column);
    let old = old.as_deref();
    let typed = old.map(|cell| cell.typed.as_str()).unwrap_or_default();
    if typed == new || old.is_some_and(|cell| cell.locked) {
        return None;
    }
    match content {
        Content::Workbook(_) => Some(Edits::Workbook(vec![SheetEdit::Set {
            sheet: table.name.clone(),
            cell: name_of(row, column),
            seen: old
                .and_then(|cell| cell.holds.clone())
                .unwrap_or(CellContent::Empty),
            content: meant(new),
        }])),
        Content::Grid(_) if old.is_some() => Some(Edits::Grid(vec![GridEdit::Set {
            row,
            column,
            seen: typed.to_owned(),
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

/// The step that somebody has typed, and the text after it. `text` is what the server has with all
/// steps until now, and `shown` what stands in the field, which knows only one kind of break.
/// Nothing if both say the same.
///
/// The step has to be in the server's own words. If it had a `\n` where the server puts `\r\n`,
/// all that is typed behind it would land in the wrong place.
pub fn typed_change(text: &str, shown: &str) -> Result<Option<(Edits, String)>, &'static str> {
    let old = with_plain_breaks(text);
    let Some((range, typed)) = differ(&old, shown) else {
        return Ok(None);
    };
    let (start, end) = (place_of(text, range.start), place_of(text, range.end));
    let new = typed.replace('\n', break_at(text, start));
    let after = [&text[..start], &new, &text[end..]].concat();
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
    use aulora_api::documents::{Cell, CellFormat, Cells, Grid, Locked, Sheet, Style, Workbook};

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
            }],
            from_1904: false,
        });
        let table = tables(&book).remove(0);
        let cell = table.get(1, 1).unwrap();
        assert_eq!((cell.shown.as_str(), cell.typed.as_str()), ("4.5", "=A1*2"));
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
            cells: vec![Cells { sheet: 0, cells }],
            from_1904: false,
        });
        let table = tables(&book).remove(0);
        assert_eq!((table.rows, table.columns), (900_000, 16_380));
        assert_eq!(table.get(899_999, 16_379).unwrap().shown, "last");
        assert_eq!(table.get(5, 5), None);
    }

    #[test]
    fn a_date_is_shown_as_one_and_typed_as_its_number() {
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
            cells: vec![Cells { sheet: 0, cells }],
            from_1904: true,
        };
        let shown = |book: &Workbook, column| {
            let table = tables(&Content::Workbook(book.clone())).remove(0);
            table.get(0, column).unwrap().clone()
        };
        let first = shown(&book, 0);
        assert_eq!(first.shown, "2026-12-28");
        assert_eq!((first.typed.as_str(), first.note), ("44922", None));
        let next = shown(&book, 1);
        assert_eq!(
            (next.shown.as_str(), next.typed.as_str()),
            ("2026-12-29", "=A1+1")
        );
        assert_eq!(shown(&book, 2).shown, "soon");
        // The same numbers mean other days where the count begins in 1900.
        book.from_1904 = false;
        assert_eq!(shown(&book, 0).shown, "2022-12-27");
        book.cells[0].cells[0].holds = CellContent::Number(12.);
        let early = shown(&book, 0);
        assert_eq!(early.shown, "12");
        assert_eq!(early.note.as_deref(), Some(EARLY));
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
        let mut table = tables(&grid).remove(0);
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
    fn what_is_typed_into_a_cell_means_what_it_looks_like() {
        assert_eq!(meant("-1.5"), CellContent::Number(-1.5));
        assert_eq!(meant("0"), CellContent::Number(0.));
        for text in ["007", "+49 30 1234", "1e5", "nan", ".5", "1.2.3", "="] {
            assert_eq!(meant(text), CellContent::Text(text.into()), "{text}");
        }
        assert_eq!(meant("true"), CellContent::Bool(true));
        assert_eq!(
            meant("=SUM(A1:A2)"),
            CellContent::Formula("SUM(A1:A2)".into())
        );
        assert_eq!(meant(""), CellContent::Empty);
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
