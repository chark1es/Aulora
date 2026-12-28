//! Reads a document into blocks. Formatting is what the text and paragraphs
//! state themselves; what they take from a style is told with the style.

use crate::{
    Refusal,
    parts::Parts,
    text::{Locked, Runs},
    word::{self, Body},
    xml::{Ns, Xml},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// None says nothing about a property.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextFormat {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// In half points, from 2 to 3276.
    pub size: Option<u32>,
    /// Six hexadecimal digits, red first.
    pub color: Option<String>,
    pub font: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Bullet,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItem {
    pub kind: ListKind,
    pub level: u8,
}

/// Part of a paragraph's text that looks one way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextRun {
    pub start: usize,
    pub end: usize,
    pub format: TextFormat,
}

/// Part of a text that leads somewhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextLink {
    pub start: usize,
    pub end: usize,
    /// An address, or `#` and the name of a place in the document. "" if it can't be told.
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ParagraphModel {
    /// Its address in every edit.
    pub index: usize,
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<TextRun>,
    pub links: Vec<TextLink>,
    pub style: Option<String>,
    pub align: Option<Align>,
    pub list: Option<ListItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CellModel {
    /// Columns it takes.
    pub span: u32,
    /// It continues the cell above it and shows nothing itself.
    pub continues: bool,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RowModel {
    pub cells: Vec<CellModel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableModel {
    /// Its address in every edit.
    pub index: usize,
    pub rows: Vec<RowModel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum Block {
    Paragraph(ParagraphModel),
    Table(TableModel),
    /// Something that is shown but can't be edited here.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Style {
    pub id: String,
    pub name: String,
    /// `paragraph`, `character`, `table` or `numbering`.
    pub kind: String,
    pub based_on: Option<String>,
    /// A heading's level, from 1.
    pub heading: Option<u8>,
    pub format: TextFormat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WordModel {
    pub blocks: Vec<Block>,
    pub styles: Vec<Style>,
}

/// A property that is on unless it says otherwise.
fn toggle(xml: &Xml, props: usize, name: &str) -> Option<bool> {
    let node = xml.child(props, Ns::Word, name)?;
    let off = matches!(xml.own(node, "val"), Some("0" | "false" | "off" | "none"));
    Some(!off)
}

pub(crate) fn text_format(xml: &Xml, props: Option<usize>) -> TextFormat {
    let Some(props) = props else {
        return TextFormat::default();
    };
    let value = |name: &str, attribute: &str| {
        let node = xml.child(props, Ns::Word, name)?;
        xml.own(node, attribute).map(str::to_owned)
    };
    let hex = |c: &String| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit());
    // Arabic, Hebrew and the like have a weight and a size of their own.
    let complex = ["rtl", "cs"].map(|name| toggle(xml, props, name));
    let (bold, italic, size) = match complex.contains(&Some(true)) {
        true => ("bCs", "iCs", "szCs"),
        false => ("b", "i", "sz"),
    };
    TextFormat {
        bold: toggle(xml, props, bold),
        italic: toggle(xml, props, italic),
        underline: toggle(xml, props, "u"),
        strike: toggle(xml, props, "strike"),
        size: value(size, "val").and_then(|v| v.parse().ok()),
        color: value("color", "val")
            .filter(hex)
            .map(|c| c.to_ascii_uppercase()),
        font: value("rFonts", "ascii"),
    }
}

/// Which kind each list is at each level, by its number.
pub(crate) type Lists = HashMap<String, Vec<Option<ListKind>>>;

pub(crate) fn lists(xml: &Xml) -> Lists {
    let kinds = |list: usize| {
        let mut found = vec![None; 9];
        for level in xml.children(list).filter(|&n| xml.is(n, Ns::Word, "lvl")) {
            let at = xml.own(level, "ilvl").and_then(|v| v.parse::<usize>().ok());
            let format = xml.child(level, Ns::Word, "numFmt");
            let format = format.and_then(|f| xml.own(f, "val"));
            if let Some(kind) = at.and_then(|at| found.get_mut(at)) {
                *kind = Some(match format {
                    Some("bullet") => ListKind::Bullet,
                    _ => ListKind::Number,
                });
            }
        }
        found
    };
    let named = |name: &'static str| {
        let all = xml.children(0);
        all.filter(move |&n| xml.is(n, Ns::Word, name))
    };
    let shared: HashMap<&str, _> = named("abstractNum")
        .filter_map(|n| Some((xml.own(n, "abstractNumId")?, kinds(n))))
        .collect();
    let each = named("num").filter_map(|n| {
        let of = xml.child(n, Ns::Word, "abstractNumId")?;
        let kinds = shared.get(xml.own(of, "val")?)?;
        Some((xml.own(n, "numId")?.to_owned(), kinds.clone()))
    });
    each.collect()
}

/// The list a paragraph says it is in: its number and level.
pub(crate) fn numbered<'x>(xml: &'x Xml, props: Option<usize>) -> Option<(&'x str, usize)> {
    let list = xml.child(props?, Ns::Word, "numPr")?;
    let value = |name| {
        let node = xml.child(list, Ns::Word, name)?;
        xml.own(node, "val")
    };
    let number = value("numId")?;
    let level = value("ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
    (number != "0").then_some((number, level))
}

/// Stretches of text that look alike, joined.
pub(crate) fn text_runs(xml: &Xml, runs: &Runs) -> Vec<TextRun> {
    let mut found: Vec<TextRun> = Vec::new();
    for (item, (start, end)) in runs.0.iter().zip(runs.spans()) {
        let run = item.place.map(|p| p.0);
        let props = run.and_then(|run| xml.child(run, Ns::Word, "rPr"));
        let format = text_format(xml, props);
        match found.last_mut().filter(|last| last.format == format) {
            Some(last) => last.end = end,
            None if start < end => found.push(TextRun { start, end, format }),
            None => {}
        }
    }
    found
}

/// The addresses outside the package, by the ID of their relationship.
pub(crate) type Addresses = HashMap<String, String>;

/// Each link in a paragraph that something is shown of, with its element.
pub(crate) fn links(
    xml: &Xml,
    paragraph: usize,
    runs: &Runs,
    known: &Addresses,
) -> Vec<(usize, TextLink)> {
    let all = xml.descendants(paragraph);
    let all = all.filter(|&n| xml.is(n, Ns::Word, "hyperlink"));
    let found = all.filter_map(|node| {
        let span = &xml.nodes[node].span;
        let own = |n: usize| span.contains(&xml.nodes[n].span.start);
        let items = runs.0.iter().zip(runs.spans());
        let mut items = items.filter(|(item, _)| item.element.is_some_and(own));
        let (_, (start, end)) = items.next()?;
        let end = items.next_back().map_or(end, |(_, last)| last.1);
        let target = match xml.linked(node).next() {
            Some(id) => known.get(id).cloned(),
            None => xml.own(node, "anchor").map(|name| format!("#{name}")),
        };
        let target = target.unwrap_or_default();
        (start < end).then_some((node, TextLink { start, end, target }))
    });
    found.collect()
}

struct Reading<'a, 'x> {
    xml: &'a Xml<'x>,
    known: &'a Addresses,
    body: &'a Body,
    lists: &'a Lists,
    /// Each paragraph's and table's address, by element.
    paragraphs: HashMap<usize, usize>,
    tables: HashMap<usize, usize>,
}

impl Reading<'_, '_> {
    fn paragraph(&self, node: usize, index: usize) -> ParagraphModel {
        let xml = self.xml;
        let props = xml.child(node, Ns::Word, "pPr");
        let value = |name: &str| {
            let node = xml.child(props?, Ns::Word, name)?;
            xml.own(node, "val")
        };
        let align = match value("jc") {
            Some("left" | "start") => Some(Align::Left),
            Some("center") => Some(Align::Center),
            Some("right" | "end") => Some(Align::Right),
            Some("both") => Some(Align::Justify),
            _ => None,
        };
        let list = numbered(xml, props).and_then(|(number, level)| {
            let kind = (*self.lists.get(number)?.get(level)?)?;
            let level = u8::try_from(level).ok()?;
            Some(ListItem { kind, level })
        });
        let runs = &self.body.runs[index];
        let shown = runs.paragraph();
        ParagraphModel {
            index,
            text: shown.text,
            locked: shown.locked,
            runs: text_runs(xml, runs),
            links: links(xml, node, runs, self.known)
                .into_iter()
                .map(|(_, link)| link)
                .collect(),
            style: value("pStyle").map(str::to_owned),
            align,
            list,
        }
    }

    fn cell(&self, node: usize) -> CellModel {
        let xml = self.xml;
        let props = xml.child(node, Ns::Word, "tcPr");
        let span = props.and_then(|p| xml.child(p, Ns::Word, "gridSpan"));
        let span = span.and_then(|s| xml.own(s, "val")?.parse().ok());
        let merge = props.and_then(|p| xml.child(p, Ns::Word, "vMerge"));
        CellModel {
            span: span.unwrap_or(1),
            continues: merge.is_some_and(|m| xml.own(m, "val") != Some("restart")),
            blocks: self.blocks(node),
        }
    }

    fn table(&self, node: usize, index: usize) -> TableModel {
        let rows = within(self.xml, node, "tr").into_iter();
        let rows = rows.map(|row| {
            let cells = within(self.xml, row, "tc").into_iter();
            RowModel {
                cells: cells.map(|cell| self.cell(cell)).collect(),
            }
        });
        TableModel {
            index,
            rows: rows.collect(),
        }
    }

    fn blocks(&self, node: usize) -> Vec<Block> {
        let mut found = Vec::new();
        for child in self.xml.children(node) {
            if let Some(&index) = self.paragraphs.get(&child) {
                found.push(Block::Paragraph(self.paragraph(child, index)));
            } else if let Some(&index) = self.tables.get(&child) {
                found.push(Block::Table(self.table(child, index)));
            } else if self.xml.nodes[child].ns == Ns::Word {
                let name = self.xml.nodes[child].local();
                if WRAPPERS.contains(&name) {
                    found.extend(self.blocks(child));
                } else if matches!(name, "altChunk" | "subDoc") {
                    // The text of another file, which Word shows here.
                    found.push(Block::Other);
                }
            } else if !self.xml.nodes[child].children.is_empty() {
                found.push(Block::Other);
            }
        }
        found
    }
}

/// Elements that hold blocks, rows or cells without being one.
const WRAPPERS: [&str; 7] = [
    "sdt",
    "sdtContent",
    "customXml",
    "ins",
    "del",
    "moveTo",
    "moveFrom",
];

/// The rows of a table or the cells of a row, those in a wrapper included.
pub(crate) fn within(xml: &Xml, node: usize, name: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for child in xml.children(node) {
        if xml.is(child, Ns::Word, name) {
            found.push(child);
        } else if xml.nodes[child].ns == Ns::Word && WRAPPERS.contains(&xml.nodes[child].local()) {
            found.extend(within(xml, child, name));
        }
    }
    found
}

fn styles(parts: &Parts, main: &str) -> Result<Vec<Style>, Refusal> {
    let Some(part) = parts.linked(main, "styles")? else {
        return Ok(Vec::new());
    };
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    let listed = xml.children(0).filter(|&n| xml.is(n, Ns::Word, "style"));
    let read = listed.filter_map(|node| {
        let value = |under: usize, name: &str| {
            let node = xml.child(under, Ns::Word, name)?;
            xml.own(node, "val").map(str::to_owned)
        };
        let props = xml.child(node, Ns::Word, "pPr");
        let level = props.and_then(|p| value(p, "outlineLvl")?.parse::<u8>().ok());
        let id = xml.own(node, "styleId")?.to_owned();
        Some(Style {
            name: value(node, "name").unwrap_or_else(|| id.clone()),
            id,
            kind: xml.own(node, "type").unwrap_or("paragraph").to_owned(),
            based_on: value(node, "basedOn"),
            heading: level.filter(|l| *l < 9).map(|l| l + 1),
            format: text_format(&xml, xml.child(node, Ns::Word, "rPr")),
        })
    });
    Ok(read.collect())
}

pub(crate) fn blocks(xml: &Xml, body: &Body, lists: &Lists, known: &Addresses) -> Vec<Block> {
    let by_node = |list: &[(usize, word::Lock)]| {
        let each = list.iter().enumerate();
        each.map(|(index, (node, _))| (*node, index)).collect()
    };
    let reading = Reading {
        xml,
        known,
        body,
        lists,
        paragraphs: by_node(&body.paragraphs),
        tables: by_node(&body.tables),
    };
    let root = xml.child(0, Ns::Word, "body");
    root.map(|root| reading.blocks(root)).unwrap_or_default()
}

pub(crate) fn read(parts: &Parts, main: usize) -> Result<WordModel, Refusal> {
    let name = parts.name(main);
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let body = word::body(&xml)?;
    let lists = match parts.linked(&name, "numbering")? {
        Some(part) => {
            let source = parts.text(part)?;
            lists(&Xml::parse(&source, parts)?)
        }
        None => Lists::new(),
    };
    let known = parts.links(&name)?.into_iter();
    let known = known.filter_map(|link| Some((link.id, link.outside?)));
    Ok(WordModel {
        blocks: blocks(&xml, &body, &lists, &known.collect()),
        styles: styles(parts, &name)?,
    })
}
