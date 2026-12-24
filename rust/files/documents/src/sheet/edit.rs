//! Setting cells: what is refused, what changes, and what goes stale with it.

use super::{
    Cell, CellContent, CellEdit, LARGEST, SMALLEST, Sheet,
    address::{self, Rect},
    book::{self, Around, Book},
    depend::{self, Set, Stale, Workbook},
    describe, formula,
    graph::Point,
    grid::{Grid, Kind},
    listed, reference,
    resolve::Resolver,
    syntax,
    write::{self, Added, New},
};
use crate::{
    Edit, Outline, Plan, Refusal,
    parts::Parts,
    xml::{Ns, Splices, Xml, writable},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_TEXT: usize = 32_767;
const MAX_FORMULA: usize = 8_192;
/// Edits times the areas each is checked against.
const MAX_CHECKS: usize = 50_000_000;

/// An edit that will change something.
struct Change {
    at: Point,
    content: CellContent,
    /// The cell in the sheet's grid, if it has one.
    existing: Option<usize>,
    style: u32,
}

struct Loaded<'x, 'a> {
    parts: &'a Parts<'a>,
    main: usize,
    book: &'x Book,
    around: Around,
    grids: Vec<Option<(Xml<'x>, Grid)>>,
}

fn normal(content: &CellContent) -> CellContent {
    match content {
        CellContent::Formula(f) => {
            CellContent::Formula(f.strip_prefix('=').unwrap_or(f).to_owned())
        }
        other => other.clone(),
    }
}

/// The style a cell that doesn't exist yet shows: its row's, else its column's.
fn inherited(xml: &Xml, grid: &Grid, row: u32, col: u32) -> u32 {
    let number = |node, name: &str| {
        xml.attribute(node, name)
            .and_then(|v| v.parse::<u32>().ok())
    };
    if let Ok(found) = grid.rows.binary_search_by_key(&row, |r| r.number) {
        let node = grid.rows[found].node;
        if matches!(xml.attribute(node, "customFormat"), Some("1" | "true")) {
            return number(node, "s").unwrap_or(0);
        }
    }
    let columns = xml.child(0, Ns::Sheet, "cols");
    let mut columns = columns.into_iter().flat_map(|c| xml.children(c));
    let holds = columns.find(|&c| {
        let ends = number(c, "min").zip(number(c, "max"));
        ends.is_some_and(|(min, max)| (min..=max).contains(&col))
    });
    holds.and_then(|c| number(c, "style")).unwrap_or(0)
}

fn check_value(content: &CellContent) -> Result<(), Refusal> {
    let storable = |text: &str| {
        if text.chars().all(writable) && !text.contains('\r') {
            Ok(())
        } else {
            Err(Refusal(
                "the new text holds a character the file can't store",
            ))
        }
    };
    match content {
        CellContent::Number(n) if !n.is_finite() => Err(Refusal("the number isn't finite")),
        CellContent::Number(n) if *n != 0.0 && !(SMALLEST..=LARGEST).contains(&n.abs()) => {
            Err(Refusal("the number is outside what Excel holds"))
        }
        CellContent::Text(text) if text.encode_utf16().count() > MAX_TEXT => {
            Err(Refusal("the text is too long for a cell"))
        }
        CellContent::Formula(f) if f.len() > MAX_FORMULA => Err(Refusal("the formula is too long")),
        CellContent::Text(text) | CellContent::Formula(text) => storable(text),
        CellContent::Error(_) => Err(Refusal("an error value can't be written")),
        _ => Ok(()),
    }
}

/// A new formula must read cleanly and name only what the workbook has.
fn check_formula(resolver: &Resolver, sheet: usize, text: &str) -> Result<(), Refusal> {
    let unreadable = Refusal("the formula isn't valid");
    let tokens = formula::tokens(text).ok_or(unreadable)?;
    syntax::check(&tokens)?;
    reference::check(&tokens)?;
    let items = formula::scan(&tokens);
    let unsupported = Refusal("the formula uses something this editor can't write");
    for item in items.ok_or(unsupported)? {
        let known = |name: &String| resolver.sheet(name).is_some();
        match item {
            formula::Item::Area(area) => {
                let sheets = area.sheets.as_ref();
                let found = sheets.is_none_or(|(a, b)| known(a) && b.as_ref().is_none_or(known));
                if !found {
                    return Err(Refusal(
                        "the formula names a sheet the workbook doesn't have",
                    ));
                }
            }
            formula::Item::Name { sheet: named, name } => {
                let scope = named.as_ref().map_or(Some(sheet), |n| resolver.sheet(n));
                if !scope.is_some_and(|s| resolver.defines(s, &name)) {
                    return Err(Refusal(
                        "the formula uses a name the workbook doesn't define",
                    ));
                }
            }
            formula::Item::Table { .. } => return Err(unsupported),
            formula::Item::Call { .. } => {}
        }
    }
    Ok(())
}

impl<'x> Loaded<'x, '_> {
    fn grid(&self, sheet: usize) -> Result<&(Xml<'x>, Grid), Refusal> {
        let found = self.grids[sheet].as_ref();
        found.ok_or(Refusal("that sheet has no cells"))
    }

    fn table_cell(&self, sheet: usize, row: u32, col: u32) -> Result<(), Refusal> {
        let tables = self.around.tables.iter().filter(|t| t.sheet == sheet);
        for table in tables.filter(|t| t.area.holds(row, col)) {
            if row - table.area.top < table.headers {
                return Err(Refusal("a table's header must match its definition"));
            }
            let column = (col - table.area.left) as usize;
            let totals = table.area.bottom - row < table.totals;
            if totals && table.totalled.get(column) == Some(&true) {
                return Err(Refusal("the table's definition sets that total"));
            }
        }
        Ok(())
    }

    /// The reasons a cell can't be set, whatever it is set to.
    fn allowed(&self, change: &Change, arrays: &[Rect]) -> Result<(), Refusal> {
        let (sheet, row, col) = change.at;
        let (xml, grid) = self.grid(sheet)?;
        let merged = grid
            .merges
            .iter()
            .any(|m| m.holds(row, col) && (m.top, m.left) != (row, col));
        if merged {
            return Err(Refusal("the cell is hidden inside a merged range"));
        }
        self.table_cell(sheet, row, col)?;
        if arrays.iter().any(|a| a.holds(row, col)) {
            return Err(Refusal(
                "the cell is part of an array, data table or spilled formula",
            ));
        }
        let formula = change.existing.and_then(|i| grid.cells[i].formula.as_ref());
        if formula.is_some_and(|f| f.kind == Kind::Master) {
            return Err(Refusal("other cells share this cell's formula"));
        }
        let pivot = |p: &(usize, Rect)| p.0 == sheet && p.1.holds(row, col);
        if self.around.pivots.iter().any(pivot) {
            return Err(Refusal("the cell belongs to a pivot table"));
        }
        let protection = xml.child(0, Ns::Sheet, "sheetProtection");
        let on = protection.and_then(|p| xml.attribute(p, "sheet"));
        let unlocked = self.book.unlocked.get(change.style as usize) == Some(&true);
        if matches!(on, Some("1" | "true")) && !unlocked {
            return Err(Refusal("the sheet is protected and the cell is locked"));
        }
        Ok(())
    }

    /// One edit, checked against what the cell holds. None if it changes nothing.
    fn change(
        &self,
        edit: &CellEdit,
        sheets: &HashMap<String, usize>,
        now: &[Sheet],
    ) -> Result<Option<Change>, Refusal> {
        let sheet = sheets.get(&edit.sheet.to_lowercase());
        let &sheet = sheet.ok_or(Refusal("no such sheet"))?;
        let (xml, grid) = self.grid(sheet)?;
        let at = address::parse(&edit.cell).filter(|_| !edit.cell.contains(':'));
        let (row, col) = at.ok_or(Refusal("the cell reference is out of range"))?;
        let existing = grid.find(row, col);
        let style = match existing {
            Some(index) => grid.cells[index].style,
            None => inherited(xml, grid, row, col),
        };
        let held = now[sheet].content(row, col);
        if held != normal(&edit.seen) {
            return Err(Refusal("the cell changed since it was read"));
        }
        let content = normal(&edit.content);
        Ok((content != held).then_some(Change {
            at: (sheet, row, col),
            content,
            existing,
            style,
        }))
    }

    fn changes(&self, edits: &[Edit], now: &[Sheet]) -> Result<Vec<Change>, Refusal> {
        let sheets = self.book.sheets.iter().enumerate();
        let sheets: HashMap<String, usize> =
            sheets.map(|(i, s)| (s.name.to_lowercase(), i)).collect();
        // Each edit looks through the sheet's own elements and column formats.
        let wide = |g: &(Xml, Grid)| {
            let columns = g.0.child(0, Ns::Sheet, "cols");
            g.0.nodes[0].children.len() + columns.map_or(0, |c| g.0.nodes[c].children.len())
        };
        let widest = self.grids.iter().flatten().map(wide).max().unwrap_or(0);
        if edits.len().saturating_mul(widest) > MAX_CHECKS {
            return Err(Refusal("too many edits at once"));
        }
        let (mut changes, mut seen) = (Vec::new(), BTreeSet::new());
        for edit in edits {
            let Edit::Cell(edit) = edit else {
                return Err(Refusal("that edit doesn't apply to a workbook"));
            };
            let Some(change) = self.change(edit, &sheets, now)? else {
                continue;
            };
            if !seen.insert(change.at) {
                return Err(Refusal("two edits to one cell"));
            }
            check_value(&change.content)?;
            changes.push(change);
        }
        Ok(changes)
    }

    fn check(&self, changes: &[Change]) -> Result<(), Refusal> {
        let areas = |g: &Grid| g.merges.len() + g.cells.len() / 64;
        let areas: usize = self.grids.iter().flatten().map(|g| areas(&g.1)).sum();
        let areas = areas + self.around.tables.len() + self.around.pivots.len();
        if changes.len().saturating_mul(areas) > MAX_CHECKS {
            return Err(Refusal("too many edits at once"));
        }
        let arrays: Vec<Vec<Rect>> = self
            .grids
            .iter()
            .map(|g| {
                let cells = g.iter().flat_map(|g| &g.1.cells);
                let kinds = cells.filter_map(|c| c.formula.as_ref().map(|f| f.kind));
                let areas = kinds.filter_map(|k| match k {
                    Kind::Array(area) | Kind::Table(area) => Some(area),
                    _ => None,
                });
                areas.collect()
            })
            .collect();
        let resolver = Resolver::new(self.book, &self.around.tables, 0);
        for change in changes {
            self.allowed(change, &arrays[change.at.0])?;
            if let CellContent::Formula(text) = &change.content {
                check_formula(&resolver, change.at.0, text)?;
            }
        }
        Ok(())
    }

    fn stale(&self, changes: &[Change]) -> Result<Stale, Refusal> {
        let set: Set = changes
            .iter()
            .map(|c| match &c.content {
                CellContent::Formula(f) => (c.at, Some(f.clone())),
                _ => (c.at, None),
            })
            .collect();
        let workbook = Workbook {
            parts: self.parts,
            main: self.main,
            book: self.book,
            around: &self.around,
            grids: self
                .grids
                .iter()
                .map(|g| g.as_ref().map(|g| &g.1))
                .collect(),
        };
        depend::stale(&workbook, &set)
    }

    /// The new XML of one sheet, or None if nothing in it changes.
    fn sheet(
        &self,
        sheet: usize,
        changes: &[Change],
        stale: &BTreeSet<Point>,
    ) -> Result<Option<String>, Refusal> {
        let Some((xml, grid)) = &self.grids[sheet] else {
            return Ok(None);
        };
        let (mut splices, mut added) = (Splices::default(), Added::new());
        let mine = changes.iter().filter(|c| c.at.0 == sheet);
        let mut written = BTreeSet::new();
        for change in mine.clone() {
            let (_, row, col) = change.at;
            written.insert((row, col));
            match change.existing {
                Some(index) => {
                    write::set(xml, grid.cells[index].node, &change.content, &mut splices);
                }
                None => added.entry(row).or_default().push(New {
                    col,
                    style: change.style,
                    content: change.content.clone(),
                }),
            }
        }
        added
            .values_mut()
            .for_each(|row| row.sort_by_key(|n| n.col));
        for &(_, row, col) in stale.range((sheet, 0, 0)..(sheet + 1, 0, 0)) {
            let index = grid
                .find(row, col)
                .filter(|_| !written.contains(&(row, col)));
            if let Some(index) = index {
                write::strip(xml, grid.cells[index].node, &mut splices);
            }
        }
        write::add(xml, grid, &added, &mut splices)?;
        dimension(xml, mine, &mut splices);
        if splices.is_empty() {
            return Ok(None);
        }
        splices.apply(xml.source).map(Some)
    }
}

/// Widen the sheet's stated extent if a new value falls outside it.
fn dimension<'c>(xml: &Xml, changes: impl Iterator<Item = &'c Change>, out: &mut Splices) {
    let Some(node) = xml.child(0, Ns::Sheet, "dimension") else {
        return;
    };
    let Some(stated) = xml.find_attribute(node, Ns::None, "ref") else {
        return;
    };
    let Some(before) = Rect::parse(&stated.value) else {
        return;
    };
    let added = changes.filter(|c| c.content != CellContent::Empty);
    let now = added.fold(before, |area, change| {
        let (_, row, col) = change.at;
        Rect {
            top: area.top.min(row),
            left: area.left.min(col),
            bottom: area.bottom.max(row),
            right: area.right.max(col),
        }
    });
    if now != before {
        out.replace(stated.span.clone(), format!(" ref=\"{}\"", now.name()));
    }
}

/// A sheet ID and a cell.
type Chained = BTreeSet<(String, u32, u32)>;

/// Which of `wanted` the calculation chain lists.
fn listed_in_chain(parts: &Parts, part: usize, wanted: &Chained) -> Result<Chained, Refusal> {
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    let (mut sheet, mut found) = (String::new(), Chained::new());
    for entry in xml.children(0) {
        if let Some(id) = xml.attribute(entry, "i") {
            sheet = id.to_owned();
        }
        if let Some((row, col)) = xml.attribute(entry, "r").and_then(address::parse) {
            let key = (sheet.clone(), row, col);
            if wanted.contains(&key) {
                found.insert(key);
            }
        }
    }
    Ok(found)
}

/// The cells that stop being formulas, and those that become one.
fn turned(loaded: &Loaded, changes: &[Change]) -> (Chained, Chained) {
    let (mut lost, mut added) = (Chained::new(), Chained::new());
    for change in changes {
        let cell = change.existing.zip(loaded.grids[change.at.0].as_ref());
        let had = cell.is_some_and(|(i, g)| g.1.cells[i].formula.is_some());
        let has = matches!(change.content, CellContent::Formula(_));
        let key = || {
            let sheet = loaded.book.sheets[change.at.0].id.clone();
            (sheet, change.at.1, change.at.2)
        };
        if had && !has {
            lost.insert(key());
        }
        if has && !had {
            added.insert(key());
        }
    }
    (lost, added)
}

/// Remove the elements of a part that `dropped` picks.
fn without(
    parts: &Parts,
    part: usize,
    dropped: impl Fn(&Xml, usize) -> bool,
) -> Result<String, Refusal> {
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    let mut splices = Splices::default();
    for node in xml.children(0).filter(|&n| dropped(&xml, n)) {
        splices.replace(xml.nodes[node].span.clone(), "");
    }
    splices.apply(&source)
}

/// A chain entry for a cell that lost its formula has Excel offer a repair, and
/// a formula the chain lacks is not known to be safe. Either way the whole chain
/// goes, which Excel rebuilds. Returns the part to remove.
fn chain(
    loaded: &Loaded,
    changes: &[Change],
    replace: &mut Vec<(usize, String)>,
) -> Result<Option<usize>, Refusal> {
    let parts = loaded.parts;
    let name = parts.name(loaded.main);
    let (lost, added) = turned(loaded, changes);
    let Some(part) = parts.linked(&name, "calcChain")? else {
        return Ok(None);
    };
    if lost.is_empty() && added.is_empty() {
        return Ok(None);
    }
    let listed = listed_in_chain(parts, part, &lost.union(&added).cloned().collect())?;
    if lost.is_disjoint(&listed) && added.is_subset(&listed) {
        return Ok(None);
    }
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
    let relationships = parts.find(format!("{folder}/_rels/{file}.rels").trim_start_matches('/'));
    let relationships = relationships.ok_or(Refusal("the workbook is unreadable"))?;
    let chain = without(parts, relationships, |xml, n| {
        xml.attribute(n, "Type")
            .is_some_and(|t| t.ends_with("/calcChain"))
    })?;
    replace.push((relationships, chain));
    let types = parts.find("[Content_Types].xml");
    let types = types.ok_or(Refusal("content types are missing"))?;
    let own = format!("/{}", parts.name(part));
    let trimmed = without(parts, types, |xml, n| {
        xml.attribute(n, "PartName")
            .is_some_and(|p| p.eq_ignore_ascii_case(&own))
    })?;
    replace.push((types, trimmed));
    Ok(Some(part))
}

/// The outline the result must have.
fn expected(mut sheets: Vec<Sheet>, changes: &[Change], stale: &BTreeSet<Point>) -> Vec<Sheet> {
    for (index, sheet) in sheets.iter_mut().enumerate() {
        let cells = sheet.cells.drain(..);
        let mut cells: BTreeMap<(u32, u32), Cell> = cells
            .filter_map(|c| Some((address::parse(&c.address)?, c)))
            .collect();
        for &(_, row, col) in stale.range((index, 0, 0)..(index + 1, 0, 0)) {
            if let Some(cell) = cells.get_mut(&(row, col)) {
                cell.cached = None;
            }
        }
        for change in changes.iter().filter(|c| c.at.0 == index) {
            let (_, row, col) = change.at;
            let cell = Cell {
                address: address::name(row, col),
                content: change.content.clone(),
                cached: None,
                style: change.style,
            };
            cells.insert((row, col), cell);
        }
        sheet.cells = cells.into_values().filter(listed).collect();
    }
    sheets
}

pub(crate) fn plan(parts: &Parts, main: usize, edits: &[Edit]) -> Result<Option<Plan>, Refusal> {
    let book = Book::load(parts, main)?;
    let loaded = Loaded {
        parts,
        main,
        around: book::around(parts, &book)?,
        grids: book::grids(parts, &book)?,
        book: &book,
    };
    let now = describe(&book, &loaded.grids)?;
    let changes = loaded.changes(edits, &now)?;
    if changes.is_empty() {
        return Ok(None);
    }
    if book.reserved {
        return Err(Refusal("the workbook is protected"));
    }
    loaded.check(&changes)?;
    let stale = loaded.stale(&changes)?;
    let mut replace = Vec::new();
    for (index, sheet) in book.sheets.iter().enumerate() {
        if let Some(text) = loaded.sheet(index, &changes, &stale.cells)? {
            let part = sheet.part.as_ref().map(|p| p.0);
            replace.push((part.ok_or(Refusal("a worksheet is missing"))?, text));
        }
    }
    let removed = chain(&loaded, &changes, &mut replace)?;
    Ok(Some(Plan {
        replace,
        remove: removed.into_iter().collect(),
        stale_caches: stale.parts,
        expected: Outline::Sheets(expected(now, &changes, &stale.cells)),
    }))
}
