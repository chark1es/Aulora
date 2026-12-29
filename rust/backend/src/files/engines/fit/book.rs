//! Workbooks. Their rows and columns have no names, so what they hold has to show that they are
//! where they were.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, kept, moved, open};
use aulora_documents::{
    BookModel, CellContent, CellFormat, Document, Edit, Format as Office, Outline, Sheet,
    SheetEdit, SheetModel,
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

const SHEET: &str = "somebody renamed or removed that sheet";
const SHEETS: &str = "somebody added, moved or removed sheets";
const SHIFTED: &str = "somebody added or removed rows or columns there";
const READS: &str = "somebody changed the cells or names that the formula uses";
const SIZE: &str = "somebody changed that size too";
const MERGED: &str = "somebody merged or split cells there";

/// The row and column of an address such as `B7`.
fn address(text: &str) -> Option<(u32, u32)> {
    let split = text.find(|c: char| c.is_ascii_digit())?;
    Some((text[split..].parse().ok()?, letters(&text[..split])?))
}

fn letters(text: &str) -> Option<u32> {
    let mut number = 0u32;
    for byte in text.bytes() {
        let digit = byte.to_ascii_uppercase().checked_sub(b'A')?;
        let digit = u32::from(digit).checked_add(1).filter(|d| *d <= 26)?;
        number = number.checked_mul(26)?.checked_add(digit)?;
    }
    (number > 0).then_some(number)
}

/// The cells of one row or column that hold something, in order.
type Line = Vec<(u32, String)>;

/// The rows of a sheet, or its columns, that hold something: which one, and what. A
/// formula counts as one whatever it says, because it changes when others move.
fn lines(sheet: &Sheet, rows: bool) -> BTreeMap<u32, Line> {
    let mut found: BTreeMap<u32, Line> = BTreeMap::new();
    for cell in &sheet.cells {
        let Some((row, column)) = address(&cell.address) else {
            continue;
        };
        let holds = match &cell.content {
            CellContent::Empty => continue,
            CellContent::Formula(_) | CellContent::Unreadable => "=".to_owned(),
            other => format!("{other:?}"),
        };
        let (line, across) = if rows { (row, column) } else { (column, row) };
        found.entry(line).or_default().push((across, holds));
    }
    found
}

/// Where each kind of line stands.
fn places(lines: &BTreeMap<u32, Line>) -> HashMap<&Line, Vec<u32>> {
    let mut found: HashMap<&Line, Vec<u32>> = HashMap::new();
    for (at, line) in lines {
        found.entry(line).or_default().push(*at);
    }
    found
}

/// Whether every row and column is certainly where it was. One that is there once on both sides
/// shows it for itself and for all in front of it.
fn stands(own: &Sheet, theirs: &Sheet) -> bool {
    [true, false].into_iter().all(|rows| {
        let (old, new) = (lines(own, rows), lines(theirs, rows));
        let (before, now) = (places(&old), places(&new));
        let mut last = 0;
        for (line, at) in &before {
            if let ([at], Some([there])) = (&at[..], now.get(line).map(Vec::as_slice)) {
                if at != there {
                    return false;
                }
                last = last.max(*at);
            }
        }
        // Behind the last of them, others have to show it.
        let behind = |lines: &BTreeMap<u32, Line>| -> Vec<u32> {
            lines.range(last + 1..).map(|(at, _)| *at).collect()
        };
        if behind(&old) == behind(&new) {
            return true;
        }
        old.range(last + 1..).all(|(at, line)| {
            // As many like it as before, or one of them may be new.
            let count = |all: &HashMap<&Line, Vec<u32>>| {
                let all = all.get(line).into_iter().flatten();
                all.filter(|at| **at > last).count()
            };
            let stays = |there: &Line| match there == line {
                true => count(&before) == count(&now),
                false => there.iter().any(|cell| line.binary_search(cell).is_ok()),
            };
            new.get(at).is_some_and(stays)
        })
    })
}

/// Whether both hold the same in some of their cells.
fn alike(own: &Sheet, theirs: &Sheet, inside: impl Fn(u32, u32) -> bool) -> bool {
    let held = |sheet: &Sheet| -> Vec<String> {
        let cells = sheet.cells.iter().filter(|cell| {
            let at = address(&cell.address);
            cell.content != CellContent::Empty && at.is_some_and(|(row, col)| inside(row, col))
        });
        cells
            .map(|cell| format!("{} {:?}", cell.address, cell.content))
            .collect()
    };
    held(own) == held(theirs)
}

/// `3:4` or `B:D` as a stretch.
fn stretch(text: &str, read: fn(&str) -> Option<u32>) -> Option<Range<u32>> {
    let text = text.replace('$', "");
    let (first, last) = text.split_once(':').unwrap_or((&text, &text));
    let (first, last) = (read(first)?, read(last)?);
    Some(first.min(last)..first.max(last).saturating_add(1))
}

fn digits(text: &str) -> Option<u32> {
    text.parse().ok()
}

/// The rows and columns of a range such as `B2:C5`.
fn area(text: &str) -> Option<(Range<u32>, Range<u32>)> {
    let row = |text: &str| address(text).map(|at| at.0);
    let column = |text: &str| address(text).map(|at| at.1);
    Some((stretch(text, row)?, stretch(text, column)?))
}

/// One version of a workbook.
struct Book<'a> {
    file: Document<'a>,
    sheets: Vec<Sheet>,
    /// The number that the file keeps for each sheet.
    ids: Vec<String>,
    /// Its looks, read if they are asked for.
    model: OnceCell<BookModel>,
}

impl<'a> Book<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, Refusal> {
        let file = open(Office::Xlsx, bytes)?;
        let Outline::Sheets(sheets) = file.outline()? else {
            return moved(SHEET);
        };
        let ids = file.ids()?;
        Ok(Self {
            file,
            sheets,
            ids,
            model: OnceCell::new(),
        })
    }

    fn called(&self, name: &str) -> Option<usize> {
        let mut all = self.sheets.iter();
        all.position(|sheet| sheet.name.to_lowercase() == name.to_lowercase())
    }

    fn model(&self) -> Result<&BookModel, Refusal> {
        if self.model.get().is_none() {
            let _ = self.model.set(self.file.workbook()?);
        }
        self.model.get().map_or_else(|| moved(SHEET), Ok)
    }

    fn form(&self, sheet: usize) -> Result<&SheetModel, Refusal> {
        let found = self.model()?.sheets.get(sheet);
        found.map_or_else(|| moved(SHEET), Ok)
    }

    /// How the cells of a range look in what `wanted` says, but for those that look as a cell
    /// that nobody has given a look.
    fn looks(&self, sheet: usize, range: &str, wanted: &CellFormat) -> Result<Looks, Refusal> {
        let formats = &self.model()?.formats;
        let look = |style: usize| {
            let held = formats.get(style);
            said(wanted, &held.cloned().unwrap_or_default())
        };
        let (plain, area) = (look(0), area(range));
        let mut cells = BTreeMap::new();
        for cell in &self.sheets[sheet].cells {
            let Some((row, column)) = address(&cell.address) else {
                continue;
            };
            let inside = |(rows, columns): &(Range<u32>, Range<u32>)| {
                rows.contains(&row) && columns.contains(&column)
            };
            let format = look(cell.style as usize);
            if area.as_ref().is_none_or(inside) && format != plain {
                cells.insert((row, column), format);
            }
        }
        Ok(Looks { plain, cells })
    }
}

#[derive(PartialEq)]
struct Looks {
    plain: CellFormat,
    cells: BTreeMap<(u32, u32), CellFormat>,
}

/// What a format says of the things that `wanted` would set.
fn said(wanted: &CellFormat, held: &CellFormat) -> CellFormat {
    CellFormat {
        number: kept(&wanted.number, false, &held.number),
        bold: kept(&wanted.bold, false, &held.bold),
        italic: kept(&wanted.italic, false, &held.italic),
        underline: kept(&wanted.underline, false, &held.underline),
        strike: kept(&wanted.strike, false, &held.strike),
        size: kept(&wanted.size, false, &held.size),
        color: kept(&wanted.color, false, &held.color),
        font: kept(&wanted.font, false, &held.font),
        fill: kept(&wanted.fill, false, &held.fill),
        align: kept(&wanted.align, false, &held.align),
        wrap: kept(&wanted.wrap, false, &held.wrap),
    }
}

struct Books<'a> {
    own: Book<'a>,
    theirs: Book<'a>,
    /// Sheets by their place in both, with whether they are known to stand.
    stood: HashSet<(usize, usize)>,
}

impl Books<'_> {
    /// The same sheet in both: of this name, and with the same number.
    fn named(&self, name: &str) -> Result<(usize, usize), Refusal> {
        let (Some(own), Some(theirs)) = (self.own.called(name), self.theirs.called(name)) else {
            return moved(SHEET);
        };
        match self.own.ids[own] == self.theirs.ids[theirs] {
            true => Ok((own, theirs)),
            false => moved(SHEET),
        }
    }

    fn sheets(&self, (own, theirs): (usize, usize)) -> (&Sheet, &Sheet) {
        (&self.own.sheets[own], &self.theirs.sheets[theirs])
    }

    /// The same, if its rows and columns are where they were. Many cells ask for it.
    fn stood(&mut self, name: &str) -> Result<(usize, usize), Refusal> {
        let both = self.named(name)?;
        if !self.stood.contains(&both) {
            let (own, theirs) = self.sheets(both);
            if !stands(own, theirs) {
                return moved(SHIFTED);
            }
            self.stood.insert(both);
        }
        Ok(both)
    }

    /// Whether new formulas read the same cells by the same names. Moving with the cells is for
    /// formulas that were there when those moved.
    fn formulas(&mut self, edits: &[Edit]) -> Result<(), Refusal> {
        let all = edits.iter().filter_map(|edit| match edit {
            Edit::Cell(cell) => match &cell.content {
                CellContent::Formula(text) => Some((cell.sheet.as_str(), text.as_str())),
                _ => None,
            },
            _ => None,
        });
        let all: Vec<(&str, &str)> = all.collect();
        if all.is_empty() {
            return Ok(());
        }
        let own = self.own.file.reads(&all)?;
        if own != self.theirs.file.reads(&all)? {
            return moved(READS);
        }
        let sheets = own.into_iter().flatten().flat_map(|reads| reads.sheets);
        let sheets: HashSet<String> = sheets.collect();
        for name in sheets {
            if self.stood(&name).is_err() {
                return moved(READS);
            }
        }
        Ok(())
    }

    fn fit(&mut self, change: &SheetEdit) -> Result<(), Refusal> {
        match change {
            SheetEdit::RemoveRows { sheet, rows } => {
                let both = self.stood(sheet)?;
                let (own, theirs) = self.sheets(both);
                let gone = stretch(rows, digits);
                let inside =
                    |row: u32, _: u32| gone.as_ref().is_some_and(|gone| gone.contains(&row));
                if !alike(own, theirs, inside) {
                    return moved(LOST);
                }
            }
            SheetEdit::RemoveColumns { sheet, columns } => {
                let both = self.stood(sheet)?;
                let (own, theirs) = self.sheets(both);
                let gone = stretch(columns, letters);
                let inside =
                    |_: u32, col: u32| gone.as_ref().is_some_and(|gone| gone.contains(&col));
                if !alike(own, theirs, inside) {
                    return moved(LOST);
                }
            }
            SheetEdit::RemoveSheet { sheet } => {
                let both = self.named(sheet)?;
                let (own, theirs) = self.sheets(both);
                if !alike(own, theirs, |_, _| true) {
                    return moved(LOST);
                }
            }
            SheetEdit::RenameSheet { sheet, .. } => {
                self.named(sheet)?;
            }
            SheetEdit::AddSheet { .. } | SheetEdit::MoveSheet { .. } => {
                let names = |book: &Book| -> Vec<String> {
                    book.sheets.iter().map(|sheet| sheet.name.clone()).collect()
                };
                if self.own.ids != self.theirs.ids || names(&self.own) != names(&self.theirs) {
                    return moved(SHEETS);
                }
            }
            SheetEdit::FormatCells {
                sheet,
                range,
                format,
            } => {
                let (own, theirs) = self.stood(sheet)?;
                let own = self.own.looks(own, range, format)?;
                if own != self.theirs.looks(theirs, range, format)? {
                    return moved(LOOK);
                }
            }
            SheetEdit::SetColumnWidth { sheet, columns, .. } => {
                let (own, theirs) = self.stood(sheet)?;
                let set = stretch(columns, letters).unwrap_or_default();
                let widths = |form: &SheetModel| -> Vec<Option<f64>> {
                    let of = |column: u32| {
                        let mut all = form.columns.iter();
                        let own = all.find(|own| (own.first..=own.last).contains(&column));
                        own.and_then(|own| own.width)
                    };
                    set.clone().map(of).collect()
                };
                if widths(self.own.form(own)?) != widths(self.theirs.form(theirs)?) {
                    return moved(SIZE);
                }
            }
            SheetEdit::SetRowHeight { sheet, rows, .. } => {
                let (own, theirs) = self.stood(sheet)?;
                let set = stretch(rows, digits).unwrap_or_default();
                let heights = |form: &SheetModel| -> Vec<(u32, f64)> {
                    let rows = form.rows.iter().filter(|own| set.contains(&own.row));
                    rows.filter_map(|own| Some((own.row, own.height?)))
                        .collect()
                };
                if heights(self.own.form(own)?) != heights(self.theirs.form(theirs)?) {
                    return moved(SIZE);
                }
            }
            SheetEdit::MergeCells { sheet, range } | SheetEdit::UnmergeCells { sheet, range } => {
                let (own, theirs) = self.stood(sheet)?;
                let set = area(range);
                let merged = |form: &SheetModel| -> Vec<String> {
                    let meets = |a: &Range<u32>, b: &Range<u32>| a.start < b.end && b.start < a.end;
                    let all = form.merged.iter().filter(|own| {
                        let both = area(own).zip(set.as_ref());
                        both.is_none_or(|(own, set)| meets(&own.0, &set.0) && meets(&own.1, &set.1))
                    });
                    let mut all: Vec<String> = all.cloned().collect();
                    all.sort();
                    all
                };
                if merged(self.own.form(own)?) != merged(self.theirs.form(theirs)?) {
                    return moved(MERGED);
                }
            }
            // Nothing is put in place of anything.
            SheetEdit::InsertRows { sheet, .. } | SheetEdit::InsertColumns { sheet, .. } => {
                self.stood(sheet)?;
            }
        }
        Ok(())
    }
}

pub(super) fn fit(own: &[u8], theirs: &[u8], edits: &[Edit]) -> Result<Vec<Edit>, Refusal> {
    let mut books = Books {
        own: Book::read(own)?,
        theirs: Book::read(theirs)?,
        stood: HashSet::new(),
    };
    for edit in edits {
        match edit {
            Edit::Cell(cell) => {
                books.stood(&cell.sheet)?;
            }
            Edit::SheetStructure(change) => books.fit(change)?,
            _ => return moved(SHEET),
        }
    }
    books.formulas(edits)?;
    Ok(edits.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of numbers, one letter for each cell. A blank is an empty one.
    fn sheet(rows: &[&str]) -> Sheet {
        let mut cells = Vec::new();
        for (row, text) in rows.iter().enumerate() {
            for (column, letter) in text.chars().enumerate().filter(|(_, c)| *c != ' ') {
                cells.push(aulora_documents::Cell {
                    address: format!("{}{}", char::from(b'A' + column as u8), row + 1),
                    content: CellContent::Text(letter.to_string()),
                    cached: None,
                    style: 0,
                });
            }
        }
        Sheet {
            name: "Sheet1".into(),
            cells,
        }
    }

    #[test]
    fn rows_stand_only_if_nothing_else_could_have_happened() {
        let stands = |own: &[&str], theirs: &[&str]| stands(&sheet(own), &sheet(theirs));
        // Another value, and a new row at the end.
        assert!(stands(&["ax", "bx", "cx"], &["ax", "by", "cx", "dx"]));
        // A row in front, and one taken away.
        assert!(!stands(&["ax", "bx"], &["", "ax", "bx"]));
        assert!(!stands(&["ax", "bx", "cx"], &["ax", "cx"]));
        // Rows that are alike: another one is between them or behind them.
        assert!(!stands(&["ax", "xx", "xx"], &["ax", "xx", "xx", "xx"]));
        assert!(stands(&["ax", "xx", "xx"], &["ax", "xx", "xy"]));
        // The last row moved down, and got another value too.
        assert!(!stands(&["ax", "by"], &["ax", "", "bz"]));
        // All rows are other ones, at the same places.
        assert!(stands(&["ab"], &["ac"]));
        assert!(stands(&[], &["ab"]));
    }
}
