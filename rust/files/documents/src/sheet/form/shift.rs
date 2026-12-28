//! Rows and columns put in and taken out, and sheets renamed: everything in the
//! workbook that names the cells that moved is written again. What this doesn't
//! know how to move, such as a table or comments, makes it refuse.

use super::beside::{self, CONTROL, Held};
use super::model::number;
use crate::{
    Refusal,
    draft::Draft,
    sheet::{
        address::{self, Rect},
        book::Book,
        formula::{self, Recast, Recasted, Shift},
        graph::Point,
        grid::{Cell, Grid, Kind},
        lexer,
    },
    xml::{Node, Ns, Splices, Xml, escape},
};
use std::collections::{BTreeMap, HashSet};

const FORMULA: Refusal =
    Refusal("a formula in the workbook can't be read well enough to change it");
const ACROSS: Refusal = Refusal("an array formula reaches across what would move");
const OFF: Refusal = Refusal("cells would be pushed off the sheet");
const UNREADABLE: Refusal = Refusal("the workbook is unreadable");

/// What became of the workbook's formulas.
#[derive(Default)]
pub(crate) struct Moved {
    /// The text of every formula that isn't as it was, by where it stood.
    pub texts: BTreeMap<Point, String>,
    /// Those whose result may now be another.
    pub doubtful: HashSet<Point>,
    /// Charts whose cells grew or shrank.
    pub charts: Vec<String>,
}

pub(crate) struct Recasting<'b> {
    pub book: &'b Book,
    pub change: Recast<'b>,
    names: HashSet<String>,
}

fn target<'c>(change: &Recast<'c>) -> (&'c str, Option<Shift>) {
    match change {
        Recast::Shift(sheet, shift) => (sheet, Some(*shift)),
        Recast::Rename(from, _) => (from, None),
    }
}

impl<'b> Recasting<'b> {
    pub fn new(book: &'b Book, change: Recast<'b>) -> Self {
        let names = book.names.iter().map(|n| n.name.to_lowercase());
        Self {
            book,
            change,
            names: names.collect(),
        }
    }

    pub fn formula(&self, text: &str, own: Option<&str>) -> Result<Recasted, Refusal> {
        let defined = |name: &str| self.names.contains(&name.to_lowercase());
        formula::recast(text, own, self.change, &defined).ok_or(FORMULA)
    }

    /// Writes the text of an element that holds a formula.
    fn element(
        &self,
        xml: &Xml,
        node: usize,
        own: Option<&str>,
        out: &mut Splices,
    ) -> Result<bool, Refusal> {
        let element = &xml.nodes[node];
        if element.empty || element.text.trim().is_empty() {
            return Ok(false);
        }
        let found = self.formula(&element.text, own)?;
        if found.text != element.text {
            if element.marked || !element.children.is_empty() {
                return Err(FORMULA);
            }
            out.replace(element.content.clone(), escape(&found.text));
        }
        Ok(found.resized)
    }

    /// Writes a formula that stands in no cell.
    fn rewrite(
        &self,
        xml: &Xml,
        (kind, held): (&str, &Held),
        own: &str,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let found = self.formula(&held.text, Some(own))?;
        if found.text == held.text {
            return Ok(());
        }
        if beside::fixed(kind, held) {
            return Err(CONTROL);
        }
        let Some(name) = held.attribute else {
            return self.element(xml, held.node, Some(own), out).map(drop);
        };
        let place = xml.find_attribute(held.node, Ns::None, name);
        let place = place.ok_or(UNREADABLE)?.span.clone();
        out.replace(place, format!(" {name}=\"{}\"", escape(&found.text)));
        Ok(())
    }

    /// The defined names. Returns those that now cover other cells.
    pub fn names(&self, draft: &mut Draft, main: &str) -> Result<HashSet<String>, Refusal> {
        let mut resized = HashSet::new();
        draft.change(main, |xml, out| {
            let list = xml.child(0, Ns::Sheet, "definedNames");
            for node in list.into_iter().flat_map(|l| xml.children(l)) {
                if self.element(xml, node, None, out)? {
                    let name = xml.attribute(node, "name").unwrap_or_default();
                    resized.insert(name.to_lowercase());
                }
            }
            Ok(())
        })?;
        Ok(resized)
    }

    /// Every chart's formulas.
    pub fn charts(&self, draft: &mut Draft, moved: &mut Moved) -> Result<(), Refusal> {
        for name in charts(draft)? {
            let mut resized = false;
            draft.change(&name, |xml, out| {
                for node in 0..xml.nodes.len() {
                    if in_chart(&xml.nodes[node]) {
                        resized |= self.element(xml, node, None, out)?;
                    }
                }
                Ok(())
            })?;
            if resized {
                moved.charts.push(name);
            }
        }
        Ok(())
    }

    /// One sheet's formulas, wherever they stand, and if it is the one whose
    /// rows or columns move, all the rest of it.
    pub fn sheet(
        &self,
        draft: &mut Draft,
        index: usize,
        grid: &Grid,
        resized: &HashSet<String>,
        moved: &mut Moved,
    ) -> Result<(), Refusal> {
        let source = &self.book.sheets[index];
        let (part, _) = source.part.as_ref().ok_or(UNREADABLE)?;
        let name = draft.parts.name(*part);
        let own = source.name.as_str();
        let (sheet, shift) = target(&self.change);
        let shift = shift.filter(|_| own.to_lowercase() == sheet.to_lowercase());
        let found = self.cells(index, grid, (own, shift), resized, moved)?;
        for (kind, part) in beside::parts(draft, &name)? {
            for text in beside::texts(draft, kind, &part)? {
                // Some of these can't be read as XML, and none of them is written.
                if matches!(kind, "ctrlProp" | "vmlDrawing")
                    && self.formula(&text, Some(own))?.text != text
                {
                    return Err(CONTROL);
                }
            }
            if matches!(kind, "table" | "drawing") {
                draft.change(&part, |xml, out| {
                    let mut all = beside::held(xml, kind).into_iter();
                    all.try_for_each(|held| self.rewrite(xml, (kind, &held), own, out))
                })?;
            }
        }
        draft.change(&name, |xml, out| {
            self.write(xml, grid, shift, &found, out)?;
            let gone = match shift {
                Some(shift) => geometry(xml, grid, shift, out)?,
                None => Vec::new(),
            };
            let stays = |node: usize| {
                let at = xml.nodes[node].span.start;
                !gone.iter().any(|g| g.contains(&at))
            };
            for held in beside::held(xml, "sheet") {
                if stays(held.node) {
                    self.rewrite(xml, ("sheet", &held), own, out)?;
                }
            }
            let links = xml.descendants(0).filter(|&n| stays(n));
            for node in links.filter(|&n| xml.is(n, Ns::Sheet, "hyperlink")) {
                self.link(xml, node, out);
            }
            Ok(())
        })
    }

    /// A link to a place in the workbook. One that can't be read is left alone.
    fn link(&self, xml: &Xml, node: usize, out: &mut Splices) {
        let Some(place) = xml.find_attribute(node, Ns::None, "location") else {
            return;
        };
        if let Ok(found) = self.formula(&place.value, None)
            && found.text != place.value
        {
            let made = format!(" location=\"{}\"", escape(&found.text));
            out.replace(place.span.clone(), made);
        }
    }

    /// The new text of each formula cell that stays, by its place in the grid.
    fn cells(
        &self,
        index: usize,
        grid: &Grid,
        (own, shift): (&str, Option<Shift>),
        resized: &HashSet<String>,
        moved: &mut Moved,
    ) -> Result<BTreeMap<usize, String>, Refusal> {
        let mut found = BTreeMap::new();
        for (at, cell) in grid.cells.iter().enumerate() {
            let Some(formula) = &cell.formula else {
                continue;
            };
            let kept = shift.is_none_or(|s| placed(&s, cell).is_some());
            if matches!(formula.kind, Kind::Table(_)) {
                if shift.is_some() {
                    return Err(Refusal(
                        "the sheet holds a data table, which can't be moved yet",
                    ));
                }
                continue;
            }
            if !kept {
                // What it fills beyond would stay behind as if typed in.
                if let (Kind::Array(area), Some(shift)) = (formula.kind, shift)
                    && shift.rect(area).is_some()
                {
                    return Err(ACROSS);
                }
                continue;
            }
            let text = formula.text.as_deref().ok_or(FORMULA)?;
            let new = self.formula(text, Some(own))?;
            let point = (index, cell.row, cell.col);
            let changed = new.text != text;
            let moves = changed || shift.is_some();
            let placed = moves && positional(&new.text);
            if new.resized || placed || named(&new.text, resized) {
                if matches!(formula.kind, Kind::Array(_)) {
                    // All it fills would have to be worked out again.
                    return Err(Refusal("an array formula reads what would move"));
                }
                moved.doubtful.insert(point);
            }
            if changed {
                moved.texts.insert(point, new.text.clone());
            }
            found.insert(at, new.text);
        }
        Ok(found)
    }

    fn write(
        &self,
        xml: &Xml,
        grid: &Grid,
        shift: Option<Shift>,
        found: &BTreeMap<usize, String>,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let text = |at: &usize| {
            grid.cells[*at]
                .formula
                .as_ref()
                .and_then(|f| f.text.as_ref())
        };
        let changed = found.iter().any(|(at, new)| text(at) != Some(new));
        let renames = shift.is_none() && matches!(self.change, Recast::Rename(..));
        for (at, new) in found {
            let cell = &grid.cells[*at];
            let Some(formula) = &cell.formula else {
                continue;
            };
            let node = xml.child(cell.node, Ns::Sheet, "f").ok_or(UNREADABLE)?;
            let element = &xml.nodes[node];
            let p = element.prefix();
            match formula.kind {
                // Members of a group move apart, so each says its own.
                Kind::Shared | Kind::Master if (changed || shift.is_some()) && !renames => {
                    let made = format!("<{p}f>{}</{p}f>", escape(new));
                    out.replace(element.span.clone(), made);
                }
                // A name is the same for the whole group.
                Kind::Shared => {}
                _ => {
                    if text(at) != Some(new) {
                        out.replace(element.content.clone(), escape(new));
                    }
                    if let (Kind::Array(area), Some(shift)) = (formula.kind, shift) {
                        array(xml, node, area, shift, out)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// An array moves whole or not at all.
fn array(
    xml: &Xml,
    node: usize,
    area: Rect,
    shift: Shift,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let new = shift.rect(area).ok_or(ACROSS)?;
    let size = |r: Rect| (r.bottom - r.top, r.right - r.left);
    if size(new) != size(area) {
        return Err(ACROSS);
    }
    if new != area
        && let Some(own) = xml.find_attribute(node, Ns::None, "ref")
    {
        out.replace(own.span.clone(), format!(" ref=\"{}\"", new.name()));
    }
    Ok(())
}

pub(crate) fn placed(shift: &Shift, cell: &Cell) -> Option<(u32, u32)> {
    if shift.rows {
        Some((shift.place(cell.row)?, cell.col))
    } else {
        Some((cell.row, shift.place(cell.col)?))
    }
}

/// Whether the result hangs on where cells are, not only on what they hold.
fn positional(formula: &str) -> bool {
    let tokens = lexer::lex(formula).unwrap_or_default();
    tokens.windows(2).any(|w| {
        let names = ["ROW", "COLUMN", "ROWS", "COLUMNS", "CELL"];
        w[1].text == "(" && names.iter().any(|n| w[0].text.eq_ignore_ascii_case(n))
    })
}

fn named(formula: &str, names: &HashSet<String>) -> bool {
    let tokens = lexer::lex(formula).unwrap_or_default();
    !names.is_empty()
        && tokens
            .iter()
            .any(|t| names.contains(&t.text.to_lowercase()))
}

/// Whether an element of a chart holds a formula. `c15:sqref` names the cells of a series or a
/// label that somebody has filtered out.
pub(crate) fn in_chart(element: &Node) -> bool {
    let filtered = element.local() == "sqref" && element.ns == Ns::Other;
    element.local() == "f" || filtered
}

/// The chart parts, by their types.
pub(crate) fn charts(draft: &Draft) -> Result<Vec<String>, Refusal> {
    let types = draft.text("[Content_Types].xml")?;
    let xml = Xml::parse(&types, draft.parts)?;
    let names = xml.children(0).filter_map(|n| {
        let kind = xml.attribute(n, "ContentType")?;
        let chart = kind.ends_with("drawingml.chart+xml") || kind.contains("chartex+xml");
        let name = xml.attribute(n, "PartName").filter(|_| chart)?;
        Some(name.trim_start_matches('/').to_owned())
    });
    Ok(names.filter(|n| draft.has(n)).collect())
}

/// What stands on a sheet that this can't move.
pub(crate) fn movable(xml: &Xml, kinds: &[String]) -> Result<(), Refusal> {
    let whys = [
        ("table", "the sheet holds a table, which can't be moved yet"),
        (
            "pivotTable",
            "the sheet holds a pivot table, which can't be moved yet",
        ),
        (
            "comments",
            "the sheet holds comments, which can't be moved yet",
        ),
        (
            "vmlDrawing",
            "the sheet holds comments or controls, which can't be moved yet",
        ),
        (
            "queryTable",
            "the sheet holds an imported table, which can't be moved yet",
        ),
    ];
    for (kind, why) in whys {
        if kinds.iter().any(|k| k == kind) {
            return Err(Refusal(why));
        }
    }
    for node in xml.descendants(0) {
        let element = &xml.nodes[node];
        let held = match element.local() {
            "sortState" | "customSheetViews" | "dataConsolidate" | "scenarios" => true,
            // Newer rules and small charts keep their cells apart.
            "sqref" | "f" => element.ns == Ns::Other,
            _ => false,
        };
        if held || element.ns == Ns::Compatibility {
            let why = "the sheet holds something newer than this editor can move";
            return Err(Refusal(why));
        }
    }
    Ok(())
}

/// Every place outside the formulas where the moving sheet names its own cells.
/// Returns the stretches of the part that go altogether.
fn geometry(
    xml: &Xml,
    grid: &Grid,
    shift: Shift,
    out: &mut Splices,
) -> Result<Vec<std::ops::Range<usize>>, Refusal> {
    if grid.rows.iter().any(|r| !r.named) || grid.cells.iter().any(|c| !c.named) {
        return Err(Refusal("the sheet's cells don't say where they are"));
    }
    let mut gone = Vec::new();
    lines(xml, grid, shift, out, &mut gone)?;
    for node in xml.descendants(0) {
        let element = &xml.nodes[node];
        if element.ns != Ns::Sheet || gone.iter().any(|g| g.contains(&element.span.start)) {
            continue;
        }
        let set = |name: &str, value: Option<String>, out: &mut Splices| {
            if let (Some(own), Some(value)) = (xml.find_attribute(node, Ns::None, name), value) {
                out.replace(own.span.clone(), format!(" {name}=\"{value}\""));
            }
        };
        match element.local() {
            "dimension" | "autoFilter" | "hyperlink" | "mergeCell" => {
                let own = xml.attribute(node, "ref").and_then(Rect::parse);
                let Some(own) = own else { continue };
                let new = shift.rect(own);
                let single = |r: &Rect| (r.top, r.left) == (r.bottom, r.right);
                let merge = element.local() == "mergeCell";
                match new.filter(|r| !(merge && single(r))) {
                    Some(new) => set("ref", Some(new.name()), out),
                    None if element.local() == "dimension" => {
                        set("ref", Some("A1".to_owned()), out);
                    }
                    None => drop_node(xml, node, out, &mut gone),
                }
            }
            "conditionalFormatting" | "dataValidation" | "protectedRange" | "ignoredError" => {
                match squares(xml, node, "sqref", shift) {
                    Some(new) if new.is_empty() => drop_node(xml, node, out, &mut gone),
                    new => set("sqref", new, out),
                }
            }
            "selection" => {
                let new = squares(xml, node, "sqref", shift);
                let cell = cell(xml, node, "activeCell", shift);
                // Where nothing is left to select, the first cell is.
                let first =
                    |v: Option<String>| v.map(|v| if v.is_empty() { "A1".into() } else { v });
                set("sqref", first(new), out);
                set("activeCell", first(cell), out);
            }
            "sheetView" | "pane" => {
                let new = cell(xml, node, "topLeftCell", shift);
                set("topLeftCell", new.filter(|n| !n.is_empty()), out);
            }
            "brk" => {
                let list = xml.nodes[node].span.start;
                let rows = xml
                    .child(0, Ns::Sheet, "rowBreaks")
                    .is_some_and(|l| xml.nodes[l].span.contains(&list));
                if rows == shift.rows
                    && let Some(own) = number::<u32>(xml, node, "id")
                {
                    // It stands after the row or column it names.
                    match shift.place(own.max(1)) {
                        Some(new) => set("id", Some(new.to_string()), out),
                        None => drop_node(xml, node, out, &mut gone),
                    }
                }
            }
            "mergeCells" | "dataValidations" | "rowBreaks" | "colBreaks" => {
                // Counts are only hints, and some of what they count may go.
                for name in ["count", "manualBreakCount"] {
                    if let Some(own) = xml.find_attribute(node, Ns::None, name) {
                        out.replace(own.span.clone(), "");
                    }
                }
            }
            _ => {}
        }
    }
    emptied(xml, out, &gone);
    Ok(gone)
}

fn drop_node(xml: &Xml, node: usize, out: &mut Splices, gone: &mut Vec<std::ops::Range<usize>>) {
    let span = xml.nodes[node].span.clone();
    out.replace(span.clone(), "");
    gone.push(span);
}

/// A list that lost all it held would be one Excel repairs. Its tags go, around
/// what is gone already.
fn emptied(xml: &Xml, out: &mut Splices, gone: &[std::ops::Range<usize>]) {
    let lists = ["mergeCells", "dataValidations", "hyperlinks", "cols"];
    for name in lists.iter().chain(&["protectedRanges", "ignoredErrors"]) {
        let Some(list) = xml.child(0, Ns::Sheet, name) else {
            continue;
        };
        let element = &xml.nodes[list];
        let left = xml.children(list).any(|n| {
            let at = xml.nodes[n].span.start;
            !gone.iter().any(|g| g.contains(&at))
        });
        if left || element.empty {
            continue;
        }
        // The counts in the opening tag of these were dropped on their own.
        let counted = matches!(*name, "mergeCells" | "dataValidations");
        let open = element.span.start..element.content.start;
        let kept: Vec<_> = element
            .attributes
            .iter()
            .filter(|a| counted && (a.plain("count") || a.plain("manualBreakCount")))
            .map(|a| a.span.clone())
            .collect();
        let mut at = open.start;
        for span in kept {
            out.replace(at..span.start, "");
            at = span.end;
        }
        out.replace(at..open.end, "");
        out.replace(element.content.end..element.span.end, "");
    }
}

/// A list of ranges after the change; None if there is none to read.
fn squares(xml: &Xml, node: usize, name: &str, shift: Shift) -> Option<String> {
    let own = xml.attribute(node, name)?;
    let each = own.split_whitespace().map(Rect::parse);
    let each = each.collect::<Option<Vec<Rect>>>()?;
    let new = each.into_iter().filter_map(|r| shift.rect(r));
    Some(new.map(|r| r.name()).collect::<Vec<_>>().join(" "))
}

fn cell(xml: &Xml, node: usize, name: &str, shift: Shift) -> Option<String> {
    let own = Rect::parse(xml.attribute(node, name)?)?;
    Some(shift.rect(own).map_or(String::new(), |r| r.name()))
}

/// The rows, columns and cells themselves.
fn lines(
    xml: &Xml,
    grid: &Grid,
    shift: Shift,
    out: &mut Splices,
    gone: &mut Vec<std::ops::Range<usize>>,
) -> Result<(), Refusal> {
    let set = |node: usize, name: &str, value: String, out: &mut Splices| {
        if let Some(own) = xml.find_attribute(node, Ns::None, name) {
            out.replace(own.span.clone(), format!(" {name}=\"{value}\""));
        }
    };
    for row in &grid.rows {
        if shift.rows {
            match shift.place(row.number) {
                None if shift.insert => return Err(OFF),
                None => {
                    drop_node(xml, row.node, out, gone);
                    continue;
                }
                Some(new) if new == row.number => continue,
                Some(new) => set(row.node, "r", new.to_string(), out),
            }
        } else if let Some(hint) = xml.find_attribute(row.node, Ns::None, "spans") {
            // Only a hint, and a wrong one is worse than none.
            out.replace(hint.span.clone(), "");
        }
        for cell in &grid.cells[row.cells.clone()] {
            match placed(&shift, cell) {
                None if shift.insert => return Err(OFF),
                None => drop_node(xml, cell.node, out, gone),
                Some(at) if at == (cell.row, cell.col) => {}
                Some((row, col)) => set(cell.node, "r", address::name(row, col), out),
            }
        }
    }
    if shift.rows {
        return Ok(());
    }
    for (first, last, node) in super::layout::stretches(xml, grid)? {
        // One that reaches the last column still does.
        let span = shift.span(first, last).or_else(|| {
            let end = address::MAX_COL;
            let pushed = shift.insert && last + shift.count > end;
            pushed.then(|| (shift.place(first).unwrap_or(end + 1), end))
        });
        match span.filter(|s| s.0 <= s.1) {
            Some((first, last)) => {
                set(node, "min", first.to_string(), out);
                set(node, "max", last.to_string(), out);
            }
            None => drop_node(xml, node, out, gone),
        }
    }
    Ok(())
}

/// Pictures and charts keep to the cells they stand over.
pub(crate) fn anchors(draft: &mut Draft, name: &str, shift: Shift) -> Result<(), Refusal> {
    draft.change(name, |xml, out| {
        let wanted = if shift.rows { "row" } else { "col" };
        for node in xml.descendants(0) {
            if !matches!(xml.nodes[node].local(), "from" | "to") {
                continue;
            }
            for child in xml.children(node) {
                let element = &xml.nodes[child];
                if element.local() != wanted {
                    continue;
                }
                let at: u32 = element.text.trim().parse().map_err(|_| UNREADABLE)?;
                // These count from nought.
                let new = match shift.place(at + 1) {
                    Some(new) => new - 1,
                    None if shift.insert => return Err(OFF),
                    None => shift.at - 1,
                };
                if new != at {
                    out.replace(element.content.clone(), new.to_string());
                }
            }
        }
        Ok(())
    })
}
