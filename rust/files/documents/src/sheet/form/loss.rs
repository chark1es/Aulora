//! What goes with rows, columns or a whole sheet: see [`Loss`].

use super::{SheetEdit, layout, model::listed};
use crate::{
    Refusal,
    loss::Loss,
    parts::Parts,
    sheet::{
        address::{MAX_COL, MAX_ROW, Rect},
        book::{self, Book},
        grid::{Cell, Grid},
    },
    xml::{Ns, Xml},
};
use std::collections::BTreeSet;

const WHOLE: Rect = Rect {
    top: 1,
    left: 1,
    bottom: MAX_ROW,
    right: MAX_COL,
};

/// The sheet and the part of it that goes.
fn gone(edit: &SheetEdit) -> Result<Option<(&str, Rect)>, Refusal> {
    Ok(match edit {
        SheetEdit::RemoveSheet { sheet } => Some((sheet, WHOLE)),
        SheetEdit::RemoveRows { sheet, rows } => {
            let (top, bottom) = layout::lines(rows, true)?;
            Some((
                sheet,
                Rect {
                    top,
                    bottom,
                    ..WHOLE
                },
            ))
        }
        SheetEdit::RemoveColumns { sheet, columns } => {
            let (left, right) = layout::lines(columns, false)?;
            Some((
                sheet,
                Rect {
                    left,
                    right,
                    ..WHOLE
                },
            ))
        }
        _ => None,
    })
}

/// A part of the workbook that numbers what cells have: texts, or formats.
struct Shelf(Option<String>);

impl Shelf {
    fn read(parts: &Parts, main: &str, kind: &str) -> Result<Self, Refusal> {
        let part = parts.linked(main, kind)?;
        Ok(Self(part.map(|part| parts.text(part)).transpose()?))
    }

    fn xml(&self, parts: &Parts) -> Result<Option<Xml<'_>>, Refusal> {
        let source = self.0.as_deref();
        source.map(|source| Xml::parse(source, parts)).transpose()
    }
}

fn source<'x>(xml: &'x Xml, node: Option<&usize>) -> &'x str {
    node.map_or("", |&n| &xml.source[xml.nodes[n].span.clone()])
}

/// What a cell holds and how it looks. The stored result of a formula changes with other
/// cells and doesn't count.
fn cell(xml: &Xml, cell: &Cell, texts: &[&str], looks: &[&str], loss: &mut Loss) {
    let formula = xml.child(cell.node, Ns::Sheet, "f");
    let holds = match formula {
        Some(formula) => source(xml, Some(&formula)),
        None => source(xml, Some(&cell.node)),
    };
    loss.text(format!("{}:{} {holds}", cell.row, cell.col));
    loss.text(*looks.get(cell.style as usize).unwrap_or(&""));
    // The text itself is elsewhere, and can be another one with the same number.
    if formula.is_none() && xml.attribute(cell.node, "t") == Some("s") {
        let number = xml.child(cell.node, Ns::Sheet, "v");
        let number = number.and_then(|v| xml.nodes[v].text.trim().parse::<usize>().ok());
        loss.text(*number.and_then(|n| texts.get(n)).unwrap_or(&""));
    }
}

/// Everything else that is about some of these cells, such as a link or a rule.
fn beside(xml: &Xml, area: &Rect, loss: &mut Loss) {
    for node in xml.descendants(0) {
        let own = ["ref", "sqref"].iter().find_map(|name| {
            let of = !matches!(xml.nodes[node].local(), "dimension" | "selection" | "f");
            xml.attribute(node, name).filter(|_| of)
        });
        let mut areas = own.into_iter().flat_map(str::split_whitespace);
        // One that can't be read could be about anything.
        if areas.any(|text| Rect::parse(text).is_none_or(|own| layout::overlap(&own, area))) {
            loss.text(source(xml, Some(&node)));
        }
    }
}

/// How high the rows are that go, or how wide the columns.
fn sizes(xml: &Xml, grid: &Grid, area: &Rect, loss: &mut Loss) {
    let rows = grid.rows.iter();
    let rows = rows.filter(|row| (area.top..=area.bottom).contains(&row.number));
    for row in rows.filter(|_| area.right - area.left == MAX_COL - 1) {
        let said = xml.nodes[row.node].attributes.iter();
        let said = said.filter(|own| !own.plain("spans"));
        let said: String = said.map(|own| &xml.source[own.span.clone()]).collect();
        loss.text(format!("{}{said}", row.number));
    }
    if area.bottom - area.top == MAX_ROW - 1 {
        for node in listed(xml, "cols", "col") {
            let number = |name| {
                xml.attribute(node, name)
                    .and_then(|n| n.parse::<u32>().ok())
            };
            let ends = number("min").zip(number("max"));
            if ends.is_none_or(|(min, max)| min <= area.right && max >= area.left) {
                loss.text(source(xml, Some(&node)));
            }
        }
    }
}

pub(crate) fn loses(parts: &Parts, main: usize, edit: &SheetEdit) -> Result<Option<Loss>, Refusal> {
    let Some((name, area)) = gone(edit)? else {
        return Ok(None);
    };
    let book = Book::load(parts, main)?;
    let mut sheets = book.sheets.iter();
    let at = sheets.position(|sheet| sheet.name.to_lowercase() == name.to_lowercase());
    let Some(at) = at else { return Ok(None) };
    let mut loss = Loss::default();
    let grids = book::grids(parts, &book)?;
    let Some((part, _)) = &book.sheets[at].part else {
        let why = "a sheet that is a chart can only be removed from the newest version";
        return Err(Refusal(why));
    };
    let main = parts.name(main);
    let (texts, looks) = (
        Shelf::read(parts, &main, "sharedStrings")?,
        Shelf::read(parts, &main, "styles")?,
    );
    let (texts, looks) = (texts.xml(parts)?, looks.xml(parts)?);
    let texts: Vec<&str> = texts.as_ref().map_or_else(Vec::new, |xml| {
        let items = xml.children(0).filter(|&n| xml.is(n, Ns::Sheet, "si"));
        items.map(|n| source(xml, Some(&n))).collect()
    });
    let looks: Vec<&str> = looks.as_ref().map_or_else(Vec::new, |xml| {
        let all = listed(xml, "cellXfs", "xf");
        all.iter().map(|n| source(xml, Some(n))).collect()
    });
    if let Some((xml, grid)) = &grids[at] {
        let cells = grid.cells.iter();
        for one in cells.filter(|cell| area.holds(cell.row, cell.col)) {
            cell(xml, one, &texts, &looks, &mut loss);
        }
        sizes(xml, grid, &area, &mut loss);
        if area == WHOLE {
            let data = &xml.nodes[grid.data].span;
            loss.text(&xml.source[..data.start]);
            loss.text(&xml.source[data.end..]);
        } else {
            beside(xml, &area, &mut loss);
        }
    }
    if area == WHOLE {
        // Pictures, charts, comments and tables.
        loss.around(parts, &parts.name(*part), &mut BTreeSet::new())?;
    }
    Ok(Some(loss))
}
