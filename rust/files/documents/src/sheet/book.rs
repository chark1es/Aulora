//! The workbook around the sheets: their order, names, tables, pivot tables,
//! shared strings and styles.

use super::{
    address::Rect,
    grid::{self, Given, Grid},
};
use crate::{
    Mark, Refusal,
    parts::Parts,
    xml::{Ns, Xml},
};
use std::collections::HashMap;

const UNREADABLE: Refusal = Refusal("the workbook is unreadable");

/// A worksheet's text, kept so that its tree can borrow it.
pub(crate) struct Source {
    pub name: String,
    pub id: String,
    /// The part, and its text, of a worksheet. Chart sheets have no cells.
    pub part: Option<(usize, String)>,
}

pub(crate) struct Table {
    pub sheet: usize,
    pub name: String,
    pub area: Rect,
    pub headers: u32,
    pub totals: u32,
    pub columns: Vec<String>,
    /// Columns whose totals cell the table's definition describes.
    pub totalled: Vec<bool>,
}

pub(crate) struct Name {
    /// The sheet the name is local to.
    pub sheet: Option<usize>,
    pub name: String,
    pub formula: String,
}

pub(crate) struct Book {
    pub sheets: Vec<Source>,
    pub names: Vec<Name>,
    pub strings: Vec<String>,
    /// Whether cells of each style stay editable on a protected sheet.
    pub unlocked: Vec<bool>,
    pub reserved: bool,
}

fn number(xml: &Xml, node: usize, attribute: &str, default: u32) -> u32 {
    let found = xml.attribute(node, attribute).and_then(|v| v.parse().ok());
    found.unwrap_or(default)
}

fn strings(parts: &Parts, main: &str) -> Result<Vec<String>, Refusal> {
    let Some(part) = parts.linked(main, "sharedStrings")? else {
        return Ok(Vec::new());
    };
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    // Cells name strings by position, which alternatives would change.
    if xml.uncertain(0) {
        return Err(UNREADABLE);
    }
    let items = xml.children(0).filter(|&n| xml.is(n, Ns::Sheet, "si"));
    Ok(items.map(|n| grid::string_item(&xml, n)).collect())
}

fn styles(parts: &Parts, main: &str) -> Result<Vec<bool>, Refusal> {
    let Some(part) = parts.linked(main, "styles")? else {
        return Ok(Vec::new());
    };
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    // With alternatives about, no style can be taken to unlock a cell.
    let list = xml
        .child(0, Ns::Sheet, "cellXfs")
        .filter(|_| !xml.uncertain(0));
    let formats = list.into_iter().flat_map(|l| xml.children(l));
    let unlocked = formats.map(|xf| {
        let protection = xml.child(xf, Ns::Sheet, "protection");
        let locked = protection.and_then(|p| xml.attribute(p, "locked"));
        matches!(locked, Some("0" | "false"))
    });
    Ok(unlocked.collect())
}

/// A list of the workbook's must read one way: a sheet or name among
/// alternatives would be missed when working out what an edit reaches.
fn whole(xml: &Xml, list: &str, item: &str) -> Result<(), Refusal> {
    let doubtful = xml
        .child(0, Ns::Sheet, list)
        .is_some_and(|n| xml.uncertain(n));
    if doubtful || xml.hides(0, Ns::Sheet, list) || xml.hides(0, Ns::Sheet, item) {
        return Err(UNREADABLE);
    }
    Ok(())
}

pub(super) fn sheets(parts: &Parts, main: &str, xml: &Xml) -> Result<Vec<Source>, Refusal> {
    let links = parts.links(main)?;
    let links: HashMap<&str, _> = links.iter().map(|l| (l.id.as_str(), l)).collect();
    let list = xml.child(0, Ns::Sheet, "sheets").ok_or(UNREADABLE)?;
    let mut found = Vec::new();
    for sheet in xml
        .children(list)
        .filter(|&n| xml.is(n, Ns::Sheet, "sheet"))
    {
        let name = xml.attribute(sheet, "name").ok_or(UNREADABLE)?;
        let id = xml
            .find_attribute(sheet, Ns::Link, "id")
            .ok_or(UNREADABLE)?;
        // Some workbooks list a macro module with no part at all.
        let link = match id.value.as_ref() {
            "" => None,
            id => Some(links.get(id).ok_or(UNREADABLE)?),
        };
        let part = if let Some(link) = link.filter(|l| l.kind == "worksheet") {
            let part = link.target.as_deref().and_then(|t| parts.find(t));
            let part = part.ok_or(Refusal("a worksheet is missing"))?;
            Some((part, parts.text(part)?))
        } else {
            None
        };
        found.push(Source {
            name: name.to_owned(),
            id: xml
                .attribute(sheet, "sheetId")
                .unwrap_or_default()
                .to_owned(),
            part,
        });
    }
    let mut used: Vec<usize> = found
        .iter()
        .filter_map(|s| s.part.as_ref().map(|p| p.0))
        .collect();
    used.sort_unstable();
    if used.windows(2).any(|w| w[0] == w[1]) {
        return Err(Refusal("a worksheet is listed twice"));
    }
    Ok(found)
}

/// What Excel wrote into a sheet when it was made: an attribute of its first element.
fn uid(text: &str) -> Option<String> {
    let start = text.find("worksheet")?;
    let open = &text[start..];
    let open = &open[..open.find('>')?];
    let (_, rest) = open.split_once(":uid=\"")?;
    Some(rest.split('"').next()?.to_owned())
}

/// What each sheet is known by, whatever its name becomes: its number in the workbook's list, and
/// what Excel wrote into it.
pub(crate) fn ids(parts: &Parts, main: usize) -> Result<Vec<Mark>, Refusal> {
    let name = parts.name(main);
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    whole(&xml, "sheets", "sheet")?;
    let sheets = sheets(parts, &name, &xml)?.into_iter();
    let marks = sheets.map(|sheet| Mark {
        made: sheet.part.as_ref().and_then(|(_, text)| uid(text)),
        number: sheet.id,
    });
    Ok(marks.collect())
}

fn names(xml: &Xml) -> Vec<Name> {
    let list = xml.child(0, Ns::Sheet, "definedNames");
    let names = list.into_iter().flat_map(|l| xml.children(l));
    let names = names.filter_map(|n| {
        Some(Name {
            sheet: xml
                .attribute(n, "localSheetId")
                .and_then(|s| s.parse().ok()),
            name: xml.attribute(n, "name")?.to_owned(),
            formula: xml.nodes[n].text.clone(),
        })
    });
    names.collect()
}

impl Book {
    pub fn load(parts: &Parts, main: usize) -> Result<Self, Refusal> {
        let name = parts.name(main);
        let source = parts.text(main)?;
        let xml = Xml::parse(&source, parts)?;
        if !xml.is(0, Ns::Sheet, "workbook") {
            return Err(UNREADABLE);
        }
        whole(&xml, "sheets", "sheet")?;
        whole(&xml, "definedNames", "definedName")?;
        // A reservation counts wherever it stands, among alternatives too.
        let mut sharing = xml
            .descendants(0)
            .filter(|&n| xml.is(n, Ns::Sheet, "fileSharing"));
        let reserved = sharing.any(|node| {
            ["reservationPassword", "hashValue"]
                .iter()
                .any(|a| xml.attribute(node, a).is_some())
        });
        Ok(Self {
            sheets: sheets(parts, &name, &xml)?,
            names: names(&xml),
            strings: strings(parts, &name)?,
            unlocked: styles(parts, &name)?,
            reserved,
        })
    }
}

fn table(parts: &Parts, part: usize, sheet: usize) -> Result<Table, Refusal> {
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    // Which columns it has, and which hold totals, must read one way.
    if xml.uncertain(0) {
        return Err(UNREADABLE);
    }
    let area = xml.attribute(0, "ref").and_then(Rect::parse);
    let name = xml.attribute(0, "displayName").or(xml.attribute(0, "name"));
    let columns = xml.child(0, Ns::Sheet, "tableColumns");
    let columns: Vec<usize> = columns.into_iter().flat_map(|c| xml.children(c)).collect();
    let named = |&c: &usize| grid::unescape(xml.attribute(c, "name").unwrap_or_default());
    let totalled = |&c: &usize| {
        ["totalsRowLabel", "totalsRowFunction"]
            .iter()
            .any(|a| xml.attribute(c, a).is_some())
    };
    Ok(Table {
        sheet,
        name: name.ok_or(UNREADABLE)?.to_owned(),
        area: area.ok_or(UNREADABLE)?,
        headers: number(&xml, 0, "headerRowCount", 1),
        totals: number(&xml, 0, "totalsRowCount", 0),
        columns: columns.iter().map(named).collect(),
        totalled: columns.iter().map(totalled).collect(),
    })
}

/// The cells a pivot table writes, its page fields above it included.
fn pivot(parts: &Parts, part: usize) -> Result<Vec<Rect>, Refusal> {
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    if xml.uncertain(0) {
        return Err(UNREADABLE);
    }
    let location = xml.child(0, Ns::Sheet, "location").ok_or(UNREADABLE)?;
    let area = xml.attribute(location, "ref").and_then(Rect::parse);
    let area = area.ok_or(UNREADABLE)?;
    let mut found = vec![area];
    let pages = number(&xml, location, "rowPageCount", 0).min(area.top);
    if pages > 0 {
        let across = number(&xml, location, "colPageCount", 1).min(area.left + 16);
        found.push(Rect {
            top: area.top.saturating_sub(pages + 1).max(1),
            left: area.left,
            bottom: area.top - 1,
            right: area.right.max(area.left + 3 * across),
        });
    }
    Ok(found)
}

/// What a sheet's related parts say about its cells.
#[derive(Default)]
pub(crate) struct Around {
    pub tables: Vec<Table>,
    pub pivots: Vec<(usize, Rect)>,
}

pub(crate) fn around(parts: &Parts, book: &Book) -> Result<Around, Refusal> {
    let mut found = Around::default();
    for (index, sheet) in book.sheets.iter().enumerate() {
        let Some((part, _)) = sheet.part else {
            continue;
        };
        for link in parts.links(&parts.name(part))? {
            let kind = link.kind.as_str();
            if !matches!(kind, "table" | "pivotTable") {
                continue;
            }
            let target = link.target.as_deref().and_then(|t| parts.find(t));
            let target = target.ok_or(UNREADABLE)?;
            if kind == "table" {
                found.tables.push(table(parts, target, index)?);
            } else {
                let areas = pivot(parts, target)?;
                found.pivots.extend(areas.into_iter().map(|a| (index, a)));
            }
        }
    }
    Ok(found)
}

/// Each worksheet's tree and cells.
pub(crate) fn grids<'a>(
    parts: &Parts,
    book: &'a Book,
) -> Result<Vec<Option<(Xml<'a>, Grid)>>, Refusal> {
    let mut left = parts.limits.total;
    let given = Given {
        strings: &book.strings,
        names: book.names.iter().map(|n| n.name.to_lowercase()).collect(),
    };
    let read = |sheet: &'a Source| {
        let Some((_, text)) = &sheet.part else {
            return Ok(None);
        };
        let xml = Xml::parse(text, parts)?;
        let grid = grid::read(&xml, &given, &mut left)?;
        Ok(Some((xml, grid)))
    };
    book.sheets.iter().map(read).collect()
}
