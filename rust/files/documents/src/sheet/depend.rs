//! What a set of changed cells makes stale: stored formula results, charts and
//! pivot caches.

use super::{
    address::{self, Rect},
    book::{Around, Book},
    filled,
    graph::{Graph, Point},
    grid::{Cell, Grid, Kind},
    resolve::{Refs, Resolver},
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

/// Past this many, everything is taken to depend rather than compared with each.
const MOST_REGIONS: usize = 64;

/// Areas whose cells can change without being cells we can name: where a spill
/// could reach, and array ranges with cells the sheet doesn't list.
struct Regions(Vec<(Rect, Point)>);

impl Regions {
    fn find(grids: &[Option<&Grid>]) -> Result<Self, Refusal> {
        let mut found = Vec::new();
        for (sheet, grid) in grids.iter().enumerate() {
            let Some(grid) = grid else { continue };
            let mut listed: HashMap<usize, u64> = HashMap::new();
            for owner in filled(grid)?.into_values() {
                *listed.entry(owner).or_default() += 1;
            }
            for (index, cell) in grid.cells.iter().enumerate() {
                let Some(formula) = &cell.formula else {
                    continue;
                };
                let (Kind::Array(area) | Kind::Table(area)) = formula.kind else {
                    continue;
                };
                let size =
                    u64::from(area.bottom - area.top + 1) * u64::from(area.right - area.left + 1);
                if formula.spills {
                    let onward = Rect {
                        bottom: address::MAX_ROW,
                        right: address::MAX_COL,
                        ..area
                    };
                    found.push((onward, (sheet, cell.row, cell.col)));
                } else if listed.get(&index).copied().unwrap_or(0) < size {
                    found.push((area, (sheet, cell.row, cell.col)));
                }
            }
        }
        Ok(Self(found))
    }

    /// `refs`, or None if they reach into one of these areas. An array
    /// formula's own area, the one `own` names, is left out: its cells are what
    /// it writes.
    fn judge(&self, refs: Option<Refs>, own: Option<Point>) -> Option<Refs> {
        let reaches = |(sheet, area): &(usize, Rect)| {
            self.0.iter().any(|(region, owner)| {
                Some(*owner) != own
                    && *sheet == owner.0
                    && area.top <= region.bottom
                    && region.top <= area.bottom
                    && area.left <= region.right
                    && region.left <= area.right
            })
        };
        refs.filter(|refs| self.0.len() <= MOST_REGIONS && !refs.iter().any(reaches))
    }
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
    if xml.uncertain(0) {
        return None;
    }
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
    regions: &Regions,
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
        // A blocked spill shows `#SPILL!` until whatever is in its way goes,
        // which can be a cell it never reads.
        let text = text.filter(|_| !formula.spills);
        let refs = text.and_then(|t| resolver.resolve(t, home));
        let fills = fills.get(&index).map_or(&[][..], Vec::as_slice);
        let refs = regions.judge(refs, Some((sheet, cell.row, cell.col)));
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
    let regions = Regions::find(&workbook.grids)?;
    for (sheet, grid) in workbook.grids.iter().enumerate() {
        if let Some(grid) = grid {
            formulas(&mut graph, &mut resolver, sheet, grid, set, &regions)?;
        }
    }
    for (&(sheet, row, col), formula) in set {
        if let Some(formula) = formula {
            let refs = resolver.resolve(formula, Some((sheet, row, col)));
            graph.add(vec![(sheet, row, col)], regions.judge(refs, None));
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
        graph.add(Vec::new(), regions.judge(refs, None));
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
