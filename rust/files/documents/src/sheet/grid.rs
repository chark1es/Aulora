//! A worksheet's cells as its XML holds them: where each stands in the part,
//! and what it says.

use super::{
    CellContent,
    address::{self, Rect},
    formula,
};
use crate::{
    Refusal,
    xml::{Ns, Xml},
};
use std::collections::{HashMap, HashSet};

pub(crate) const ORDER: Refusal = Refusal("the sheet's cells are out of order");
const FOREIGN: Refusal = Refusal("the sheet holds content this editor can't follow");

/// What a formula's `<f>` says beyond its text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Plain,
    /// Holds the text its group shares.
    Master,
    Shared,
    /// Fills a range: an array or a spilled formula.
    Array(Rect),
    Table(Rect),
}

#[derive(Debug)]
pub(crate) struct Formula {
    pub kind: Kind,
    /// As this cell means it; None if that couldn't be worked out.
    pub text: Option<String>,
    /// A dynamic array, whose range may be another size next time.
    pub spills: bool,
}

#[derive(Debug)]
pub(crate) struct Cell {
    pub row: u32,
    pub col: u32,
    pub node: usize,
    pub style: u32,
    pub formula: Option<Formula>,
    /// The constant, or the formula's stored result.
    pub value: Option<CellContent>,
    /// Whether the cell states its address; an unstated one is by position.
    pub named: bool,
}

#[derive(Debug)]
pub(crate) struct Row {
    pub number: u32,
    pub node: usize,
    pub named: bool,
    /// Indexes into the grid's cells.
    pub cells: std::ops::Range<usize>,
}

pub(crate) struct Grid {
    pub data: usize,
    /// Whether any reading of the sheet protects it.
    pub protected: bool,
    /// The first and last column of each column format, and its style.
    pub columns: Vec<(u32, u32, u32)>,
    /// Column formats stand among alternatives, so a new cell's can't be told.
    pub columns_doubtful: bool,
    pub rows: Vec<Row>,
    /// In row and column order.
    pub cells: Vec<Cell>,
    pub merges: Vec<Rect>,
}

impl Grid {
    pub fn find(&self, row: u32, col: u32) -> Option<usize> {
        let found = self
            .cells
            .binary_search_by_key(&(row, col), |c| (c.row, c.col));
        found.ok()
    }
}

/// Text as SpreadsheetML stores it, where `_xHHHH_` stands for a character.
pub(crate) fn unescape(text: &str) -> String {
    let mut made = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let code = rest
            .get(at + 2..at + 6)
            .filter(|_| rest[at..].get(6..7) == Some("_"));
        let code = code.filter(|c| c.bytes().all(|b| b.is_ascii_hexdigit()));
        let found = code.and_then(|c| char::from_u32(u32::from_str_radix(c, 16).ok()?));
        made.push_str(&rest[..at]);
        match found {
            Some(c) => {
                made.push(c);
                rest = &rest[at + 7..];
            }
            None => {
                made.push('_');
                rest = &rest[at + 1..];
            }
        }
    }
    made.push_str(rest);
    made
}

/// The text of a string item: its runs joined, phonetic hints left out.
pub(crate) fn string_item(xml: &Xml, node: usize) -> String {
    let mut made = String::new();
    for child in xml.children(node) {
        if xml.is(child, Ns::Sheet, "t") {
            made.push_str(&xml.nodes[child].text);
        } else if xml.is(child, Ns::Sheet, "r")
            && let Some(text) = xml.child(child, Ns::Sheet, "t")
        {
            made.push_str(&xml.nodes[text].text);
        }
    }
    unescape(&made)
}

const HUGE: Refusal = Refusal("the sheet's text is too large to edit");

/// What the workbook gives each of its sheets.
pub(crate) struct Given<'a> {
    pub strings: &'a [String],
    /// Defined names, in lower case.
    pub names: HashSet<String>,
}

struct Reading<'a, 'x> {
    xml: &'a Xml<'x>,
    given: &'a Given<'a>,
    /// Bytes of text still to be given to cells: one long shared string or
    /// formula in a million cells would otherwise be copied a million times.
    left: &'a mut u64,
    grid: Grid,
    /// Each shared formula's master: its text and cell.
    masters: HashMap<String, (String, u32, u32)>,
}

impl Reading<'_, '_> {
    fn value(&self, cell: usize) -> Option<CellContent> {
        let kind = self.xml.attribute(cell, "t").unwrap_or("n");
        if kind == "inlineStr" {
            let item = self.xml.child(cell, Ns::Sheet, "is")?;
            return Some(CellContent::Text(string_item(self.xml, item)));
        }
        let value = self.xml.child(cell, Ns::Sheet, "v")?;
        let value = self.xml.nodes[value].text.as_str();
        Some(match kind {
            "s" => {
                let index = value.trim().parse::<usize>().ok();
                let found = index.and_then(|i| self.given.strings.get(i));
                CellContent::Text(found.cloned().unwrap_or_default())
            }
            "b" => CellContent::Bool(value.trim() == "1" || value.trim() == "true"),
            "e" => CellContent::Error(value.to_owned()),
            "str" | "d" => CellContent::Text(unescape(value)),
            _ => match value.trim().parse::<f64>() {
                Ok(number) if number.is_finite() => CellContent::Number(number),
                _ => CellContent::Text(value.to_owned()),
            },
        })
    }

    fn formula(&mut self, node: usize, row: u32, col: u32) -> Formula {
        let text = self.xml.nodes[node].text.clone();
        let range = self.xml.attribute(node, "ref").and_then(Rect::parse);
        let index = self
            .xml
            .attribute(node, "si")
            .unwrap_or_default()
            .to_owned();
        // An element with no text states no formula.
        let stated = !text.trim().is_empty();
        let (kind, text) = match self.xml.attribute(node, "t") {
            Some("array") => (
                Kind::Array(range.unwrap_or(Rect::cell(row, col))),
                stated.then_some(text),
            ),
            Some("dataTable") => (Kind::Table(range.unwrap_or(Rect::cell(row, col))), None),
            Some("shared") if stated => {
                self.masters.insert(index, (text.clone(), row, col));
                (Kind::Master, Some(text))
            }
            Some("shared") => {
                // Excel's own limit; a longer master isn't translated.
                let master = self.masters.get(&index).filter(|m| m.0.len() <= 8192);
                // Each translation reads the master through, whether or not
                // it succeeds, so that is what it costs.
                let master = master.filter(|m| {
                    let left = self.left.checked_sub(m.0.len() as u64);
                    left.inspect(|&left| *self.left = left).is_some()
                });
                let text = master.and_then(|(text, r, c)| {
                    let down = i64::from(row) - i64::from(*r);
                    let across = i64::from(col) - i64::from(*c);
                    let defined = |name: &str| self.given.names.contains(&name.to_lowercase());
                    formula::translate(text, down, across, &defined)
                });
                (Kind::Shared, text)
            }
            _ => (Kind::Plain, stated.then_some(text)),
        };
        Formula {
            kind,
            text,
            spills: false,
        }
    }

    fn cell(&mut self, node: usize, row: u32, after: u32) -> Result<u32, Refusal> {
        let stated = self.xml.attribute(node, "r");
        let col = match stated {
            Some(name) => {
                let found = address::parse(name).filter(|at| at.0 == row);
                found.ok_or(ORDER)?.1
            }
            None => after + 1,
        };
        if col <= after || col > address::MAX_COL {
            return Err(ORDER);
        }
        // Alternatives could hide the formula or the value.
        if self.xml.uncertain(node) {
            return Err(FOREIGN);
        }
        let named = stated.is_some();
        let style = self.xml.attribute(node, "s").and_then(|s| s.parse().ok());
        let formula = self.xml.child(node, Ns::Sheet, "f");
        let value = self.value(node);
        // A dynamic array, or one that says it is blocked whether it is marked
        // as dynamic or not.
        let blocked = matches!(&value, Some(CellContent::Error(e)) if e == "#SPILL!");
        let spills = blocked || self.xml.attribute(node, "cm").is_some();
        let formula = formula.map(|f| {
            let formula = self.formula(f, row, col);
            let spills = spills && matches!(formula.kind, Kind::Array(_));
            Formula { spills, ..formula }
        });
        let text = match &value {
            Some(CellContent::Text(text)) => text.len(),
            _ => 0,
        };
        let formula_text = formula.as_ref().and_then(|f| f.text.as_ref());
        let spent = (text + formula_text.map_or(0, String::len)) as u64;
        *self.left = self.left.checked_sub(spent).ok_or(HUGE)?;
        self.grid.cells.push(Cell {
            row,
            col,
            node,
            style: style.unwrap_or(0),
            formula,
            value,
            named,
        });
        Ok(col)
    }

    fn row(&mut self, node: usize, after: u32) -> Result<u32, Refusal> {
        if !self.xml.is(node, Ns::Sheet, "row") {
            return Err(FOREIGN);
        }
        let stated = self.xml.attribute(node, "r");
        let number = match stated {
            Some(text) => address::row(text).ok_or(ORDER)?,
            None => after + 1,
        };
        if number <= after || number > address::MAX_ROW {
            return Err(ORDER);
        }
        let first = self.grid.cells.len();
        let mut col = 0;
        for child in self.xml.children(node) {
            if self.xml.is(child, Ns::Sheet, "c") {
                col = self.cell(child, number, col)?;
            } else if !self.xml.is(child, Ns::Sheet, "extLst") {
                return Err(FOREIGN);
            }
        }
        self.grid.rows.push(Row {
            number,
            node,
            named: stated.is_some(),
            cells: first..self.grid.cells.len(),
        });
        Ok(number)
    }
}

pub(crate) fn read(xml: &Xml, given: &Given, left: &mut u64) -> Result<Grid, Refusal> {
    let data = xml.child(0, Ns::Sheet, "sheetData");
    let data = data.filter(|_| xml.is(0, Ns::Sheet, "worksheet"));
    let data = data.ok_or(Refusal("a worksheet is unreadable"))?;
    // Merges and protection count wherever they stand, among alternatives too.
    let anywhere = |name: &'static str| {
        let found = xml.descendants(0);
        found.filter(move |&n| xml.is(n, Ns::Sheet, name))
    };
    let merges = anywhere("mergeCell");
    let merges = merges.filter_map(|m| xml.attribute(m, "ref").and_then(Rect::parse));
    let protected = anywhere("sheetProtection")
        .any(|p| matches!(xml.attribute(p, "sheet"), Some("1" | "true")));
    // Read once here: a search of the sheet for each new cell is quadratic.
    let columns = anywhere("col").filter_map(|c| {
        let number = |name| xml.attribute(c, name).and_then(|v| v.parse::<u32>().ok());
        Some((number("min")?, number("max")?, number("style").unwrap_or(0)))
    });
    let mut reading = Reading {
        xml,
        given,
        left,
        grid: Grid {
            data,
            protected,
            columns: columns.collect(),
            columns_doubtful: xml.hides(0, Ns::Sheet, "col"),
            rows: Vec::new(),
            cells: Vec::new(),
            merges: merges.collect(),
        },
        masters: HashMap::new(),
    };
    let mut number = 0;
    for row in xml.children(data) {
        number = reading.row(row, number)?;
    }
    Ok(reading.grid)
}
