//! Cells whose text looks one way in one part and another way in the next. A new text takes the
//! place of all of it, in one look, so whoever changes such a cell should know that before.

use super::{address, book};
use crate::{
    Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};
use std::collections::HashSet;

/// Whether two parts of a text say that they look differently.
fn differs(xml: &Xml, item: usize) -> bool {
    let runs = xml.children(item).filter(|&n| xml.is(n, Ns::Sheet, "r"));
    let filled = |&run: &usize| {
        let text = xml.child(run, Ns::Sheet, "t");
        text.is_some_and(|n| !xml.nodes[n].text.is_empty())
    };
    let mut looks = runs.filter(filled).map(|run| {
        let look = xml.child(run, Ns::Sheet, "rPr");
        look.map_or("", |n| &xml.source[xml.nodes[n].span.clone()])
    });
    let first = looks.next();
    looks.any(|look| Some(look) != first)
}

/// The numbers of such texts among those that all sheets share.
fn shared(parts: &Parts, main: &str) -> Result<HashSet<usize>, Refusal> {
    let Some(part) = parts.linked(main, "sharedStrings")? else {
        return Ok(HashSet::new());
    };
    let source = parts.text(part)?;
    // Most workbooks have none, and the texts can be many.
    if !source.contains("rPr") {
        return Ok(HashSet::new());
    }
    let xml = Xml::parse(&source, parts)?;
    let items = xml.children(0).filter(|&n| xml.is(n, Ns::Sheet, "si"));
    let found = items.enumerate().filter(|&(_, item)| differs(&xml, item));
    Ok(found.map(|(at, _)| at).collect())
}

fn cells(xml: &Xml, shared: &HashSet<usize>) -> HashSet<String> {
    let mut found = HashSet::new();
    let Some(data) = xml.child(0, Ns::Sheet, "sheetData") else {
        return found;
    };
    let mut row = 0;
    for line in xml.children(data).filter(|&n| xml.is(n, Ns::Sheet, "row")) {
        let stated = xml.attribute(line, "r").and_then(address::row);
        row = stated.unwrap_or(row + 1);
        let mut col = 0;
        for cell in xml.children(line).filter(|&n| xml.is(n, Ns::Sheet, "c")) {
            let stated = xml.attribute(cell, "r").and_then(address::parse);
            col = stated.map_or(col + 1, |at| at.1);
            let own = |name: &str| xml.child(cell, Ns::Sheet, name);
            let is = match xml.attribute(cell, "t") {
                _ if own("f").is_some() => false,
                Some("s") => {
                    let number =
                        own("v").and_then(|n| xml.nodes[n].text.trim().parse::<usize>().ok());
                    number.is_some_and(|number| shared.contains(&number))
                }
                Some("inlineStr") => own("is").is_some_and(|item| differs(xml, item)),
                _ => false,
            };
            if is {
                found.insert(address::name(row, col));
            }
        }
    }
    found
}

/// Their addresses, for each sheet in the workbook's order.
pub(crate) fn parted(parts: &Parts, main: usize) -> Result<Vec<HashSet<String>>, Refusal> {
    let name = parts.name(main);
    let source = parts.text(main)?;
    let sheets = book::sheets(parts, &name, &Xml::parse(&source, parts)?)?;
    let shared = shared(parts, &name)?;
    let each = sheets.iter().map(|sheet| {
        let Some((_, text)) = &sheet.part else {
            return Ok(HashSet::new());
        };
        let may = !shared.is_empty() || (text.contains("inlineStr") && text.contains("rPr"));
        if !may {
            return Ok(HashSet::new());
        }
        Ok(cells(&Xml::parse(text, parts)?, &shared))
    });
    each.collect()
}
