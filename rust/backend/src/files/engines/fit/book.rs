//! Workbooks. Their rows and columns have no names, so what they hold has to show that they are
//! where they were.
use super::super::super::edit::Refusal;
use super::{LOOK, LOST, Names, in_place, kept, moved, open};
use aulora_documents::{
    BookModel, CellContent, CellEdit, CellFormat, Conditions, Document, Dressed, Edit,
    Format as Office, Inherited, Outline, Reads, Sheet, SheetEdit, SheetModel,
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

const SHEET: &str = "somebody renamed or removed that sheet";
const SHEETS: &str = "somebody added, moved or removed sheets";
const SHIFTED: &str = "somebody added or removed rows or columns there";
const READS: &str = "somebody changed cells, names or hidden rows that the formula uses";
const UNTOLD: &str = "somebody changed the file, and nobody can tell all that the formula reads";
const DIFFERS: &str = "reads something that can't be told or isn't the same in both versions";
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
/// Excel has no more columns.
const WIDEST: u32 = 16_384;

/// The cells of one row or column that hold something, in order.
type Line = Vec<(u32, String)>;

/// The rows of a sheet, or its columns, that hold something: which one, and what. A formula counts
/// as it is written, although it changes when what it reads moves elsewhere: better too often no.
fn lines(sheet: &Sheet, rows: bool) -> BTreeMap<u32, Line> {
    let mut found: BTreeMap<u32, Line> = BTreeMap::new();
    for cell in &sheet.cells {
        let Some((row, column)) = address(&cell.address) else {
            continue;
        };
        if cell.content == CellContent::Empty {
            continue;
        }
        let holds = format!("{:?}", cell.content);
        let (line, across) = if rows { (row, column) } else { (column, row) };
        found.entry(line).or_default().push((across, holds));
    }
    found
}

/// Whether what stood only once in a column stands in another row now, or the other way round. Then
/// that row can have moved, whatever else was changed in it.
fn wandered(old: &BTreeMap<u32, Line>, new: &BTreeMap<u32, Line>) -> bool {
    type Once<'a> = HashMap<&'a (u32, String), Option<u32>>;
    fn once(lines: &BTreeMap<u32, Line>) -> Once<'_> {
        let mut found = Once::new();
        for (at, line) in lines {
            for cell in line {
                let known = found.entry(cell);
                known.and_modify(|known| *known = None).or_insert(Some(*at));
            }
        }
        found
    }
    let now = once(new);
    once(old).into_iter().any(|(cell, was)| {
        let is = now.get(cell).copied().flatten();
        was.zip(is).is_some_and(|(was, is)| was != is)
    })
}

/// Whether every row and column is certainly where it was, and it is the sheet that it was:
/// other programs give the number of a removed one to the next.
///
/// If others hold something than before, only the last one shows that none came in between. A formula
/// that was filled down reads the same in the next row, so it has to hold something else, too.
fn stands(own: &Sheet, theirs: &Sheet) -> bool {
    let still = |rows: bool| {
        let (old, new) = (lines(own, rows), lines(theirs, rows));
        let is_formula = |holds: &str| holds.starts_with("Formula(") || holds == "Unreadable";
        let is_told = |(_, line): (&u32, &Line)| line.iter().any(|own| !is_formula(&own.1));
        in_place(&old, &new)
            && !wandered(&old, &new)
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

/// All that a formula can see of a sheet: what each cell holds, and whether one that holds nothing
/// itself is filled by a formula elsewhere.
type Held<'a> = BTreeMap<(u32, u32), (&'a CellContent, bool)>;

fn held(sheet: &Sheet) -> Held<'_> {
    let cells = sheet.cells.iter().filter_map(|cell| {
        let is_empty = cell.content == CellContent::Empty;
        let is_filled = is_empty && cell.cached.is_some();
        let own = (address(&cell.address)?, (&cell.content, is_filled));
        (!is_empty || is_filled).then_some(own)
    });
    cells.collect()
}

/// A formula with its sheet and its place there.
type Written = (String, (u32, u32), String);

fn as_asked(all: &[Written]) -> Vec<(&str, (u32, u32), &str)> {
    let all = all.iter();
    all.map(|(sheet, at, text)| (sheet.as_str(), *at, text.as_str()))
        .collect()
}

/// What an edit puts into cells, by the sheet in small letters and the place.
type Set<'a> = HashMap<(String, Option<(u32, u32)>), &'a CellContent>;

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
    dressed: OnceCell<Vec<Dressed>>,
    /// How cells look that aren't there, for each sheet.
    inherited: OnceCell<Vec<Inherited>>,
    /// What changes the results of formulas besides contents.
    conditions: OnceCell<Conditions>,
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
            inherited: OnceCell::new(),
            conditions: OnceCell::new(),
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

    fn inherited(&self, sheet: usize) -> Result<&Inherited, Refusal> {
        if self.inherited.get().is_none() {
            let _ = self.inherited.set(self.file.inherited()?);
        }
        let own = self.inherited.get().and_then(|all| all.get(sheet));
        own.map_or_else(|| moved(SHEET), Ok)
    }

    fn conditions(&self) -> Result<&Conditions, Refusal> {
        if self.conditions.get().is_none() {
            let _ = self.conditions.set(self.file.conditions()?);
        }
        self.conditions.get().map_or_else(|| moved(SHEET), Ok)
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
        let wanted = placed_at(cell);
        let mut cells = self.sheets[sheet].cells.iter();
        let found = cells.find(|own| address(&own.address) == wanted);
        let style = match (found, wanted) {
            (Some(own), _) => own.style,
            // Whatever is written there gets the look of its row or its column.
            (None, Some((row, column))) => self.inherited(sheet)?.style(row, column),
            (None, None) => return Ok(None),
        };
        let format = self.model()?.formats.get(style as usize);
        Ok(format.and_then(|format| format.number.as_deref()))
    }

    /// How the text in a cell says that it looks, such as with one bold word.
    fn dress(&self, cell: &CellEdit) -> Result<Option<&[(String, String)]>, Refusal> {
        if self.dressed.get().is_none() {
            let _ = self.dressed.set(self.file.dressed()?);
        }
        let sheet = self.called(&cell.sheet);
        let own = sheet.and_then(|sheet| self.dressed.get()?.get(sheet));
        let address = cell.cell.to_uppercase().replace('$', "");
        Ok(own.and_then(|own| own.get(&address)).map(Vec::as_slice))
    }

    /// How the cells of a range look in what `wanted` says, but for those that look as a cell
    /// that nobody has given a look. If whole rows or columns look in some way, all of them count.
    fn looks(&self, sheet: usize, range: &str, wanted: &CellFormat) -> Result<Looks, Refusal> {
        let formats = &self.model()?.formats;
        let look = |style: usize| {
            let held = formats.get(style);
            said(wanted, &held.cloned().unwrap_or_default())
        };
        let (plain, area) = (look(0), area(range));
        let under = self.inherited(sheet)?;
        let is_row = |row: &u32| area.as_ref().is_none_or(|area| area.0.contains(row));
        let is_column = |column: &u32| area.as_ref().is_none_or(|area| area.1.contains(column));
        let own = under.rows.iter().filter(|own| is_row(&own.0));
        let mut rows: BTreeMap<u32, CellFormat> = own
            .map(|(row, style)| (*row, look(*style as usize)))
            .collect();
        let mut columns = BTreeMap::new();
        for (first, last, style) in &under.columns {
            for column in (*first..=(*last).min(WIDEST)).filter(is_column) {
                let own = columns.entry(column);
                own.or_insert_with(|| look(*style as usize));
            }
        }
        if rows
            .values()
            .chain(columns.values())
            .all(|own| *own == plain)
        {
            rows.clear();
            columns.clear();
        }
        let is_lined = !rows.is_empty() || !columns.is_empty();
        let mut cells = BTreeMap::new();
        for (row, column) in under.bare() {
            if is_lined && is_row(row) && is_column(column) {
                cells.insert((*row, *column), plain.clone());
            }
        }
        for cell in &self.sheets[sheet].cells {
            let Some((row, column)) = address(&cell.address) else {
                continue;
            };
            let format = look(cell.style as usize);
            if is_row(&row) && is_column(&column) && (is_lined || format != plain) {
                cells.insert((row, column), format);
            }
        }
        Ok(Looks {
            plain,
            cells,
            rows,
            columns,
        })
    }
}

#[derive(PartialEq)]
struct Looks {
    plain: CellFormat,
    cells: BTreeMap<(u32, u32), CellFormat>,
    rows: BTreeMap<u32, CellFormat>,
    columns: BTreeMap<u32, CellFormat>,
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

fn is_told(reads: &Option<Reads>) -> bool {
    reads.as_ref().is_some_and(|reads| reads.is_told)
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

    /// Whether names and tables stand for the same in both.
    fn same_names(&self) -> Result<bool, Refusal> {
        Ok(self.own.file.defined()? == self.theirs.file.defined()?)
    }

    /// Whether the same formulas give the same on a sheet with the same contents.
    fn same_conditions(&self, (own, theirs): (usize, usize)) -> Result<bool, Refusal> {
        let (here, there) = (self.own.conditions()?, self.theirs.conditions()?);
        Ok(here.sheets.get(own) == there.sheets.get(theirs))
    }

    /// Whether **nothing** that these formulas can read differs, and nothing else that changes their
    /// results: no cell of the sheets that they name, no hidden row, no name and no table, and the same
    /// for each formula on those sheets. `set` is what comes into `own` only.
    ///
    /// Whether a place still holds the row that somebody meant can't be told for certain, and three
    /// cleverer rules have each missed a case. So this only knows the same and not the same.
    fn unchanged(&self, mut open: Vec<Written>, set: &Set<'_>) -> Result<(), Refusal> {
        if open.is_empty() {
            return Ok(());
        }
        let (here, there) = (self.own.conditions()?, self.theirs.conditions()?);
        if !here.is_exact || !there.is_exact {
            return moved(UNTOLD);
        }
        if here.file != there.file {
            return moved(READS);
        }
        let mut known = HashSet::new();
        while !open.is_empty() {
            let all = as_asked(&open);
            let (own, theirs) = (self.own.file.reads(&all)?, self.theirs.file.reads(&all)?);
            if !own.iter().chain(&theirs).all(is_told) {
                return moved(UNTOLD);
            }
            let by_name = own.iter().flatten().any(|reads| reads.by_name);
            if own != theirs || by_name && !self.same_names()? {
                return moved(READS);
            }
            open.clear();
            for name in own.into_iter().flatten().flat_map(|reads| reads.sheets) {
                let small = name.to_lowercase();
                if known.contains(&small) {
                    continue;
                }
                let Ok(both) = self.named(&name) else {
                    return moved(READS);
                };
                if !self.same_conditions(both)? {
                    return moved(READS);
                }
                let (here, there) = self.sheets(both);
                let (mut here, there) = (held(here), held(there));
                for ((_, at), content) in set.iter().filter(|(place, _)| place.0 == small) {
                    let Some(at) = at else { continue };
                    match content {
                        CellContent::Empty => here.remove(at),
                        _ => here.insert(*at, (*content, false)),
                    };
                }
                if here != there {
                    return moved(READS);
                }
                for (at, (content, _)) in &there {
                    match content {
                        CellContent::Unreadable => return moved(UNTOLD),
                        CellContent::Formula(text) => open.push((name.clone(), *at, text.clone())),
                        _ => {}
                    }
                }
                known.insert(small);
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
    books.unchanged(new_formulas(edits), &Set::new())?;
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

/// The formulas that an edit writes, each with its sheet.
fn new_formulas(edits: &[Edit]) -> Vec<Written> {
    let all = edits.iter().filter_map(|edit| match edit {
        Edit::Cell(cell) => match &cell.content {
            CellContent::Formula(text) => {
                let at = placed_at(cell).unwrap_or_default();
                Some((cell.sheet.clone(), at, text.clone()))
            }
            _ => None,
        },
        _ => None,
    });
    all.collect()
}

/// Where a cell is that somebody writes into.
fn placed_at(cell: &CellEdit) -> Option<(u32, u32)> {
    address(&cell.cell.to_uppercase().replace('$', ""))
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
/// Each cell was compared with the one of the same name, and a formula reads others. So
///
/// - the sheets that are changed have to have the same rows and columns,
/// - a formula that comes along finds everything in the new version as it was in `other`,
/// - and one that stays and reads what is changed reads the same places in both, by the same names.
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
    // Then a place in one version is another one in the other.
    let shifts = |edit: &Edit| match edit {
        Edit::SheetStructure(change) => !matches!(
            change,
            SheetEdit::FormatCells { .. }
                | SheetEdit::SetColumnWidth { .. }
                | SheetEdit::SetRowHeight { .. }
                | SheetEdit::MergeCells { .. }
                | SheetEdit::UnmergeCells { .. }
        ),
        _ => false,
    };
    if edits.iter().any(shifts) {
        return moved("rows, columns and sheets can't come or go while one version is made of two");
    }
    if books.own.model()?.from_1904 != books.theirs.model()?.from_1904 {
        return moved("the two versions count their days from different years");
    }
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
    let (mut set, mut comes) = (Set::new(), Vec::new());
    for edit in edits {
        let Edit::Cell(cell) = edit else { continue };
        set.insert((cell.sheet.to_lowercase(), placed_at(cell)), &cell.content);
        if let CellContent::Formula(_) = cell.content {
            comes.push(format!("the formula in “{}”, {}", cell.sheet, cell.cell));
        }
    }
    match books.unchanged(new_formulas(edits), &set) {
        Err(Refusal::Moved(_)) => {
            return refuse(match comes.as_slice() {
                [one] => format!("{one} {DIFFERS}"),
                _ => format!(
                    "one of {} formulas that would come along {DIFFERS}",
                    comes.len()
                ),
            });
        }
        answer => answer?,
    }
    let (mut stays, mut called) = (Vec::new(), Vec::new());
    for sheet in &books.own.sheets {
        for cell in &sheet.cells {
            let text = match &cell.content {
                CellContent::Formula(text) => Some(text),
                CellContent::Unreadable => None,
                _ => continue,
            };
            let place = (sheet.name.to_lowercase(), address(&cell.address));
            if set.contains_key(&place) {
                continue;
            }
            let name = format!("the formula in “{}”, {}", sheet.name, cell.address);
            let Some(text) = text else {
                // It could read anything.
                return refuse(format!("{name} {DIFFERS}"));
            };
            let at = place.1.unwrap_or_default();
            stays.push((sheet.name.clone(), at, text.clone()));
            called.push(name);
        }
    }
    let all = as_asked(&stays);
    let (here, there) = (books.own.file.reads(&all)?, books.theirs.file.reads(&all)?);
    let read = |(own, other): (&Option<Reads>, &Option<Reads>)| -> HashSet<String> {
        let both = own.iter().chain(other).flat_map(|reads| &reads.sheets);
        both.map(|name| name.to_lowercase()).collect()
    };
    let reads: Vec<HashSet<String>> = here.iter().zip(&there).map(read).collect();
    let changed = reached(&stays, &reads, touched);
    let same_names = books.same_names()?;
    let (own, other) = (books.own.conditions()?, books.theirs.conditions()?);
    let same_file = own.file == other.file && own.is_exact && other.is_exact;
    for (at, formula) in called.iter().enumerate() {
        // One that reads nothing of what is changed, through no other either, gives what it gave.
        if reads[at].is_disjoint(&changed) {
            continue;
        }
        let (own, other) = (&here[at], &there[at]);
        let by_name = own.as_ref().is_some_and(|reads| reads.by_name);
        let mut same = same_file && is_told(own) && own == other && (same_names || !by_name);
        for name in &reads[at] {
            same = same
                && match books.stood(name) {
                    Ok(both) => books.same_conditions(both)?,
                    Err(_) => false,
                };
        }
        if !same {
            return refuse(format!("{formula} {DIFFERS}"));
        }
    }
    Ok(())
}

/// The sheets on which anything can come to something else: those that are changed, and each with a
/// formula that reads one of those. `reads` has the sheets for each formula.
fn reached(
    formulas: &[Written],
    reads: &[HashSet<String>],
    changed: HashSet<String>,
) -> HashSet<String> {
    let mut readers: HashMap<&str, HashSet<String>> = HashMap::new();
    for ((on, ..), reads) in formulas.iter().zip(reads) {
        for name in reads {
            let on = on.to_lowercase();
            readers.entry(name).or_default().insert(on);
        }
    }
    let mut open: Vec<String> = changed.iter().cloned().collect();
    let mut found = changed;
    while let Some(name) = open.pop() {
        for on in readers.get(name.as_str()).into_iter().flatten() {
            if found.insert(on.clone()) {
                open.push(on.clone());
            }
        }
    }
    found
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
