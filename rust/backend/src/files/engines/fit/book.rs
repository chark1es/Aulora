//! Workbooks. Their rows and columns have no names, so what they hold has to show that they are
//! where they were.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, Names, in_place, kept, moved, open};
use aulora_documents::{
    BookModel, CellContent, CellEdit, CellFormat, Document, Edit, Format as Office, Outline, Sheet,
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
const NUMBER: &str =
    "that cell shows numbers in another way now, so this one would mean something else";
/// A cell without a format of numbers.
const PLAIN: &str = "General";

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

const DAYS: &str = "the file counts its days from another year now, so a date would be another one";
/// What any formula counts as where rows are compared.
const FORMULA: &str = "=";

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
            CellContent::Formula(_) | CellContent::Unreadable => FORMULA.to_owned(),
            other => format!("{other:?}"),
        };
        let (line, across) = if rows { (row, column) } else { (column, row) };
        found.entry(line).or_default().push((across, holds));
    }
    found
}

/// Whether every row and column is certainly where it was, and it is the sheet that it was:
/// other programs give the number of a removed one to the next.
///
/// If others hold something than before, only the last one shows that none came in between. Any
/// formula looks like any other, and one that was filled down reads the same in the next row. So the
/// last one has to be the very same, and hold something besides formulas.
fn stands(own: &Sheet, theirs: &Sheet) -> bool {
    let still = |rows: bool| {
        let (old, new) = (lines(own, rows), lines(theirs, rows));
        let is_told = |(at, line): (&u32, &Line)| {
            let is_in = |row: u32, column: u32| *at == if rows { row } else { column };
            line.iter().any(|(_, holds)| holds != FORMULA) && alike(own, theirs, is_in)
        };
        in_place(&old, &new)
            && (old.keys().eq(new.keys()) || old.last_key_value().is_none_or(is_told))
    };
    still(true) && still(false) && is_same(own, theirs)
}

/// Whether a sheet that held something still holds any of it.
fn is_same(own: &Sheet, theirs: &Sheet) -> bool {
    let held = |sheet: &Sheet| -> HashSet<String> {
        let cells = sheet.cells.iter();
        let cells = cells.filter(|cell| cell.content != CellContent::Empty);
        cells
            .map(|cell| format!("{} {:?}", cell.address, cell.content))
            .collect()
    };
    let (own, theirs) = (held(own), held(theirs));
    own.is_empty() || !own.is_disjoint(&theirs)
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
    /// Its looks, read if they are asked for.
    model: OnceCell<BookModel>,
    /// The looks inside of texts, for each sheet by the address.
    dressed: OnceCell<Vec<HashMap<String, String>>>,
}

impl<'a> Book<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, Refusal> {
        let file = open(Office::Xlsx, bytes)?;
        let Outline::Sheets(sheets) = file.outline()? else {
            return moved(SHEET);
        };
        Ok(Self {
            file,
            sheets,
            model: OnceCell::new(),
            dressed: OnceCell::new(),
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

    /// How a cell shows numbers. None for a cell or a sheet that isn't there, or for a format
    /// that only the system could tell.
    fn number(&self, cell: &CellEdit) -> Result<Option<&str>, Refusal> {
        let Some(sheet) = self.called(&cell.sheet) else {
            return Ok(None);
        };
        let wanted = address(&cell.cell.to_uppercase().replace('$', ""));
        let mut cells = self.sheets[sheet].cells.iter();
        let found = cells.find(|own| address(&own.address) == wanted);
        let style = found.map_or(0, |own| own.style as usize);
        let format = self.model()?.formats.get(style);
        Ok(format.and_then(|format| format.number.as_deref()))
    }

    /// How the text in a cell says that it looks, such as with one bold word.
    fn dress(&self, cell: &CellEdit) -> Result<Option<&str>, Refusal> {
        if self.dressed.get().is_none() {
            let _ = self.dressed.set(self.file.dressed()?);
        }
        let sheet = self.called(&cell.sheet);
        let own = sheet.and_then(|sheet| self.dressed.get()?.get(sheet));
        let address = cell.cell.to_uppercase().replace('$', "");
        Ok(own.and_then(|own| own.get(&address)).map(String::as_str))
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
    names: &'a mut Names,
    /// Sheets by their place in both, with whether they are known to stand.
    stood: HashSet<(usize, usize)>,
}

impl Books<'_> {
    /// The same sheet in both: of this name, and known by the same.
    fn named(&self, name: &str) -> Result<(usize, usize), Refusal> {
        let (Some(own), Some(theirs)) = (self.own.called(name), self.theirs.called(name)) else {
            return moved(SHEET);
        };
        match self.names.place(own) == Some(theirs) {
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
                let both = self.named(sheet)?;
                let (own, theirs) = self.sheets(both);
                if !is_same(own, theirs) {
                    return moved(SHEET);
                }
            }
            SheetEdit::AddSheet { .. } | SheetEdit::MoveSheet { .. } => {
                let names = |book: &Book| -> Vec<String> {
                    book.sheets.iter().map(|sheet| sheet.name.clone()).collect()
                };
                if !self.names.agree() || names(&self.own) != names(&self.theirs) {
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

/// The sheets after the edit is made to both.
fn follow(names: &mut Names, own: &Book, theirs: &Book, edit: &SheetEdit) {
    match edit {
        SheetEdit::AddSheet { at, .. } => names.add(*at, *at),
        SheetEdit::RemoveSheet { sheet } => {
            if let Some((own, theirs)) = own.called(sheet).zip(theirs.called(sheet)) {
                names.remove(own, theirs);
            }
        }
        SheetEdit::MoveSheet { sheet, to } => {
            if let Some(from) = own.called(sheet).zip(theirs.called(sheet)) {
                names.shift(from, (*to, *to));
            }
        }
        _ => {}
    }
}

pub(super) fn fit(
    names: &mut Names,
    own: &[u8],
    theirs: &[u8],
    edits: &[Edit],
    read: &[Option<String>],
) -> Result<Vec<Edit>, Refusal> {
    let mut books = Books {
        own: Book::read(own)?,
        theirs: Book::read(theirs)?,
        names,
        stood: HashSet::new(),
    };
    if (books.own.sheets.len(), books.theirs.sheets.len()) != books.names.count() {
        return moved(SHEETS);
    }
    for (at, edit) in edits.iter().enumerate() {
        match edit {
            Edit::Cell(cell) => {
                books.stood(&cell.sheet)?;
                // A new text has one look. Whoever made it hasn't seen another.
                let is_text = matches!(cell.seen, CellContent::Text(_));
                if is_text && books.own.dress(cell)? != books.theirs.dress(cell)? {
                    return moved(LOOK);
                }
                // What a number means depends on how the cell shows it, whether the app says so or
                // not.
                let counts = matches!(cell.content, CellContent::Number(_))
                    || read.get(at).is_some_and(Option::is_some);
                if counts && books.own.number(cell)? != books.theirs.number(cell)? {
                    return moved(NUMBER);
                }
                // A day is a number, too, and nobody says which of them is one.
                if counts && books.own.model()?.from_1904 != books.theirs.model()?.from_1904 {
                    return moved(DAYS);
                }
            }
            Edit::SheetStructure(change) => books.fit(change)?,
            _ => return moved(SHEET),
        }
    }
    books.formulas(edits)?;
    let Books {
        own, theirs, names, ..
    } = books;
    for edit in edits {
        if let Edit::SheetStructure(change) = edit {
            follow(names, &own, &theirs, change);
        }
    }
    Ok(edits.to_vec())
}

/// Whether each cell still shows numbers in the way that a typed one was read with. `read` has
/// that for each edit, or nothing where it makes no difference.
pub(in crate::files::engines) fn numbered(
    file: &[u8],
    edits: &[Edit],
    read: &[Option<String>],
) -> Result<(), Refusal> {
    if read.iter().all(Option::is_none) {
        return Ok(());
    }
    let book = Book::read(file)?;
    for (edit, wanted) in edits.iter().zip(read) {
        if let (Edit::Cell(cell), Some(wanted)) = (edit, wanted)
            && book.number(cell)?.unwrap_or(PLAIN) != wanted
        {
            return moved(NUMBER);
        }
    }
    Ok(())
}

/// The sheet that a change names, if it changes anything in it.
fn sheet_of(edit: &Edit) -> Option<&str> {
    match edit {
        Edit::Cell(cell) => Some(&cell.sheet),
        Edit::SheetStructure(change) => match change {
            SheetEdit::FormatCells { sheet, .. }
            | SheetEdit::SetColumnWidth { sheet, .. }
            | SheetEdit::SetRowHeight { sheet, .. }
            | SheetEdit::InsertRows { sheet, .. }
            | SheetEdit::RemoveRows { sheet, .. }
            | SheetEdit::InsertColumns { sheet, .. }
            | SheetEdit::RemoveColumns { sheet, .. }
            | SheetEdit::MergeCells { sheet, .. }
            | SheetEdit::UnmergeCells { sheet, .. }
            | SheetEdit::RenameSheet { sheet, .. }
            | SheetEdit::MoveSheet { sheet, .. }
            | SheetEdit::RemoveSheet { sheet } => Some(sheet),
            SheetEdit::AddSheet { .. } => None,
        },
        _ => None,
    }
}

/// Whether one version may be made of both: `side` with changes that take over what `other` has.
/// Each cell was compared with the one of the same name, and a formula reads others. So the
/// sheets have to have the same rows and columns, and every formula that comes along, or that
/// stays and reads what is changed, has to read the same in both.
pub(in crate::files::engines) fn mixed(
    side: &[u8],
    other: &[u8],
    edits: &[Edit],
) -> Result<(), Refusal> {
    let ids = |bytes: &[u8]| Ok::<_, Refusal>(open(Office::Xlsx, bytes)?.ids()?);
    let mut names = Names::new(&ids(side)?, &ids(other)?);
    let mut books = Books {
        own: Book::read(side)?,
        theirs: Book::read(other)?,
        names: &mut names,
        stood: HashSet::new(),
    };
    let refuse = |why: String| Err(Refusal::Moved(why.into()));
    let touched: HashSet<&str> = edits.iter().filter_map(sheet_of).collect();
    for sheet in &touched {
        let both = books.own.called(sheet).is_some() && books.theirs.called(sheet).is_some();
        if both && books.stood(sheet).is_err() {
            return refuse(format!(
                "“{sheet}” has other rows or columns in each version, so take all of it from one"
            ));
        }
    }
    let touched: HashSet<String> = touched.iter().map(|name| name.to_lowercase()).collect();
    // Formulas that come along, and those that stay and aren't in the other version.
    let (mut formulas, mut set) = (Vec::new(), HashSet::new());
    for edit in edits {
        let Edit::Cell(cell) = edit else { continue };
        set.insert((
            cell.sheet.to_lowercase(),
            address(&cell.cell.to_uppercase()),
        ));
        if let CellContent::Formula(text) = &cell.content {
            formulas.push((cell.sheet.clone(), cell.cell.clone(), text.clone(), true));
        }
    }
    for sheet in &books.own.sheets {
        let there = books.theirs.called(&sheet.name);
        let there = there.map(|at| books.theirs.sheets[at].cells.iter());
        let there = there.into_iter().flatten();
        let there: HashMap<&str, &CellContent> = there
            .map(|cell| (cell.address.as_str(), &cell.content))
            .collect();
        for cell in &sheet.cells {
            let CellContent::Formula(text) = &cell.content else {
                continue;
            };
            let place = (sheet.name.to_lowercase(), address(&cell.address));
            if there.get(cell.address.as_str()) != Some(&&cell.content) && !set.contains(&place) {
                formulas.push((
                    sheet.name.clone(),
                    cell.address.clone(),
                    text.clone(),
                    false,
                ));
            }
        }
    }
    let all = formulas.iter();
    let all: Vec<(&str, &str)> = all
        .map(|(sheet, _, text, _)| (sheet.as_str(), text.as_str()))
        .collect();
    let (here, there) = (books.own.file.reads(&all)?, books.theirs.file.reads(&all)?);
    for ((sheet, cell, _, comes), (own, other)) in formulas.iter().zip(here.iter().zip(&there)) {
        let sheets = own.iter().flat_map(|reads| &reads.sheets);
        let sheets: Vec<&String> = sheets.collect();
        // One that stays reads what it always did, unless that is changed.
        let is_reached = sheets
            .iter()
            .any(|name| touched.contains(&name.to_lowercase()));
        if !*comes && !is_reached {
            continue;
        }
        let stands = sheets.iter().all(|name| books.stood(name).is_ok());
        if own.is_none() || own != other || !stands {
            return refuse(format!(
                "the formula in “{sheet}”, {cell} would read other cells than in the version it is from"
            ));
        }
    }
    Ok(())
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
        assert!(!stands(&["ax", "xx", "xx"], &["ax", "xx", "xy"]));
        // The last row moved down, and got another value too.
        assert!(!stands(&["ax", "by"], &["ax", "", "bz"]));
        // The council's: a row in front of two that look alike, and the same with columns.
        assert!(!stands(&["=", "="], &["=n", "=", "="]));
        assert!(!stands(&["=="], &["===", "n"]));
        // Another value in the only row, and something in an empty sheet.
        assert!(stands(&["ab"], &["ac"]));
        assert!(stands(&[], &["ab"]));
        // Nothing is left of what it was, so it can be another sheet.
        assert!(!stands(&["ab"], &["cd"]));
    }
}
