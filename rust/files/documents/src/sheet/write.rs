//! Splices that set cells and drop stored results in a worksheet's XML.

use super::{
    CellContent, address,
    grid::{Grid, ORDER, Row},
};
use crate::{
    Refusal,
    xml::{Ns, Splices, Xml, escape},
};
use std::collections::BTreeMap;

/// Attributes that describe a value, not the cell.
const VALUE_ATTRIBUTES: [&str; 4] = ["t", "cm", "vm", "ph"];

/// Excel reads `_xHHHH_` as a character, so a literal one has its `_` escaped.
fn literal(text: &str) -> String {
    let coded = |rest: &[u8]| {
        rest.len() >= 7
            && rest.starts_with(b"_x")
            && rest[2..6].iter().all(u8::is_ascii_hexdigit)
            && rest[6] == b'_'
    };
    let mut made = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        if coded(&text.as_bytes()[at..]) {
            made.push_str("_x005F_");
        } else {
            made.push(c);
        }
    }
    made
}

/// A number as Excel writes it: nought without a sign, and an exponent rather
/// than hundreds of digits. Either form reads back as the same value.
fn numeral(number: f64) -> String {
    let size = number.abs();
    if number == 0.0 {
        "0".to_owned()
    } else if !(1e-7..1e21).contains(&size) {
        format!("{number:E}")
    } else {
        number.to_string()
    }
}

/// The cell type and children that say `content`, with the sheet's prefix.
fn body(content: &CellContent, p: &str) -> (Option<&'static str>, String) {
    match content {
        CellContent::Number(n) => (None, format!("<{p}v>{}</{p}v>", numeral(*n))),
        CellContent::Bool(b) => (Some("b"), format!("<{p}v>{}</{p}v>", u8::from(*b))),
        CellContent::Formula(f) => (None, format!("<{p}f>{}</{p}f>", escape(f))),
        CellContent::Text(text) => {
            let edged = text.trim() != text;
            let space = if edged { " xml:space=\"preserve\"" } else { "" };
            let text = escape(&literal(text));
            let inner = format!("<{p}is><{p}t{space}>{text}</{p}t></{p}is>");
            (Some("inlineStr"), inner)
        }
        CellContent::Empty | CellContent::Error(_) => (None, String::new()),
    }
}

/// Put `inner` where an element's children are, opening it if it has none.
fn fill(xml: &Xml, node: usize, range: std::ops::Range<usize>, inner: String, out: &mut Splices) {
    let element = &xml.nodes[node];
    if element.empty {
        if !inner.is_empty() {
            let tail = element.span.end - 2..element.span.end;
            out.replace(tail, format!(">{inner}</{}>", element.qname));
        }
    } else {
        out.replace(range, inner);
    }
}

/// Give an existing cell new content, keeping its style and place.
pub(crate) fn set(xml: &Xml, cell: usize, content: &CellContent, out: &mut Splices) {
    let element = &xml.nodes[cell];
    let (kind, mut inner) = body(content, element.prefix());
    if let Some(kind) = kind {
        let after_name = element.span.start + 1 + element.qname.len();
        out.replace(after_name..after_name, format!(" t=\"{kind}\""));
    }
    for name in VALUE_ATTRIBUTES {
        if let Some(attribute) = xml.find_attribute(cell, Ns::None, name) {
            out.replace(attribute.span.clone(), "");
        }
    }
    if let Some(extensions) = xml.child(cell, Ns::Sheet, "extLst") {
        inner.push_str(&xml.source[xml.nodes[extensions].span.clone()]);
    }
    fill(xml, cell, element.content.clone(), inner, out);
}

/// Remove a cell's stored result, and the type that described it.
pub(crate) fn strip(xml: &Xml, cell: usize, out: &mut Splices) -> bool {
    let results = xml
        .children(cell)
        .filter(|&n| xml.is(n, Ns::Sheet, "v") || xml.is(n, Ns::Sheet, "is"));
    let results: Vec<usize> = results.collect();
    for &result in &results {
        out.replace(xml.nodes[result].span.clone(), "");
    }
    let kind = xml.find_attribute(cell, Ns::None, "t");
    if let Some(kind) = kind.filter(|_| !results.is_empty()) {
        out.replace(kind.span.clone(), "");
    }
    !results.is_empty()
}

/// A cell that the sheet doesn't have yet.
pub(crate) struct New {
    pub col: u32,
    pub style: u32,
    pub content: CellContent,
}

/// New cells by row, each row's in column order.
pub(crate) type Added = BTreeMap<u32, Vec<New>>;

fn element(row: u32, new: &New, p: &str) -> String {
    let (kind, inner) = body(&new.content, p);
    let mut made = format!("<{p}c r=\"{}\"", address::name(row, new.col));
    if new.style != 0 {
        made = format!("{made} s=\"{}\"", new.style);
    }
    if let Some(kind) = kind {
        made = format!("{made} t=\"{kind}\"");
    }
    if inner.is_empty() {
        format!("{made}/>")
    } else {
        format!("{made}>{inner}</{p}c>")
    }
}

/// A row's stated column spans, merged so that few are left to look through.
fn spans(stated: Option<&str>) -> Option<Vec<(u32, u32)>> {
    let ends = stated?.split_whitespace().filter_map(|span| {
        let (first, last) = span.split_once(':')?;
        Some((first.parse().ok()?, last.parse().ok()?))
    });
    let mut ends: Vec<(u32, u32)> = ends.collect();
    ends.sort_unstable();
    ends.dedup_by(|next, last| {
        let joined = next.0 <= last.1.saturating_add(1);
        if joined {
            last.1 = last.1.max(next.1);
        }
        joined
    });
    ends.truncate(64);
    Some(ends)
}

/// Add cells to a row the sheet already has.
fn into_row(
    xml: &Xml,
    grid: &Grid,
    row: &Row,
    new: &[New],
    out: &mut Splices,
) -> Result<(), Refusal> {
    let node = &xml.nodes[row.node];
    let cells = &grid.cells[row.cells.clone()];
    let spans = spans(xml.attribute(row.node, "spans"));
    let outside = |col: u32| {
        spans
            .as_ref()
            .is_some_and(|spans| !spans.iter().any(|(a, b)| (*a..=*b).contains(&col)))
    };
    // The attribute is only a hint, and a wrong one is worse than none.
    if new.iter().any(|n| outside(n.col)) {
        let hint = xml.find_attribute(row.node, Ns::None, "spans");
        out.replace(hint.map_or(0..0, |a| a.span.clone()), "");
    }
    let mut appended = String::new();
    for cell in new {
        let made = element(row.number, cell, node.prefix());
        match cells.iter().find(|c| c.col > cell.col) {
            Some(next) if next.named => {
                let at = xml.nodes[next.node].span.start;
                out.replace(at..at, made);
            }
            Some(_) => return Err(ORDER),
            None => appended.push_str(&made),
        }
    }
    if !appended.is_empty() {
        let extensions = xml.child(row.node, Ns::Sheet, "extLst");
        let at = extensions.map_or(node.content.end, |n| xml.nodes[n].span.start);
        fill(xml, row.node, at..at, appended, out);
    }
    Ok(())
}

pub(crate) fn add(xml: &Xml, grid: &Grid, added: &Added, out: &mut Splices) -> Result<(), Refusal> {
    let data = &xml.nodes[grid.data];
    let p = data.prefix();
    let mut appended = String::new();
    for (&number, new) in added {
        let found = grid.rows.binary_search_by_key(&number, |r| r.number);
        let after = match found {
            Ok(row) => {
                into_row(xml, grid, &grid.rows[row], new, out)?;
                continue;
            }
            Err(after) => grid.rows.get(after),
        };
        let cells: String = new.iter().map(|n| element(number, n, p)).collect();
        let row = format!("<{p}row r=\"{number}\">{cells}</{p}row>");
        match after {
            Some(next) if next.named => {
                let at = xml.nodes[next.node].span.start;
                out.replace(at..at, row);
            }
            Some(_) => return Err(ORDER),
            None => appended.push_str(&row),
        }
    }
    if !appended.is_empty() {
        let at = data.content.end;
        fill(xml, grid.data, at..at, appended, out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every magnitude, with digits that don't come out even.
    #[test]
    fn a_written_number_reads_back_exactly() {
        for exponent in -307..=307 {
            for digits in [1.0, 1.234_567_890_123_456_7, 9.999_999_999_999_9, 1.0 / 3.0] {
                for number in [digits, -digits].map(|d| d * 10f64.powi(exponent)) {
                    let written = numeral(number);
                    assert_eq!(written.parse::<f64>(), Ok(number), "{written}");
                    assert!(written.len() <= 32, "{written}");
                }
            }
        }
    }
}
