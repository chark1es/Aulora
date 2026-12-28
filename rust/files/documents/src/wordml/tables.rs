//! Tables: new ones, and rows and columns added and taken away. A row or column
//! that merged cells reach into is left alone.

use super::model::within;
use crate::{
    Refusal,
    word::{self, Body, Lock},
    xml::{Ns, Splices, Xml},
};

const MERGED: Refusal = Refusal("merged cells reach into that row or column");
const WRAPPED: Refusal = Refusal("a content control holds part of the table");
const CHANGED: Refusal = Refusal("the table changed since it was read");
const MOST_CELLS: usize = 10_000;
const MOST_COLUMNS: usize = 63;

pub(crate) struct Table<'a, 'x> {
    xml: &'a Xml<'x>,
    node: usize,
    p: &'a str,
    /// Each row's element and its cells'.
    pub rows: Vec<(usize, Vec<usize>)>,
}

/// What an element would take with it that something outside still needs, or
/// that this editor doesn't take away.
pub(crate) fn removable(xml: &Xml, node: usize) -> Result<(), Refusal> {
    let mut open: Vec<(&str, &str)> = Vec::new();
    let mut fields = 0i64;
    for n in xml.descendants(node) {
        if xml.nodes[n].ns != Ns::Word {
            continue;
        }
        let name = xml.nodes[n].local();
        match name {
            "ins" | "del" | "moveFrom" | "moveTo" | "cellIns" | "cellDel" | "cellMerge" => {
                return Err(Refusal("a tracked change is there"));
            }
            "footnoteReference" | "endnoteReference" => {
                return Err(Refusal("a footnote or endnote is there"));
            }
            "commentReference" => return Err(Refusal("a comment is there")),
            "sdt" => return Err(Refusal("a content control is there")),
            "sectPr" => return Err(SECTION),
            "fldChar" => match xml.own(n, "fldCharType") {
                Some("begin") => fields += 1,
                Some("end") => fields -= 1,
                _ => {}
            },
            _ => {}
        }
        // Each pair, such as a bookmark's, must be all inside.
        let id = xml.own(n, "id").unwrap_or_default();
        if let Some(kind) = name.strip_suffix("Start") {
            open.push((kind, id));
        } else if let Some(kind) = name.strip_suffix("End") {
            let start = open.iter().rposition(|o| *o == (kind, id));
            open.remove(start.ok_or(MARKED)?);
        }
        if fields < 0 {
            return Err(MARKED);
        }
    }
    let whole = open.is_empty() && fields == 0 && word::balanced(xml, node);
    whole.then_some(()).ok_or(MARKED)
}

pub(crate) const SECTION: Refusal = Refusal("a section of the document ends there");
const MARKED: Refusal = Refusal("a bookmark, comment or field starts or ends there");

impl<'a, 'x> Table<'a, 'x> {
    pub fn open(xml: &'a Xml<'x>, body: &Body, index: usize) -> Result<Self, Refusal> {
        let &(node, lock): &(usize, Lock) =
            body.tables.get(index).ok_or(Refusal("no such table"))?;
        if let Some(reason) = lock {
            return Err(Refusal(reason));
        }
        if xml.uncertain(node) {
            return Err(Refusal("the table holds markup this editor can't follow"));
        }
        let direct = |node: usize, name: &str| -> Result<Vec<usize>, Refusal> {
            let own: Vec<usize> = xml
                .children(node)
                .filter(|&n| xml.is(n, Ns::Word, name))
                .collect();
            (own.len() == within(xml, node, name).len())
                .then_some(own)
                .ok_or(WRAPPED)
        };
        let rows = direct(node, "tr")?.into_iter();
        let rows = rows.map(|row| -> Result<_, Refusal> { Ok((row, direct(row, "tc")?)) });
        Ok(Self {
            xml,
            node,
            p: xml.nodes[node].prefix(),
            rows: rows.collect::<Result<_, Refusal>>()?,
        })
    }

    fn property(&self, cell: usize, name: &str) -> Option<usize> {
        self.xml.path(cell, Ns::Word, &["tcPr", name])
    }

    fn source(&self, node: Option<usize>) -> &'x str {
        node.map_or("", |n| &self.xml.source[self.xml.nodes[n].span.clone()])
    }

    /// Whether a cell of the row is one of several shown as one, up or down.
    fn upright(&self, row: usize) -> bool {
        let mut cells = self.rows[row].1.iter();
        cells.any(|&c| self.property(c, "vMerge").is_some())
    }

    /// An empty cell like another: its properties and its first paragraph's, which
    /// may stand in a content control.
    fn blank(&self, like: usize) -> Result<String, Refusal> {
        let p = self.p;
        let props = self.xml.child(like, Ns::Word, "tcPr");
        let first = within(self.xml, like, "p").first().copied();
        let first = first.and_then(|n| self.xml.child(n, Ns::Word, "pPr"));
        // A section's end isn't the new cell's.
        if first.is_some_and(|n| self.xml.child(n, Ns::Word, "sectPr").is_some()) {
            return Err(SECTION);
        }
        Ok(format!(
            "<{p}tc>{}<{p}p>{}</{p}p></{p}tc>",
            self.source(props),
            self.source(first)
        ))
    }

    fn untracked(&self, node: Option<usize>) -> Result<(), Refusal> {
        let tracked = |n: usize| {
            let name = self.xml.nodes[n].local();
            matches!(
                name,
                "ins"
                    | "del"
                    | "moveFrom"
                    | "moveTo"
                    | "cellIns"
                    | "cellDel"
                    | "cellMerge"
                    | "trPrChange"
                    | "tcPrChange"
                    | "pPrChange"
            )
        };
        let held = node.is_some_and(|n| self.xml.descendants(n).any(tracked));
        let why = "the range crosses a tracked change";
        (!held).then_some(()).ok_or(Refusal(why))
    }

    fn seen(&self, seen: usize) -> Result<(), Refusal> {
        (self.rows.len() == seen).then_some(()).ok_or(CHANGED)
    }

    /// The row a new one at `row` is like.
    pub fn model_row(&self, row: usize) -> usize {
        row.min(self.rows.len().saturating_sub(1))
    }

    pub fn insert_row(&self, seen: usize, row: usize, out: &mut Splices) -> Result<(), Refusal> {
        self.seen(seen)?;
        if row > self.rows.len() || self.rows.is_empty() {
            return Err(Refusal("no such row"));
        }
        let like = self.model_row(row);
        if self.upright(like) || (row > 0 && self.upright(row - 1)) {
            return Err(MERGED);
        }
        let (node, cells) = &self.rows[like];
        self.untracked(Some(*node))?;
        let props = self.xml.child(*node, Ns::Word, "trPr");
        let cells = cells.iter().map(|&c| self.blank(c));
        let cells = cells.collect::<Result<String, Refusal>>()?;
        let p = self.p;
        let made = format!("<{p}tr>{}{cells}</{p}tr>", self.source(props));
        let span = &self.xml.nodes[*node].span;
        let at = if row == like { span.start } else { span.end };
        out.replace(at..at, made);
        Ok(())
    }

    pub fn remove_row(&self, seen: usize, row: usize, out: &mut Splices) -> Result<(), Refusal> {
        self.seen(seen)?;
        let (node, _) = self.rows.get(row).ok_or(Refusal("no such row"))?;
        if self.rows.len() == 1 {
            return Err(Refusal("the table's only row can't be removed"));
        }
        if self.upright(row) {
            return Err(MERGED);
        }
        removable(self.xml, *node)?;
        out.replace(self.xml.nodes[*node].span.clone(), "");
        Ok(())
    }

    /// The table's columns, if every row has a cell of its own in each.
    fn columns(&self, seen: usize) -> Result<Vec<usize>, Refusal> {
        let grid = self.xml.child(self.node, Ns::Word, "tblGrid");
        let grid = grid.into_iter().flat_map(|g| self.xml.children(g));
        let grid: Vec<usize> = grid
            .filter(|&n| self.xml.is(n, Ns::Word, "gridCol"))
            .collect();
        let widest = self.rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
        if widest != seen {
            return Err(CHANGED);
        }
        for (row, cells) in &self.rows {
            let shifted = ["gridBefore", "gridAfter"]
                .iter()
                .any(|n| self.xml.path(*row, Ns::Word, &["trPr", n]).is_some());
            let merged = cells.iter().any(|&c| {
                let marks = ["gridSpan", "vMerge", "hMerge"];
                marks.iter().any(|n| self.property(c, n).is_some())
            });
            if shifted || merged || cells.len() != grid.len() {
                return Err(MERGED);
            }
        }
        Ok(grid)
    }

    pub fn insert_column(&self, seen: usize, at: usize, out: &mut Splices) -> Result<(), Refusal> {
        let grid = self.columns(seen)?;
        if at > grid.len() || grid.is_empty() {
            return Err(Refusal("no such column"));
        }
        if grid.len() >= MOST_COLUMNS {
            return Err(Refusal("the table can't have more columns"));
        }
        let like = at.min(grid.len() - 1);
        let mut put = |node: usize, made: String| {
            let span = &self.xml.nodes[node].span;
            let place = if at == like { span.start } else { span.end };
            out.replace(place..place, made);
        };
        put(grid[like], self.source(Some(grid[like])).to_owned());
        for (_, cells) in &self.rows {
            self.untracked(Some(cells[like]))?;
            put(cells[like], self.blank(cells[like])?);
        }
        Ok(())
    }

    pub fn remove_column(&self, seen: usize, at: usize, out: &mut Splices) -> Result<(), Refusal> {
        let grid = self.columns(seen)?;
        let column = grid.get(at).ok_or(Refusal("no such column"))?;
        if grid.len() == 1 {
            return Err(Refusal("the table's only column can't be removed"));
        }
        out.replace(self.xml.nodes[*column].span.clone(), "");
        for (_, cells) in &self.rows {
            removable(self.xml, cells[at])?;
            out.replace(self.xml.nodes[cells[at]].span.clone(), "");
        }
        Ok(())
    }
}

/// A new table with lines round its cells, as wide as a letter's text. `declared`
/// is what its prefix needs where the table goes.
pub(crate) fn new(p: &str, declared: &str, rows: usize, columns: usize) -> Result<String, Refusal> {
    let sound = (1..=MOST_COLUMNS).contains(&columns) && rows >= 1;
    if !sound || rows.saturating_mul(columns) > MOST_CELLS {
        return Err(Refusal("a table can't have that many rows or columns"));
    }
    let width = 9360 / columns;
    let sides = ["top", "left", "bottom", "right", "insideH", "insideV"];
    let lines = sides.map(|side| {
        format!("<{p}{side} {p}val=\"single\" {p}sz=\"4\" {p}space=\"0\" {p}color=\"auto\"/>")
    });
    let grid = format!("<{p}gridCol {p}w=\"{width}\"/>").repeat(columns);
    let cell = format!(
        "<{p}tc><{p}tcPr><{p}tcW {p}w=\"{width}\" {p}type=\"dxa\"/></{p}tcPr><{p}p></{p}p></{p}tc>"
    );
    let row = format!("<{p}tr>{}</{p}tr>", cell.repeat(columns));
    Ok(format!(
        "<{p}tbl{declared}><{p}tblPr><{p}tblW {p}w=\"{}\" {p}type=\"dxa\"/><{p}tblBorders>{}</{p}tblBorders>\
         </{p}tblPr><{p}tblGrid>{grid}</{p}tblGrid>{}</{p}tbl>",
        width * columns,
        lines.concat(),
        row.repeat(rows)
    ))
}
