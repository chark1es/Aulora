//! Excel workbooks: the cells as an outline, and setting one or more of them.

mod address;
mod around;
mod book;
mod calc;
mod depend;
mod edit;
mod form;
mod formula;
mod functions;
mod graph;
mod grid;
mod lexer;
mod parted;
mod reads;
mod reference;
mod resolve;
mod structured;
mod syntax;
mod value;
mod write;

pub use around::{Conditions, Inherited};
pub(crate) use around::{conditions, inherited_styles};
pub(crate) use book::ids;
pub(crate) use calc::calculate;
pub use calc::{Calculated, Outcome, Scope};
pub(crate) use edit::plan;
pub use form::{BookModel, CellFormat, ColumnModel, Horizontal, RowModel, SheetEdit, SheetModel};
pub(crate) use form::{Shape, loses, plan as reshape, read};
pub(crate) use parted::dressed;
pub use reads::Reads;
pub(crate) use reads::{defined, reads};

/// The largest and smallest sizes of number Excel holds, other than nought.
const LARGEST: f64 = 9.999_999_999_999_99e307;
const SMALLEST: f64 = f64::MIN_POSITIVE;

use crate::{Outline, Refusal, parts::Parts, xml::Xml};
use grid::{Grid, Kind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Whether text holds `_xHHHH_`, which Excel may read as one character.
fn coded(text: &str) -> bool {
    text.as_bytes().windows(7).any(starts_code)
}

/// Whether these bytes begin such a sequence.
fn starts_code(bytes: &[u8]) -> bool {
    bytes.len() >= 7
        && bytes.starts_with(b"_x")
        && bytes[2..6].iter().all(u8::is_ascii_hexdigit)
        && bytes[6] == b'_'
}

/// What a cell is set to, or was seen to hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CellContent {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// Without the leading `=`.
    Formula(String),
    /// A formula this editor can't state: a shared formula it can't work out
    /// for this cell, a data table's, or one with no text. Such a cell can't be
    /// edited.
    Unreadable,
    /// Such as `#N/A`. It can be seen and replaced, not written.
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cell {
    pub address: String,
    pub content: CellContent,
    /// The stored result of a formula; None once it no longer holds.
    pub cached: Option<CellContent>,
    /// The index of the cell's format.
    pub style: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sheet {
    pub name: String,
    /// In row and column order; blank cells without a format are left out.
    pub cells: Vec<Cell>,
}

impl Sheet {
    fn content(&self, row: u32, col: u32) -> CellContent {
        let at = |c: &Cell| address::parse(&c.address);
        let found = self.cells.binary_search_by_key(&Some((row, col)), at);
        found.map_or(CellContent::Empty, |i| self.cells[i].content.clone())
    }
}

/// Set one cell of the sheet named, which held `seen`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellEdit {
    pub sheet: String,
    /// Such as `B7`.
    pub cell: String,
    pub seen: CellContent,
    pub content: CellContent,
}

/// For each cell filled by an array or data table formula, the cell holding it.
pub(crate) fn filled(grid: &Grid) -> Result<BTreeMap<usize, usize>, Refusal> {
    let mut found = BTreeMap::new();
    let mut left = 4 * grid.cells.len() + 1000;
    for (owner, cell) in grid.cells.iter().enumerate() {
        let Some(Kind::Array(area) | Kind::Table(area)) = cell.formula.as_ref().map(|f| f.kind)
        else {
            continue;
        };
        let first = grid
            .cells
            .partition_point(|c| (c.row, c.col) < (area.top, area.left));
        for (i, other) in grid.cells.iter().enumerate().skip(first) {
            if other.row > area.bottom {
                break;
            }
            left = left
                .checked_sub(1)
                .ok_or(Refusal("the sheet's array formulas overlap too much"))?;
            if area.holds(other.row, other.col) {
                found.insert(i, owner);
            }
        }
    }
    Ok(found)
}

/// One cell as the outline shows it.
fn shown(grid: &Grid, index: usize, filled: &BTreeMap<usize, usize>) -> Cell {
    let cell = &grid.cells[index];
    let (content, cached) = match &cell.formula {
        Some(formula) => {
            let text = formula.text.clone();
            let text = text.map_or(CellContent::Unreadable, CellContent::Formula);
            (text, cell.value.clone())
        }
        None if filled.contains_key(&index) => (CellContent::Empty, cell.value.clone()),
        None => (cell.value.clone().unwrap_or(CellContent::Empty), None),
    };
    Cell {
        address: address::name(cell.row, cell.col),
        content,
        cached,
        style: cell.style,
    }
}

pub(crate) fn listed(cell: &Cell) -> bool {
    cell.content != CellContent::Empty || cell.cached.is_some() || cell.style != 0
}

pub(crate) fn describe(
    book: &book::Book,
    grids: &[Option<(Xml, Grid)>],
) -> Result<Vec<Sheet>, Refusal> {
    let mut sheets = Vec::new();
    for (source, found) in book.sheets.iter().zip(grids) {
        let mut cells = Vec::new();
        if let Some((_, grid)) = found {
            let filled = filled(grid)?;
            cells = (0..grid.cells.len())
                .map(|i| shown(grid, i, &filled))
                .filter(listed)
                .collect();
        }
        let name = source.name.clone();
        sheets.push(Sheet { name, cells });
    }
    Ok(sheets)
}

pub(crate) fn outline(parts: &Parts, main: usize) -> Result<Outline, Refusal> {
    let book = book::Book::load(parts, main)?;
    let grids = book::grids(parts, &book)?;
    Ok(Outline::Sheets(describe(&book, &grids)?))
}
