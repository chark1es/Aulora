//! Cells whose text looks one way in one part and another way in the next. A new text takes the
//! place of all of it, in one look, so whoever changes such a cell should know that before.

use super::{address, book};
use crate::{
    Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};
use std::collections::HashMap;

/// How a text says that it looks, apart from its cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dress {
    /// The look of each part as the file writes it, and its letters. Parts beside each other with the
    /// same look are one.
    pub parts: Vec<(String, String)>,
    /// Whether two parts look differently.
    pub differs: bool,
}

/// None if no part of the text says anything.
fn dress(xml: &Xml, item: usize) -> Option<Dress> {
    let runs = xml.children(item).filter(|&n| xml.is(n, Ns::Sheet, "r"));
    let filled = runs.filter_map(|run| {
        let text = xml.child(run, Ns::Sheet, "t")?;
        let text = xml.nodes[text].text.as_str();
        let look = xml.child(run, Ns::Sheet, "rPr");
        let look = look.map_or("", |n| &xml.source[xml.nodes[n].span.clone()]);
        (!text.is_empty()).then_some((look, text))
    });
    let runs: Vec<(&str, &str)> = filled.collect();
    if runs.iter().all(|(look, _)| look.is_empty()) {
        return None;
    }
    let mut parts: Vec<(String, String)> = Vec::new();
    for (look, text) in runs {
        match parts.last_mut().filter(|last| last.0 == look) {
            Some(last) => last.1.push_str(text),
            None => parts.push((look.to_owned(), text.to_owned())),
        }
    }
    let differs = parts.len() > 1;
    Some(Dress { parts, differs })
}

/// The numbers of such texts among those that all sheets share.
fn shared(parts: &Parts, main: &str) -> Result<HashMap<usize, Dress>, Refusal> {
    let Some(part) = parts.linked(main, "sharedStrings")? else {
        return Ok(HashMap::new());
    };
    let source = parts.text(part)?;
    // Most workbooks have none, and the texts can be many.
    if !source.contains("rPr") {
        return Ok(HashMap::new());
    }
    let xml = Xml::parse(&source, parts)?;
    let items = xml.children(0).filter(|&n| xml.is(n, Ns::Sheet, "si"));
    let found = items.enumerate();
    Ok(found
        .filter_map(|(at, item)| Some((at, dress(&xml, item)?)))
        .collect())
}

fn cells(xml: &Xml, shared: &HashMap<usize, Dress>) -> HashMap<String, Dress> {
    let mut found = HashMap::new();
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
                _ if own("f").is_some() => None,
                Some("s") => {
                    let number =
                        own("v").and_then(|n| xml.nodes[n].text.trim().parse::<usize>().ok());
                    number.and_then(|number| shared.get(&number).cloned())
                }
                Some("inlineStr") => own("is").and_then(|item| dress(xml, item)),
                _ => None,
            };
            if let Some(is) = is {
                found.insert(address::name(row, col), is);
            }
        }
    }
    found
}

/// All cells with a text that says itself how it looks, by their addresses, for each sheet in the
/// workbook's order.
pub(crate) fn dressed(parts: &Parts, main: usize) -> Result<Vec<HashMap<String, Dress>>, Refusal> {
    let name = parts.name(main);
    let source = parts.text(main)?;
    let sheets = book::sheets(parts, &name, &Xml::parse(&source, parts)?)?;
    let shared = shared(parts, &name)?;
    let each = sheets.iter().map(|sheet| {
        let Some((_, text)) = &sheet.part else {
            return Ok(HashMap::new());
        };
        let may = !shared.is_empty() || (text.contains("inlineStr") && text.contains("rPr"));
        if !may {
            return Ok(HashMap::new());
        }
        Ok(cells(&Xml::parse(text, parts)?, &shared))
    });
    each.collect()
}
