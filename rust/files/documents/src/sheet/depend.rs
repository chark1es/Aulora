//! What a set of changed cells makes stale: stored formula results, charts and
//! pivot caches.

use super::{
    address::{self, Rect},
    book::{Around, Book},
    filled,
    graph::{Graph, Point},
    grid::{Cell, Grid, Kind},
    resolve::Resolver,
};
use crate::{
    Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The cells being set, and for those that become formulas, their text.
pub(crate) type Set = BTreeMap<Point, Option<String>>;

#[derive(Default)]
pub(crate) struct Stale {
    /// Cells whose stored result no longer holds.
    pub cells: BTreeSet<Point>,
    pub parts: Vec<String>,
}

/// A chart or pivot cache and the formulas saying what it covers.
struct Consumer {
    part: String,
    formulas: Vec<String>,
}

fn charts(parts: &Parts) -> Result<Vec<Consumer>, Refusal> {
    let types = parts.text_of("[Content_Types].xml")?;
    let xml = Xml::parse(&types, parts)?;
    let names = xml.children(0).filter_map(|n| {
        let kind = xml.attribute(n, "ContentType")?;
        let chart = kind.ends_with("drawingml.chart+xml") || kind.contains("chartex+xml");
        chart.then(|| xml.attribute(n, "PartName")).flatten()
    });
    let mut found = Vec::new();
    for name in names {
        let Some(part) = parts.find(name.trim_start_matches('/')) else {
            continue;
        };
        let source = parts.text(part)?;
        let chart = Xml::parse(&source, parts)?;
        let formulas = chart.nodes.iter().filter(|n| n.local() == "f");
        found.push(Consumer {
            part: parts.name(part),
            formulas: formulas.map(|n| n.text.clone()).collect(),
        });
    }
    Ok(found)
}

fn quoted(sheet: &str) -> String {
    format!("'{}'", sheet.replace('\'', "''"))
}

/// Where a pivot cache takes its rows from, written as a formula.
fn source(xml: &Xml) -> Option<String> {
    let cache = xml.child(0, Ns::Sheet, "cacheSource")?;
    let from = xml.child(cache, Ns::Sheet, "worksheetSource")?;
    if xml.find_attribute(from, Ns::Link, "id").is_some() {
        return None;
    }
    if let Some(name) = xml.attribute(from, "name") {
        return Some(name.to_owned());
    }
    let area = Rect::parse(xml.attribute(from, "ref")?)?;
    let fixed = |row, col| format!("${}${row}", address::letters(col));
    let first = fixed(area.top, area.left);
    let last = fixed(area.bottom, area.right);
    let sheet = quoted(xml.attribute(from, "sheet")?);
    Some(format!("{sheet}!{first}:{last}"))
}

fn caches(parts: &Parts, main: usize) -> Result<Vec<Consumer>, Refusal> {
    let links = parts.links(&parts.name(main))?;
    let mut found = Vec::new();
    for link in links.iter().filter(|l| l.kind == "pivotCacheDefinition") {
        let Some(part) = link.target.as_deref().and_then(|t| parts.find(t)) else {
            continue;
        };
        let text = parts.text(part)?;
        let xml = Xml::parse(&text, parts)?;
        // A source that can't be read makes the cache doubtful.
        found.push(Consumer {
            part: parts.name(part),
            formulas: vec![source(&xml).unwrap_or_else(|| "#".to_owned())],
        });
    }
    Ok(found)
}

/// The cells a formula fills: its own, or its whole array.
fn outputs(sheet: usize, grid: &Grid, own: &Cell, fills: &[usize]) -> Vec<Point> {
    let point = |c: &Cell| (sheet, c.row, c.col);
    let mut found = vec![point(own)];
    found.extend(fills.iter().map(|&i| point(&grid.cells[i])));
    found
}

fn formulas(
    graph: &mut Graph,
    resolver: &mut Resolver,
    sheet: usize,
    grid: &Grid,
    set: &Set,
) -> Result<(), Refusal> {
    let mut fills: HashMap<usize, Vec<usize>> = HashMap::new();
    for (cell, owner) in filled(grid)? {
        fills.entry(owner).or_default().push(cell);
    }
    for (index, cell) in grid.cells.iter().enumerate() {
        let Some(formula) = &cell.formula else {
            continue;
        };
        if set.contains_key(&(sheet, cell.row, cell.col)) {
            continue;
        }
        let home = Some((sheet, cell.row, cell.col));
        let table = matches!(formula.kind, Kind::Table(_));
        let text = formula.text.as_deref().filter(|_| !table);
        let refs = text.and_then(|t| resolver.resolve(t, home));
        let fills = fills.get(&index).map_or(&[][..], Vec::as_slice);
        graph.add(outputs(sheet, grid, cell, fills), refs);
    }
    Ok(())
}

/// Every cell that could change: the ones being set and those formulas fill.
fn points(grids: &[Option<&Grid>], set: &Set) -> Result<Vec<Vec<(u32, u32)>>, Refusal> {
    let mut points = vec![Vec::new(); grids.len()];
    for (sheet, grid) in grids.iter().enumerate() {
        let Some(grid) = grid else { continue };
        let own = grid.cells.iter().filter(|c| c.formula.is_some());
        points[sheet].extend(own.map(|c| (c.row, c.col)));
        let fills = filled(grid)?;
        points[sheet].extend(
            fills
                .keys()
                .map(|&i| (grid.cells[i].row, grid.cells[i].col)),
        );
    }
    for &(sheet, row, col) in set.keys() {
        points[sheet].push((row, col));
    }
    Ok(points)
}

pub(crate) struct Workbook<'a> {
    pub parts: &'a Parts<'a>,
    pub main: usize,
    pub book: &'a Book,
    pub around: &'a Around,
    pub grids: Vec<Option<&'a Grid>>,
}

pub(crate) fn stale(workbook: &Workbook, set: &Set) -> Result<Stale, Refusal> {
    let Workbook { parts, book, .. } = workbook;
    let mut graph = Graph::new(points(&workbook.grids, set)?);
    let limit = parts.limits.references;
    let mut resolver = Resolver::new(book, &workbook.around.tables, limit);
    for (sheet, grid) in workbook.grids.iter().enumerate() {
        if let Some(grid) = grid {
            formulas(&mut graph, &mut resolver, sheet, grid, set)?;
        }
    }
    for (&(sheet, row, col), formula) in set {
        if let Some(formula) = formula {
            let refs = resolver.resolve(formula, Some((sheet, row, col)));
            graph.add(vec![(sheet, row, col)], refs);
        }
    }
    let cells = graph.readers.len();
    let mut consumers = charts(parts)?;
    consumers.extend(caches(parts, workbook.main)?);
    for consumer in &consumers {
        let mut refs = Some(Vec::new());
        for formula in &consumer.formulas {
            let found = resolver.resolve(formula, None);
            refs = refs.zip(found).map(|(mut all, found)| {
                all.extend(found);
                all
            });
        }
        graph.add(Vec::new(), refs);
    }
    graph.run(&set.keys().copied().collect::<Vec<_>>());
    let mut stale = Stale::default();
    for reader in graph.readers[..cells].iter().filter(|r| r.dirty) {
        stale.cells.extend(reader.outputs.iter().copied());
    }
    let dirty = consumers.into_iter().zip(&graph.readers[cells..]);
    stale.parts = dirty
        .filter(|(_, r)| r.dirty)
        .map(|(c, _)| c.part)
        .collect();
    Ok(stale)
}
