//! Works out an edit of a workbook's form twice: as changes to the package, and
//! as what the model and every cell must then be.

use super::model::{self, BookModel, RowModel, SheetModel, formats, joined};
use super::shift::{Moved, Recasting, anchors, movable, placed};
use super::{ColumnModel, SheetEdit, beside, book as listing, layout, styles};
use crate::{
    Expected, Plan, Refusal,
    draft::Draft,
    parts::Parts,
    sheet::{
        Cell, CellContent, Sheet,
        address::{self, Rect},
        book::{self, Around, Book},
        depend::{self, Set, Workbook},
        describe,
        edit::inherited,
        formula::{Recast, Shift},
        graph::Point,
        grid::{Grid, Kind},
        listed, write,
    },
    xml::Xml,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const PROTECTED: Refusal = Refusal("the sheet is protected");
/// Cells one edit may format.
const MOST_CELLS: u64 = 100_000;

/// What a workbook must read back as.
pub(crate) struct Shape {
    pub model: BookModel,
    pub cells: Vec<Sheet>,
}

struct Work<'p, 'a, 'b> {
    draft: Draft<'p, 'a>,
    main: String,
    book: &'b Book,
    around: Around,
    grids: Vec<Option<(Xml<'b>, Grid)>>,
    shape: Shape,
    stale_caches: Vec<String>,
}

pub(crate) fn plan(parts: &Parts, main: usize, edit: &SheetEdit) -> Result<Option<Plan>, Refusal> {
    let book = Book::load(parts, main)?;
    // Each edit names its sheet, and so does every formula.
    let mut names: Vec<String> = book.sheets.iter().map(|s| s.name.to_lowercase()).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err(Refusal("two sheets have the same name"));
    }
    let grids = book::grids(parts, &book)?;
    let cells = describe(&book, &grids)?;
    let mut work = Work {
        draft: Draft::new(parts),
        main: parts.name(main),
        around: book::around(parts, &book)?,
        shape: Shape {
            model: model::read(parts, main)?,
            cells,
        },
        book: &book,
        grids,
        stale_caches: Vec::new(),
    };
    work.make(edit)?;
    let expected = Expected::Book(work.shape);
    let plan = work.draft.plan(work.stale_caches, expected)?;
    if plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty() {
        return Ok(None);
    }
    if book.reserved {
        return Err(Refusal("the workbook is protected"));
    }
    Ok(Some(plan))
}

impl Work<'_, '_, '_> {
    fn sheet(&self, name: &str) -> Result<usize, Refusal> {
        let mut sheets = self.book.sheets.iter();
        let found = sheets.position(|s| s.name.to_lowercase() == name.to_lowercase());
        found.ok_or(Refusal("no such sheet"))
    }

    /// A sheet of cells that isn't protected, and its part's name.
    fn open(&self, name: &str) -> Result<(usize, String), Refusal> {
        let at = self.sheet(name)?;
        let (_, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        if grid.protected {
            return Err(PROTECTED);
        }
        let part = self.book.sheets[at].part.as_ref().ok_or(NO_CELLS)?;
        Ok((at, self.draft.parts.name(part.0)))
    }

    fn make(&mut self, edit: &SheetEdit) -> Result<(), Refusal> {
        match edit {
            SheetEdit::FormatCells {
                sheet,
                range,
                format,
            } => self.format(sheet, layout::range(range)?, format),
            SheetEdit::SetColumnWidth {
                sheet,
                columns,
                width,
            } => self.width(sheet, layout::lines(columns, false)?, *width),
            SheetEdit::SetRowHeight {
                sheet,
                rows,
                height,
            } => self.height(sheet, layout::lines(rows, true)?, *height),
            SheetEdit::InsertRows { sheet, rows } => {
                self.shift(sheet, shift(layout::lines(rows, true)?, true, true))
            }
            SheetEdit::RemoveRows { sheet, rows } => {
                self.shift(sheet, shift(layout::lines(rows, true)?, true, false))
            }
            SheetEdit::InsertColumns { sheet, columns } => {
                self.shift(sheet, shift(layout::lines(columns, false)?, false, true))
            }
            SheetEdit::RemoveColumns { sheet, columns } => {
                self.shift(sheet, shift(layout::lines(columns, false)?, false, false))
            }
            SheetEdit::MergeCells { sheet, range } => self.merge(sheet, layout::range(range)?),
            SheetEdit::UnmergeCells { sheet, range } => {
                let rect = layout::range(range)?;
                let (at, part) = self.open(sheet)?;
                let edit = |xml: &Xml, out: &mut _| layout::unmerge(xml, rect, out);
                self.draft.change(&part, edit)?;
                let inside = |name: &String| {
                    let own = Rect::parse(name);
                    own.is_some_and(|o| rect.holds(o.top, o.left) && rect.holds(o.bottom, o.right))
                };
                self.shape.model.sheets[at].merged.retain(|m| !inside(m));
                Ok(())
            }
            SheetEdit::AddSheet { name, at } => {
                self.ordered(None)?;
                let awaited = self.awaited(name)?;
                listing::add(&mut self.draft, &self.main, self.book, name, *at)?;
                if awaited {
                    listing::recalculated(&mut self.draft, &self.main)?;
                }
                let made = SheetModel {
                    name: name.clone(),
                    hidden: false,
                    cells: true,
                    columns: Vec::new(),
                    rows: Vec::new(),
                    merged: Vec::new(),
                    frozen: (0, 0),
                };
                self.shape.model.sheets.insert(*at, made);
                let made = Sheet {
                    name: name.clone(),
                    cells: Vec::new(),
                };
                self.shape.cells.insert(*at, made);
                Ok(())
            }
            SheetEdit::RenameSheet { sheet, name } => self.rename(sheet, name),
            SheetEdit::MoveSheet { sheet, to } => {
                let from = self.sheet(sheet)?;
                self.ordered(None)?;
                listing::shift(&mut self.draft, &self.main, from, *to)?;
                let moved = self.shape.model.sheets.remove(from);
                self.shape.model.sheets.insert(*to, moved);
                let moved = self.shape.cells.remove(from);
                self.shape.cells.insert(*to, moved);
                Ok(())
            }
            SheetEdit::RemoveSheet { sheet } => {
                let at = self.sheet(sheet)?;
                self.ordered(Some(at))?;
                let own = self.book.sheets[at].name.as_str();
                if listing::pivots(&mut self.draft, &self.main, own, None)? {
                    return Err(USED);
                }
                listing::remove(&mut self.draft, &self.main, self.book, at)?;
                self.unchained()?;
                self.shape.model.sheets.remove(at);
                self.shape.cells.remove(at);
                Ok(())
            }
        }
    }

    /// The highest style that a cell, a row or a column of any sheet names.
    fn highest_style(&self) -> u32 {
        let each = self.grids.iter().flatten().flat_map(|(xml, grid)| {
            let rows = grid.rows.iter().map(|r| r.node);
            let rows = rows.filter(move |&n| model::yes(xml, n, "customFormat"));
            let rows = rows.filter_map(move |n| model::number::<u32>(xml, n, "s"));
            let cells = grid.cells.iter().map(|c| c.style);
            cells.chain(grid.columns.iter().map(|c| c.2)).chain(rows)
        });
        each.max().unwrap_or(0)
    }

    fn format(
        &mut self,
        sheet: &str,
        rect: Rect,
        format: &super::CellFormat,
    ) -> Result<(), Refusal> {
        let (at, part) = self.open(sheet)?;
        let size = |a: u32, b: u32| u64::from(b - a + 1);
        if size(rect.top, rect.bottom) * size(rect.left, rect.right) > MOST_CELLS {
            return Err(Refusal("too many cells at once"));
        }
        let (xml, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        if grid.columns_doubtful {
            return Err(Refusal("the sheet's columns are unreadable"));
        }
        let had = |row, col| inherited(xml, grid, row, col);
        let mut used = BTreeSet::new();
        for row in rect.top..=rect.bottom {
            for col in rect.left..=rect.right {
                let own = grid.find(row, col).map(|i| grid.cells[i].style);
                used.insert(own.unwrap_or_else(|| had(row, col)));
            }
        }
        let used: Vec<u32> = used.into_iter().collect();
        let highest = self.highest_style();
        let new = styles::restyled(&mut self.draft, &self.main, &used, highest, format)?;
        let mut made = Vec::new();
        self.draft.change(&part, |xml, out| {
            made = layout::restyle(xml, grid, rect, &had, &new, out)?;
            Ok(())
        })?;
        self.formatted(&new, format)?;
        let sheet = &mut self.shape.cells[at];
        let mut cells = placed_cells(std::mem::take(&mut sheet.cells));
        for (row, col, style) in made {
            let cell = cells.entry((row, col)).or_insert_with(|| Cell {
                address: address::name(row, col),
                content: CellContent::Empty,
                cached: None,
                style,
            });
            cell.style = style;
        }
        sheet.cells = cells.into_values().filter(listed).collect();
        Ok(())
    }

    /// Reads the formats again: each new one must be the old one with what was
    /// asked set on it.
    fn formatted(
        &mut self,
        new: &BTreeMap<u32, u32>,
        format: &super::CellFormat,
    ) -> Result<(), Refusal> {
        let Some(part) = styles::name(&self.draft, &self.main)? else {
            return Ok(());
        };
        let source = self.draft.text(&part)?;
        let now = formats(&Xml::parse(&source, self.draft.parts)?);
        let had = &self.shape.model.formats;
        for (&old, &made) in new {
            let before = had.get(old as usize).or(now.get(old as usize));
            let wanted = before.map(|b| styles::merged(b, format));
            if wanted.as_ref() != now.get(made as usize) {
                return Err(Refusal("the edited file failed its check"));
            }
        }
        if !now.starts_with(had) {
            return Err(Refusal("the edited file failed its check"));
        }
        self.shape.model.formats = now;
        Ok(())
    }

    fn width(&mut self, sheet: &str, lines: (u32, u32), width: Option<f64>) -> Result<(), Refusal> {
        let (at, part) = self.open(sheet)?;
        let (_, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        self.draft.change(&part, |xml, out| {
            layout::widths(xml, grid, lines, width, out)
        })?;
        // Column by column, which no list of stretches can get wrong.
        let own = &mut self.shape.model.sheets[at].columns;
        let mut each: BTreeMap<u32, (Option<f64>, bool)> = BTreeMap::new();
        for column in own.iter() {
            for one in column.first..=column.last {
                each.insert(one, (column.width, column.hidden));
            }
        }
        for one in lines.0..=lines.1 {
            each.entry(one).or_default().0 = width;
        }
        let each = each.into_iter().map(|(one, (width, hidden))| ColumnModel {
            first: one,
            last: one,
            width,
            hidden,
        });
        *own = joined(each);
        Ok(())
    }

    fn height(
        &mut self,
        sheet: &str,
        lines: (u32, u32),
        height: Option<f64>,
    ) -> Result<(), Refusal> {
        let (at, part) = self.open(sheet)?;
        let (_, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        self.draft.change(&part, |xml, out| {
            layout::heights(xml, grid, lines, height, out)
        })?;
        let own = &mut self.shape.model.sheets[at].rows;
        let had = std::mem::take(own).into_iter().map(|r| (r.row, r));
        let mut each: BTreeMap<u32, RowModel> = had.collect();
        for row in lines.0..=lines.1 {
            let blank = RowModel {
                row,
                height,
                hidden: false,
            };
            each.entry(row).or_insert(blank).height = height;
        }
        let each = each.into_values();
        *own = each.filter(|r| r.height.is_some() || r.hidden).collect();
        Ok(())
    }

    fn merge(&mut self, sheet: &str, rect: Rect) -> Result<(), Refusal> {
        let (at, part) = self.open(sheet)?;
        let (_, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        let tables = self.around.tables.iter().filter(|t| t.sheet == at);
        let mut taken: Vec<Rect> = tables.map(|t| t.area).collect();
        let pivots = self.around.pivots.iter().filter(|p| p.0 == at);
        taken.extend(pivots.map(|p| p.1));
        taken.extend(
            grid.cells
                .iter()
                .filter_map(|c| match c.formula.as_ref()?.kind {
                    Kind::Array(area) | Kind::Table(area) => Some(area),
                    _ => None,
                }),
        );
        if taken.iter().any(|t| layout::overlap(t, &rect)) {
            return Err(Refusal("a table or an array formula is there"));
        }
        self.draft
            .change(&part, |xml, out| layout::merge(xml, grid, rect, out))?;
        self.shape.model.sheets[at].merged.push(rect.name());
        Ok(())
    }

    /// Every formula of a sheet, in its cells and beside them, by the sheet.
    fn texts(&self) -> Result<Vec<(usize, String)>, Refusal> {
        let mut found = Vec::new();
        for (at, grid) in self.grids.iter().enumerate() {
            for cell in grid.iter().flat_map(|g| &g.1.cells) {
                let Some(formula) = &cell.formula else {
                    continue;
                };
                match &formula.text {
                    Some(text) => found.push((at, text.clone())),
                    // It reads its own sheet only.
                    None if matches!(formula.kind, Kind::Table(_)) => {}
                    None => return Err(Refusal("a formula in the workbook can't be read")),
                }
            }
            let part = self.book.sheets[at].part.as_ref();
            let (Some((xml, _)), Some((part, _))) = (grid, part) else {
                continue;
            };
            let rules = beside::held(xml, "sheet").into_iter();
            found.extend(rules.map(|held| (at, held.text)));
            for (kind, part) in beside::parts(&self.draft, &self.draft.parts.name(*part))? {
                let texts = beside::texts(&self.draft, kind, &part)?.into_iter();
                found.extend(texts.map(|text| (at, text)));
            }
        }
        Ok(found)
    }

    /// The sheets' order may change only if no formula reads a span of them, and
    /// one may go only if nothing names it.
    fn ordered(&self, gone: Option<usize>) -> Result<(), Refusal> {
        let used = listing::used(&self.draft, self.book, &self.texts()?, gone.unwrap_or(0))?;
        if used && gone.is_some() {
            return Err(USED);
        }
        Ok(())
    }

    /// Whether a formula names a sheet that isn't there by this name. Once one is, the
    /// formula reads it, and Excel has to work it out again.
    fn awaited(&self, name: &str) -> Result<bool, Refusal> {
        listing::named(&self.draft, self.book, &self.texts()?, name, None)
    }

    /// Takes the calculation chain away, which lists cells by where they were.
    /// Excel makes it again.
    fn unchained(&mut self) -> Result<(), Refusal> {
        let links = self.draft.links(&self.main)?;
        for link in links.into_iter().filter(|l| l.kind == "calcChain") {
            self.draft.unlink(&self.main, &link.id)?;
            if let Some(part) = link.target {
                self.draft.remove(&part)?;
            }
        }
        Ok(())
    }

    fn recast(&mut self, change: Recast, order: &[usize]) -> Result<Moved, Refusal> {
        let recasting = Recasting::new(self.book, change);
        let mut moved = Moved::default();
        let resized = recasting.names(&mut self.draft, &self.main)?;
        recasting.charts(&mut self.draft, &mut moved)?;
        for &at in order {
            if let Some((_, grid)) = &self.grids[at] {
                recasting.sheet(&mut self.draft, at, grid, &resized, &mut moved)?;
            }
        }
        Ok(moved)
    }

    fn rename(&mut self, sheet: &str, name: &str) -> Result<(), Refusal> {
        let at = self.sheet(sheet)?;
        listing::sound(self.book, name, Some(at))?;
        let old = self.book.sheets[at].name.as_str();
        if old == name {
            return Ok(());
        }
        // Asked before anything is renamed, and answered after what may be refused.
        let other = old.to_lowercase() != name.to_lowercase();
        let awaited = if other { self.awaited(name) } else { Ok(false) };
        let all: Vec<usize> = (0..self.grids.len()).collect();
        let moved = self.recast(Recast::Rename(old, name), &all)?;
        listing::pivots(&mut self.draft, &self.main, old, Some(name))?;
        listing::rename(&mut self.draft, &self.main, at, name)?;
        if awaited? {
            listing::recalculated(&mut self.draft, &self.main)?;
        }
        self.shape.model.sheets[at].name = name.to_owned();
        self.shape.cells[at].name = name.to_owned();
        self.retexted(&moved);
        self.settle(&HashSet::new())
    }

    /// Gives the cells expected the formulas' new text.
    fn retexted(&mut self, moved: &Moved) {
        for (index, sheet) in self.shape.cells.iter_mut().enumerate() {
            for cell in &mut sheet.cells {
                let at = address::parse(&cell.address);
                let new = at.and_then(|(row, col)| moved.texts.get(&(index, row, col)));
                if let Some(new) = new {
                    cell.content = CellContent::Formula(new.clone());
                }
            }
        }
    }

    fn shift(&mut self, sheet: &str, shift: Shift) -> Result<(), Refusal> {
        let (at, part) = self.open(sheet)?;
        let links = self.draft.links(&part)?;
        let kinds: Vec<String> = links.iter().map(|l| l.kind.clone()).collect();
        let (xml, grid) = self.grids[at].as_ref().ok_or(NO_CELLS)?;
        movable(xml, &kinds)?;
        let name = self.book.sheets[at].name.as_str();
        if listing::pivots(&mut self.draft, &self.main, name, None)? {
            return Err(Refusal("a pivot table may read that sheet"));
        }
        let drawings = links.into_iter().filter(|l| l.kind == "drawing");
        for drawing in drawings.filter_map(|l| l.target) {
            anchors(&mut self.draft, &drawing, shift)?;
        }
        let stretches = model::stretches(xml);
        // Where each formula cell of the sheet goes.
        let goes: BTreeMap<(u32, u32), Option<(u32, u32)>> = grid
            .cells
            .iter()
            .map(|c| ((c.row, c.col), placed(&shift, c)))
            .collect();
        let all: Vec<usize> = (0..self.grids.len()).collect();
        let moved = self.recast(Recast::Shift(name, shift), &all)?;
        self.unchained()?;
        self.retexted(&moved);
        self.stale_caches.clone_from(&moved.charts);
        let own = &mut self.shape.cells[at];
        let cells = placed_cells(std::mem::take(&mut own.cells)).into_iter();
        let cells = cells.filter_map(|(place, cell)| {
            let (row, col) = goes.get(&place).copied().flatten()?;
            Some(Cell {
                address: address::name(row, col),
                ..cell
            })
        });
        own.cells = cells.collect();
        reshaped(&mut self.shape.model.sheets[at], stretches, shift);
        let doubtful = moved.doubtful.iter().filter_map(|&(on, row, col)| {
            if on != at {
                return Some((on, row, col));
            }
            let (row, col) = goes.get(&(row, col)).copied().flatten()?;
            Some((on, row, col))
        });
        self.settle(&doubtful.collect())
    }

    /// Drops the stored results that may no longer hold: the doubtful ones,
    /// whatever reads them, and formulas whose inputs can't be named.
    fn settle(&mut self, doubtful: &HashSet<Point>) -> Result<(), Refusal> {
        let bytes = self.draft.preview()?;
        let failed = |_| Refusal("the edited file failed its check");
        let parts = Parts::open(&bytes, self.draft.parts.limits).map_err(failed)?;
        let main = parts.find(&self.main).ok_or(NO_CELLS)?;
        let book = Book::load(&parts, main)?;
        let grids = book::grids(&parts, &book)?;
        let mut set = Set::new();
        for &(sheet, row, col) in doubtful {
            let grid = grids[sheet].as_ref().map(|g| &g.1);
            let cell = grid.and_then(|g| g.find(row, col).map(|i| &g.cells[i]));
            let formula = cell.and_then(|c| c.formula.as_ref());
            // An array is dropped with all it fills, by its own reading.
            let text = formula.and_then(|f| f.text.clone());
            set.insert((sheet, row, col), text);
        }
        let workbook = Workbook {
            parts: &parts,
            main,
            around: &book::around(&parts, &book)?,
            book: &book,
            grids: grids.iter().map(|g| g.as_ref().map(|g| &g.1)).collect(),
        };
        let stale = depend::stale(&workbook, &set)?;
        let mut points = stale.cells;
        points.extend(doubtful.iter().copied());
        for (index, grid) in grids.iter().enumerate() {
            let Some((_, grid)) = grid else { continue };
            let mine: Vec<Point> = points
                .range((index, 0, 0)..(index + 1, 0, 0))
                .copied()
                .collect();
            if mine.is_empty() {
                continue;
            }
            let part = book.sheets[index].part.as_ref().ok_or(NO_CELLS)?;
            self.draft.change(&parts.name(part.0), |xml, out| {
                for &(_, row, col) in &mine {
                    if let Some(cell) = grid.find(row, col) {
                        write::strip(xml, grid.cells[cell].node, out);
                    }
                }
                Ok(())
            })?;
            for cell in &mut self.shape.cells[index].cells {
                let at = address::parse(&cell.address);
                if at.is_some_and(|(row, col)| points.contains(&(index, row, col))) {
                    cell.cached = None;
                }
            }
            self.shape.cells[index].cells.retain(listed);
        }
        for part in stale.parts {
            if !self.stale_caches.contains(&part) {
                self.stale_caches.push(part);
            }
        }
        Ok(())
    }
}

const NO_CELLS: Refusal = Refusal("that sheet has no cells");
const USED: Refusal = Refusal("something else in the workbook uses that sheet");

fn shift((first, last): (u32, u32), rows: bool, insert: bool) -> Shift {
    Shift {
        rows,
        at: first,
        count: last - first + 1,
        insert,
    }
}

fn placed_cells(cells: Vec<Cell>) -> BTreeMap<(u32, u32), Cell> {
    let each = cells.into_iter();
    each.filter_map(|c| Some((address::parse(&c.address)?, c)))
        .collect()
}

/// The rows, columns and merged cells of a sheet after a move. `stretches` are the
/// columns as the sheet lists them: two that say the same are told as one, but
/// others can come between them.
fn reshaped(sheet: &mut SheetModel, stretches: Vec<ColumnModel>, shift: Shift) {
    if shift.rows {
        let rows = std::mem::take(&mut sheet.rows).into_iter();
        let rows = rows.filter_map(|r| {
            Some(RowModel {
                row: shift.place(r.row)?,
                ..r
            })
        });
        sheet.rows = rows.collect();
    } else {
        let columns = stretches.into_iter().filter_map(|c| {
            let end = address::MAX_COL;
            let pushed = shift.insert && c.last + shift.count > end;
            let (first, last) = if pushed {
                (shift.place(c.first)?, end)
            } else {
                shift.span(c.first, c.last)?
            };
            Some(ColumnModel { first, last, ..c })
        });
        sheet.columns = joined(columns);
    }
    let merged = std::mem::take(&mut sheet.merged).into_iter();
    let merged = merged.filter_map(|m| shift.rect(Rect::parse(&m)?));
    let several = |r: &Rect| (r.top, r.left) != (r.bottom, r.right);
    sheet.merged = merged.filter(several).map(|r| r.name()).collect();
}

#[cfg(test)]
mod tests {
    use super::listing::after;

    #[test]
    fn a_moved_sheet_counts_the_others_again() {
        for from in 0..5 {
            for to in 0..5 {
                let mut order: Vec<usize> = (0..5).collect();
                let moved = order.remove(from);
                order.insert(to, moved);
                for own in 0..5 {
                    let wanted = order.iter().position(|&o| o == own).unwrap();
                    assert_eq!(after(own, from, to), wanted, "{own}: {from} to {to}");
                }
            }
        }
    }
}
