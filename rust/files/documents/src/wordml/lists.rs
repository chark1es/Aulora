//! Numbered and bulleted lists. A paragraph joins the list beside it if that is
//! of the same kind, and otherwise starts one of its own.

use super::model::{ListItem, ListKind, Lists};
use super::props::NO_PREFIX;
use crate::{
    Refusal,
    draft::{self, Draft},
    xml::{Ns, Splices, Xml},
};
use std::collections::BTreeSet;

const BULLETS: [&str; 3] = ["\u{2022}", "\u{25e6}", "\u{25aa}"];

/// Nine levels, each indented further.
fn definition(p: &str, id: u32, kind: ListKind) -> String {
    let mut made = format!(
        "<{p}abstractNum {p}abstractNumId=\"{id}\"><{p}multiLevelType {p}val=\"hybridMultilevel\"/>"
    );
    for level in 0..9usize {
        let (format, text) = match kind {
            ListKind::Bullet => ("bullet", BULLETS[level % 3].to_owned()),
            ListKind::Number => {
                let format = ["decimal", "lowerLetter", "lowerRoman"][level % 3];
                (format, format!("%{}.", level + 1))
            }
        };
        let left = 720 * (level + 1);
        made += &format!(
            "<{p}lvl {p}ilvl=\"{level}\"><{p}start {p}val=\"1\"/><{p}numFmt {p}val=\"{format}\"/>\
             <{p}lvlText {p}val=\"{text}\"/><{p}lvlJc {p}val=\"left\"/>\
             <{p}pPr><{p}ind {p}left=\"{left}\" {p}hanging=\"360\"/></{p}pPr></{p}lvl>"
        );
    }
    made + &format!("</{p}abstractNum>")
}

fn highest(xml: &Xml, name: &str, attribute: &str) -> u32 {
    let all = xml.children(0).filter(|&n| xml.is(n, Ns::Word, name));
    let numbers = all.filter_map(|n| xml.own(n, attribute)?.trim().parse::<u32>().ok());
    numbers.max().unwrap_or(0)
}

/// Every number that elements of this name give: the lists that paragraphs are in, or
/// the definitions that lists have.
pub(crate) fn named(xml: &Xml, name: &str) -> BTreeSet<u32> {
    let all = xml.descendants(0).filter(|&n| xml.is(n, Ns::Word, name));
    all.filter_map(|n| xml.own(n, "val")?.trim().parse().ok())
        .collect()
}

/// A number after the highest that nothing names yet. Word shows a paragraph whose list
/// isn't there without one, and a new list by that number would take it in.
fn free(highest: u32, named: &BTreeSet<u32>) -> Result<u32, Refusal> {
    let mut all = highest.saturating_add(1)..=i32::MAX as u32;
    let free = all.find(|n| !named.contains(n));
    free.ok_or(Refusal("the document's lists are unreadable"))
}

/// Definitions stand before the lists that use them, and both before anything
/// else.
fn insert(xml: &Xml, after: &[&str], made: &str, splices: &mut Splices) {
    let place = |&n: &usize| after.iter().any(|name| xml.is(n, Ns::Word, name));
    let last = xml.children(0).filter(place).last();
    match last {
        Some(last) => {
            let end = xml.nodes[last].span.end;
            splices.replace(end..end, made);
        }
        None => draft::prepend(xml, 0, made, splices),
    }
}

/// The number of a list of this kind that a paragraph can be put in: one of
/// `near`, or a new one. `used` are the lists that the document's text names.
pub(crate) fn number(
    draft: &mut Draft,
    main: &str,
    wanted: ListItem,
    near: &[String],
    lists: &Lists,
    mut used: BTreeSet<u32>,
) -> Result<String, Refusal> {
    let fits = |number: &&String| {
        let levels = lists.get(*number);
        levels.and_then(|l| l.get(usize::from(wanted.level))) == Some(&Some(wanted.kind))
    };
    if let Some(found) = near.iter().find(fits) {
        return Ok(found.clone());
    }
    let links = draft.links(main)?;
    // The document's other texts name the same lists.
    let others = [
        "styles",
        "header",
        "footer",
        "footnotes",
        "endnotes",
        "comments",
    ];
    for link in links.iter().filter(|l| others.contains(&l.kind.as_str())) {
        let there = link.target.as_ref().filter(|t| draft.has(t));
        // One that can't be read isn't touched, and no reason to refuse.
        let source = there.and_then(|t| draft.text(t).ok()).unwrap_or_default();
        if let Ok(xml) = Xml::parse(&source, draft.parts) {
            used.extend(named(&xml, "numId"));
        }
    }
    let linked = links.into_iter().find(|l| l.kind == "numbering");
    let part = match linked {
        Some(link) => link
            .target
            .ok_or(Refusal("the document's lists are unreadable"))?,
        None => create(draft, main)?,
    };
    let mut number = 0;
    draft.change(&part, |xml, splices| {
        let p = xml.nodes[0].prefix();
        if p.is_empty() {
            return Err(NO_PREFIX);
        }
        if xml.uncertain(0) {
            return Err(Refusal("the document's lists are unreadable"));
        }
        let definitions = named(xml, "abstractNumId");
        let id = free(highest(xml, "abstractNum", "abstractNumId"), &definitions)?;
        number = free(highest(xml, "num", "numId"), &used)?;
        let shared = ["numPicBullet", "abstractNum"];
        let made = definition(p, id, wanted.kind);
        let list =
            format!("<{p}num {p}numId=\"{number}\"><{p}abstractNumId {p}val=\"{id}\"/></{p}num>");
        let any = |&n: &usize| xml.is(n, Ns::Word, "num");
        if xml.children(0).any(|n| any(&n)) {
            insert(xml, &shared, &made, splices);
            insert(xml, &["num"], &list, splices);
        } else {
            insert(xml, &shared, &(made + &list), splices);
        }
        Ok(())
    })?;
    Ok(number.to_string())
}

fn create(draft: &mut Draft, main: &str) -> Result<String, Refusal> {
    let folder = main.rsplit_once('/').map_or("", |m| m.0);
    let slash = if folder.is_empty() { "" } else { "/" };
    let plain = format!("{folder}{slash}numbering.xml");
    let name = if draft.free(&plain) {
        plain
    } else {
        draft.free_name(folder, "numbering")
    };
    let space = if draft.strict()? {
        "http://purl.oclc.org/ooxml/wordprocessingml/main"
    } else {
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    };
    let empty = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:numbering xmlns:w=\"{space}\"></w:numbering>"
    );
    draft.put(&name, empty);
    draft.declare(&name, "wordprocessingml.numbering")?;
    let target = name.rsplit_once('/').map_or(name.as_str(), |n| n.1);
    draft.link(main, "numbering", target)?;
    Ok(name)
}
