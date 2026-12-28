//! Formats of cells, widths, heights and merged cells: changes to one sheet
//! that move nothing.

use super::model::{listed, number};
use super::styles::attributed;
use crate::{
    Refusal,
    sheet::{
        CellContent,
        address::{MAX_COL, MAX_ROW, Rect, column, row},
        grid::Grid,
        write::{self, Added, New},
    },
    xml::{Ns, Splices, Xml},
};
use std::collections::BTreeMap;

const COLUMNS: Refusal = Refusal("the sheet's columns are unreadable");
pub(crate) const RANGE: Refusal = Refusal("the range isn't one of cells");

/// `3:5` or `3`, as rows from one, or the same in letters as columns.
pub(crate) fn lines(text: &str, rows: bool) -> Result<(u32, u32), Refusal> {
    let text = text.replace('$', "");
    let (first, last) = text.split_once(':').unwrap_or((&text, &text));
    let read = |t: &str| if rows { row(t) } else { column(t) };
    let wrong = Refusal(if rows {
        "the rows aren't written as 3:5"
    } else {
        "the columns aren't written as B:D"
    });
    let (a, b) = (read(first).ok_or(wrong)?, read(last).ok_or(wrong)?);
    Ok((a.min(b), a.max(b)))
}

/// Gives the cells of a range new styles. `new` says which style a style
/// becomes, and `had` what a cell that isn't there would show.
pub(crate) fn restyle(
    xml: &Xml,
    grid: &Grid,
    rect: Rect,
    had: &dyn Fn(u32, u32) -> u32,
    new: &BTreeMap<u32, u32>,
    out: &mut Splices,
) -> Result<Vec<(u32, u32, u32)>, Refusal> {
    let mut added = Added::new();
    let mut made = Vec::new();
    for row in rect.top..=rect.bottom {
        for col in rect.left..=rect.right {
            let found = grid.find(row, col);
            let old = found.map_or_else(|| had(row, col), |i| grid.cells[i].style);
            let style = new.get(&old).copied().unwrap_or(old);
            if style == old {
                continue;
            }
            made.push((row, col, style));
            let Some(index) = found else {
                added.entry(row).or_default().push(New {
                    col,
                    style,
                    content: CellContent::Empty,
                });
                continue;
            };
            let node = grid.cells[index].node;
            let set = format!(" s=\"{style}\"");
            match xml.find_attribute(node, Ns::None, "s") {
                Some(own) => out.replace(own.span.clone(), set),
                None => {
                    let element = &xml.nodes[node];
                    let at = element.span.start + 1 + element.qname.len();
                    out.replace(at..at, set);
                }
            }
        }
    }
    write::add(xml, grid, &added, out)?;
    Ok(made)
}

/// The first and last of each stretch of columns the sheet lists, with its
/// element. Each has to be one of the sheet's, and none may be in two.
pub(crate) fn stretches(xml: &Xml, grid: &Grid) -> Result<Vec<(u32, u32, usize)>, Refusal> {
    let mut found: Vec<(u32, u32, usize)> = Vec::new();
    for node in listed(xml, "cols", "col") {
        let ends = (number(xml, node, "min"), number(xml, node, "max"));
        let (Some(first), Some(last)) = ends else {
            return Err(COLUMNS);
        };
        found.push((first, last, node));
    }
    let sound =
        |&(first, last, _): &(u32, u32, usize)| (1..=last).contains(&first) && last <= MAX_COL;
    let mut sorted = found.clone();
    sorted.sort_unstable();
    let apart = sorted.windows(2).all(|w| w[0].1 < w[1].0);
    if grid.columns_doubtful || !found.iter().all(sound) || !apart {
        return Err(COLUMNS);
    }
    Ok(found)
}

/// Sets columns' width. The list is written again: a stretch that is only
/// partly meant is cut.
pub(crate) fn widths(
    xml: &Xml,
    grid: &Grid,
    (first, last): (u32, u32),
    width: Option<f64>,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let mut own = stretches(xml, grid)?;
    if !width.iter().all(|w| (0.0..=255.0).contains(w)) {
        return Err(Refusal("the width isn't between 0 and 255"));
    }
    let list = xml.child(0, Ns::Sheet, "cols");
    let p = xml.nodes[0].prefix();
    let sets = [
        ("width", width.map(|w| w.to_string())),
        ("customWidth", width.map(|_| "1".to_owned())),
    ];
    let mut made: Vec<(u32, String)> = Vec::new();
    let mut free = first;
    own.sort_unstable();
    for (low, high, node) in own {
        // In front of what is meant, inside it and after it.
        let cuts = [
            (low, high.min(first - 1), false),
            (low.max(first), high.min(last), true),
            (low.max(last + 1), high, false),
        ];
        for (from, to, meant) in cuts.into_iter().filter(|c| c.0 <= c.1) {
            let mut all = vec![
                ("min", Some(from.to_string())),
                ("max", Some(to.to_string())),
            ];
            if meant {
                if free < from {
                    made.push((free, plain(p, free, from - 1, width)));
                }
                free = to + 1;
                all.extend(sets.clone());
            }
            made.push((from, format!("<{p}col{}/>", attributed(xml, node, &all))));
        }
    }
    if free <= last {
        made.push((free, plain(p, free, last, width)));
    }
    made.sort_by_key(|m| m.0);
    let inner: String = made.into_iter().map(|m| m.1).collect();
    let made = if inner.is_empty() {
        inner
    } else {
        let declared = list.map(|list| xml.declared(list)).unwrap_or_default();
        format!("<{p}cols{declared}>{inner}</{p}cols>")
    };
    match list {
        Some(list) => out.replace(xml.nodes[list].span.clone(), made),
        None => {
            let at = xml.nodes[grid.data].span.start;
            out.replace(at..at, made);
        }
    }
    Ok(())
}

fn plain(p: &str, first: u32, last: u32, width: Option<f64>) -> String {
    width.map_or(String::new(), |width| {
        format!("<{p}col min=\"{first}\" max=\"{last}\" width=\"{width}\" customWidth=\"1\"/>")
    })
}

pub(crate) fn heights(
    xml: &Xml,
    grid: &Grid,
    (first, last): (u32, u32),
    height: Option<f64>,
    out: &mut Splices,
) -> Result<(), Refusal> {
    if last - first >= 10_000 {
        return Err(Refusal("too many rows at once"));
    }
    if !height.iter().all(|h| (0.0..=409.5).contains(h)) {
        return Err(Refusal("the height isn't between 0 and 409.5"));
    }
    let sets = [
        ("ht", height.map(|h| h.to_string())),
        ("customHeight", height.map(|_| "1".to_owned())),
    ];
    let p = xml.nodes[grid.data].prefix();
    let mut appended = String::new();
    for number in first..=last {
        let found = grid.rows.binary_search_by_key(&number, |r| r.number);
        let after = match found {
            Ok(at) => {
                let node = grid.rows[at].node;
                let element = &xml.nodes[node];
                let end = if element.empty {
                    element.span.end - 2
                } else {
                    element.content.start - 1
                };
                let from = element.span.start + 1 + element.qname.len();
                out.replace(from..end, attributed(xml, node, &sets));
                continue;
            }
            Err(after) => after,
        };
        let Some(height) = height else { continue };
        let row = format!("<{p}row r=\"{number}\" ht=\"{height}\" customHeight=\"1\"/>");
        match grid.rows.get(after) {
            Some(next) if next.named => {
                let at = xml.nodes[next.node].span.start;
                out.replace(at..at, row);
            }
            Some(_) => return Err(Refusal("the sheet's cells are out of order")),
            None => appended += &row,
        }
    }
    if !appended.is_empty() {
        crate::draft::append(xml, grid.data, &appended, out);
    }
    Ok(())
}

pub(crate) fn overlap(a: &Rect, b: &Rect) -> bool {
    a.top <= b.bottom && b.top <= a.bottom && a.left <= b.right && b.left <= a.right
}

pub(crate) fn merge(xml: &Xml, grid: &Grid, rect: Rect, out: &mut Splices) -> Result<(), Refusal> {
    if (rect.top, rect.left) == (rect.bottom, rect.right) {
        return Err(Refusal("one cell alone can't be merged"));
    }
    if grid.merges.iter().any(|m| overlap(m, &rect)) {
        return Err(Refusal("some of those cells are merged already"));
    }
    let mut held = grid.cells.iter().filter(|c| rect.holds(c.row, c.col));
    if held.any(|c| {
        (c.row, c.col) != (rect.top, rect.left) && (c.value.is_some() || c.formula.is_some())
    }) {
        return Err(Refusal("only the first of merged cells may hold something"));
    }
    let p = xml.nodes[0].prefix();
    let made = format!("<{p}mergeCell ref=\"{}\"/>", rect.name());
    if let Some(list) = xml.child(0, Ns::Sheet, "mergeCells") {
        if let Some(count) = xml.find_attribute(list, Ns::None, "count") {
            let now = listed(xml, "mergeCells", "mergeCell").len() + 1;
            out.replace(count.span.clone(), format!(" count=\"{now}\""));
        }
        crate::draft::append(xml, list, &made, out);
        return Ok(());
    }
    let before = [
        "sheetData",
        "sheetCalcPr",
        "sheetProtection",
        "protectedRanges",
        "scenarios",
        "autoFilter",
        "sortState",
        "dataConsolidate",
        "customSheetViews",
    ];
    let place = |&n: &usize| before.iter().any(|b| xml.is(n, Ns::Sheet, b));
    let last = xml.children(0).filter(place).last().unwrap_or(grid.data);
    let at = xml.nodes[last].span.end;
    let made = format!("<{p}mergeCells count=\"1\">{made}</{p}mergeCells>");
    out.replace(at..at, made);
    Ok(())
}

pub(crate) fn unmerge(xml: &Xml, rect: Rect, out: &mut Splices) -> Result<(), Refusal> {
    let all = listed(xml, "mergeCells", "mergeCell");
    let inside = |&&n: &&usize| {
        let own = xml.attribute(n, "ref").and_then(Rect::parse);
        own.is_some_and(|o| rect.holds(o.top, o.left) && rect.holds(o.bottom, o.right))
    };
    let gone: Vec<usize> = all.iter().filter(inside).copied().collect();
    let list = xml.child(0, Ns::Sheet, "mergeCells");
    let Some(list) = list.filter(|_| !gone.is_empty()) else {
        return Err(Refusal("no merged cells are there"));
    };
    if gone.len() == all.len() {
        out.replace(xml.nodes[list].span.clone(), "");
        return Ok(());
    }
    if let Some(count) = xml.find_attribute(list, Ns::None, "count") {
        let now = all.len() - gone.len();
        out.replace(count.span.clone(), format!(" count=\"{now}\""));
    }
    for node in gone {
        out.replace(xml.nodes[node].span.clone(), "");
    }
    Ok(())
}

/// A bounded range such as `B2:C5`.
pub(crate) fn range(text: &str) -> Result<Rect, Refusal> {
    let found = Rect::parse(text).ok_or(RANGE)?;
    (found.bottom <= MAX_ROW && found.right <= MAX_COL)
        .then_some(found)
        .ok_or(RANGE)
}
