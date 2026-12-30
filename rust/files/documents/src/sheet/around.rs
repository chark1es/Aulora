//! What counts for a workbook's cells besides what they hold. Two versions can have the same
//! contents, and a formula gives something else in each: a row is hidden, or the file counts with
//! numbers as they are shown. And a cell that isn't there has the look of its row or its column.

use super::{
    address,
    book::{self, Book},
    calc::from_1904,
    edit::{inherited, row_style},
    grid::Kind,
};
use crate::{
    Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};

/// Everything that changes what a formula gives, besides contents, names and tables. **Compare it
/// before a formula is taken for the same in two versions.**
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conditions {
    /// How the whole file calculates, such as from which year it counts its days.
    pub file: Vec<String>,
    /// Whether it calculates with numbers as they are. Otherwise the format of each cell counts.
    pub is_exact: bool,
    /// For each sheet in order: the rows that are hidden, which `SUBTOTAL` can leave out, its filters,
    /// and the formulas that fill an area. The same words give something else in one of those.
    pub sheets: Vec<Vec<String>>,
}

fn is_on(xml: &Xml, node: usize, name: &str) -> bool {
    matches!(xml.attribute(node, name), Some("1" | "true"))
}

/// The markup of a sheet's filter, or of a table's.
fn filter(xml: &Xml) -> Option<String> {
    let node = xml.child(0, Ns::Sheet, "autoFilter")?;
    Some(xml.source[xml.nodes[node].span.clone()].to_owned())
}

pub(crate) fn conditions(parts: &Parts, main: usize) -> Result<Conditions, Refusal> {
    let book = Book::load(parts, main)?;
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let mut file = vec![format!("from 1904: {}", from_1904(parts, main)?)];
    let mut is_exact = true;
    for node in xml.descendants(0) {
        if !xml.is(node, Ns::Sheet, "calcPr") {
            continue;
        }
        for name in ["iterate", "iterateCount", "iterateDelta"] {
            if let Some(value) = xml.attribute(node, name) {
                file.push(format!("{name}={value}"));
            }
        }
        is_exact &= !matches!(xml.attribute(node, "fullPrecision"), Some("0" | "false"));
    }
    let mut sheets = Vec::new();
    for (sheet, grid) in book.sheets.iter().zip(&book::grids(parts, &book)?) {
        let mut own = Vec::new();
        if let (Some((part, _)), Some((xml, grid))) = (&sheet.part, grid) {
            let child = |name| xml.child(0, Ns::Sheet, name);
            // Formulas are read as an older program did.
            if child("sheetPr").is_some_and(|n| is_on(xml, n, "transitionEvaluation")) {
                file.push(format!("{} as before", sheet.name));
            }
            // Those that differ from what the sheet says of all others.
            let usual = child("sheetFormatPr").is_some_and(|n| is_on(xml, n, "zeroHeight"));
            own.push(format!("hidden: {usual}"));
            let mut runs: Vec<(u32, u32)> = Vec::new();
            for row in &grid.rows {
                let height = xml.attribute(row.node, "ht");
                let height = height.and_then(|height| height.parse::<f64>().ok());
                let is_hidden =
                    is_on(xml, row.node, "hidden") || height.is_some_and(|height| height <= 0.0);
                if is_hidden == usual {
                    continue;
                }
                match runs.last_mut().filter(|run| run.1 + 1 == row.number) {
                    Some(run) => run.1 = row.number,
                    None => runs.push((row.number, row.number)),
                }
            }
            own.extend(
                runs.iter()
                    .map(|(first, last)| format!("rows {first}:{last}")),
            );
            own.extend(filter(xml));
            for link in parts.links(&parts.name(*part))? {
                if link.kind == "table"
                    && let Some(table) = link.target.as_deref().and_then(|t| parts.find(t))
                {
                    own.extend(filter(&Xml::parse(&parts.text(table)?, parts)?));
                }
            }
            for cell in &grid.cells {
                if let Some(formula) = &cell.formula
                    && matches!(formula.kind, Kind::Array(_) | Kind::Table(_))
                {
                    let name = address::name(cell.row, cell.col);
                    own.push(format!("{name} {:?} {}", formula.kind, formula.spills));
                }
            }
        }
        sheets.push(own);
    }
    Ok(Conditions {
        file,
        is_exact,
        sheets,
    })
}

/// The formats that rows and columns of a sheet give to cells that aren't there. A new cell gets
/// that of its row, or else of its column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inherited {
    /// A row and its style, in order.
    pub rows: Vec<(u32, u32)>,
    /// The first and the last column, and their style.
    pub columns: Vec<(u32, u32, u32)>,
    /// Cells without any format of their own, which an outline leaves out, in order.
    bare: Vec<(u32, u32)>,
}

impl Inherited {
    /// The style of a cell that the outline doesn't have.
    pub fn style(&self, row: u32, column: u32) -> u32 {
        if self.bare.binary_search(&(row, column)).is_ok() {
            return 0;
        }
        if let Ok(found) = self.rows.binary_search_by_key(&row, |own| own.0) {
            return self.rows[found].1;
        }
        let mut columns = self.columns.iter();
        let own = columns.find(|(first, last, _)| (*first..=*last).contains(&column));
        own.map_or(0, |own| own.2)
    }

    /// Their rows and columns.
    pub fn bare(&self) -> &[(u32, u32)] {
        &self.bare
    }

    /// The same by their addresses.
    pub fn bare_names(&self) -> impl Iterator<Item = String> {
        self.bare.iter().map(|(row, col)| address::name(*row, *col))
    }
}

/// For each sheet in order.
pub(crate) fn inherited_styles(parts: &Parts, main: usize) -> Result<Vec<Inherited>, Refusal> {
    let book = Book::load(parts, main)?;
    // Most workbooks have no such row and no such column, and reading all cells takes a while.
    let says = |text: &str| text.contains("customFormat") || text.contains("style");
    let mut texts = book.sheets.iter().filter_map(|sheet| sheet.part.as_ref());
    if !texts.any(|(_, text)| says(text)) {
        return Ok(vec![Inherited::default(); book.sheets.len()]);
    }
    let mut all = Vec::new();
    for grid in &book::grids(parts, &book)? {
        let Some((xml, grid)) = grid else {
            all.push(Inherited::default());
            continue;
        };
        let rows = grid.rows.iter();
        let rows = rows.filter_map(|row| Some((row.number, row_style(xml, row.node)?)));
        let mut own = Inherited {
            rows: rows.collect(),
            columns: grid.columns.clone(),
            bare: Vec::new(),
        };
        let is_plain = own.rows.iter().all(|row| row.1 == 0);
        if is_plain && own.columns.iter().all(|column| column.2 == 0) {
            all.push(Inherited::default());
            continue;
        }
        let bare = grid.cells.iter().filter(|cell| {
            let is_empty = cell.formula.is_none() && cell.value.is_none();
            is_empty && cell.style == 0 && inherited(xml, grid, cell.row, cell.col) != 0
        });
        own.bare = bare.map(|cell| (cell.row, cell.col)).collect();
        all.push(own);
    }
    Ok(all)
}
