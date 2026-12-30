//! The list of sheets: new ones, names, order and removal. Names local to a
//! sheet and the tab shown count sheets by place, so they are counted again.

use super::model::{entries, number};
use super::shift::{Recasting, charts, in_chart};
use crate::{
    Refusal,
    draft::{Draft, unused},
    sheet::{book::Book, formula::Recast},
    xml::{Ns, Splices, Xml, escape, writable},
};
use std::collections::BTreeSet;

const NO_SHEET: Refusal = Refusal("no such sheet");
const UNREADABLE: Refusal = Refusal("the workbook is unreadable");

/// A name Excel takes for a sheet, and that no other sheet has.
pub(crate) fn sound(book: &Book, name: &str, own: Option<usize>) -> Result<(), Refusal> {
    let length = name.encode_utf16().count();
    let barred = [':', '\\', '/', '?', '*', '[', ']'];
    let plain = name
        .chars()
        .all(|c| writable(c) && !c.is_control() && !barred.contains(&c));
    let edged = name.starts_with('\'') || name.ends_with('\'');
    let kept = name.eq_ignore_ascii_case("history");
    if !(1..=31).contains(&length) || !plain || edged || kept || name.trim().is_empty() {
        return Err(Refusal("a sheet can't have that name"));
    }
    let lower = name.to_lowercase();
    let mut others = book.sheets.iter().enumerate();
    if others.any(|(i, s)| Some(i) != own && s.name.to_lowercase() == lower) {
        return Err(Refusal("another sheet has that name"));
    }
    Ok(())
}

/// Counts sheets again. `new` gives a sheet's place after the change.
fn recounted(xml: &Xml, new: &dyn Fn(usize) -> Option<usize>, out: &mut Splices) {
    let names = xml.child(0, Ns::Sheet, "definedNames");
    for node in names.into_iter().flat_map(|n| xml.children(n)) {
        let Some(own) = xml.find_attribute(node, Ns::None, "localSheetId") else {
            continue;
        };
        // One that names no sheet by number is left as it is.
        let Ok(at) = own.value.parse::<usize>() else {
            continue;
        };
        match new(at) {
            Some(at) => out.replace(own.span.clone(), format!(" localSheetId=\"{at}\"")),
            None => out.replace(xml.nodes[node].span.clone(), ""),
        }
    }
    let views = xml.child(0, Ns::Sheet, "bookViews");
    for node in views.into_iter().flat_map(|v| xml.children(v)) {
        for name in ["activeTab", "firstSheet"] {
            if let Some(own) = xml.find_attribute(node, Ns::None, name) {
                let at = own.value.parse().ok().and_then(new).unwrap_or(0);
                out.replace(own.span.clone(), format!(" {name}=\"{at}\""));
            }
        }
    }
}

pub(crate) fn add(
    draft: &mut Draft,
    main: &str,
    book: &Book,
    name: &str,
    at: usize,
) -> Result<(), Refusal> {
    sound(book, name, None)?;
    if at > book.sheets.len() {
        return Err(NO_SHEET);
    }
    let first = book.sheets.iter().find_map(|s| s.part.as_ref());
    let first = draft.parts.name(first.ok_or(UNREADABLE)?.0);
    let folder = first.rsplit_once('/').map_or("", |f| f.0);
    let part = draft.free_name(folder, "sheet");
    let space = if draft.strict()? {
        "http://purl.oclc.org/ooxml/spreadsheetml/main"
    } else {
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    };
    let blank = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"{space}\"><sheetData/></worksheet>"
    );
    draft.put(&part, blank);
    draft.declare(&part, "spreadsheetml.worksheet")?;
    let link = draft.link(main, "worksheet", &format!("/{part}"))?;
    draft.change(main, |xml, out| {
        let entries = entries(xml);
        let ids = entries
            .iter()
            .filter_map(|&n| number::<u32>(xml, n, "sheetId"));
        let ids: BTreeSet<u32> = ids.collect();
        // Excel takes no higher ones.
        let id = unused(1..65_535, |id| ids.contains(&id)).ok_or(UNREADABLE)?;
        let near = entries.get(at).or(entries.last()).ok_or(UNREADABLE)?;
        let linked = xml
            .find_attribute(*near, Ns::Link, "id")
            .ok_or(UNREADABLE)?;
        let linked = xml.source[linked.span.clone()].split('=').next();
        let linked = linked.ok_or(UNREADABLE)?.trim();
        let element = &xml.nodes[*near];
        // The prefix of `linked` may be declared on that entry alone.
        let made = format!(
            "<{}{} name=\"{}\" sheetId=\"{id}\" {linked}=\"{}\"/>",
            element.qname,
            xml.declared(*near),
            escape(name),
            escape(&link)
        );
        let place = if at < entries.len() {
            element.span.start
        } else {
            element.span.end
        };
        out.replace(place..place, made);
        recounted(
            xml,
            &|own| Some(own.saturating_add(usize::from(own >= at))),
            out,
        );
        Ok(())
    })
}

/// Where a sheet stands once one is taken from `from` and put back as `to`.
pub(crate) fn after(own: usize, from: usize, to: usize) -> usize {
    if own == from {
        to
    } else {
        let left = own - usize::from(own > from);
        left + usize::from(left >= to)
    }
}

pub(crate) fn shift(draft: &mut Draft, main: &str, from: usize, to: usize) -> Result<(), Refusal> {
    draft.change(main, |xml, out| {
        let entries = entries(xml);
        let (Some(&moved), Some(&there)) = (entries.get(from), entries.get(to)) else {
            return Err(NO_SHEET);
        };
        if from == to {
            return Ok(());
        }
        let span = &xml.nodes[there].span;
        let place = if to > from { span.end } else { span.start };
        let own = xml.nodes[moved].span.clone();
        out.replace(place..place, &xml.source[own.clone()]);
        out.replace(own, "");
        recounted(xml, &|own| Some(after(own, from, to)), out);
        Ok(())
    })
}

pub(crate) fn rename(
    draft: &mut Draft,
    main: &str,
    sheet: usize,
    name: &str,
) -> Result<(), Refusal> {
    draft.change(main, |xml, out| {
        let entry = *entries(xml).get(sheet).ok_or(NO_SHEET)?;
        let own = xml
            .find_attribute(entry, Ns::None, "name")
            .ok_or(UNREADABLE)?;
        out.replace(own.span.clone(), format!(" name=\"{}\"", escape(name)));
        Ok(())
    })
}

/// Points pivot caches that read a sheet at its new name, or says that one does.
pub(crate) fn pivots(
    draft: &mut Draft,
    main: &str,
    sheet: &str,
    name: Option<&str>,
) -> Result<bool, Refusal> {
    let links = draft.links(main)?.into_iter();
    let mut read = false;
    for link in links.filter(|l| l.kind == "pivotCacheDefinition") {
        let part = link.target.ok_or(UNREADABLE)?;
        draft.change(&part, |xml, out| {
            for node in xml.descendants(0) {
                if !xml.is(node, Ns::Sheet, "worksheetSource") {
                    continue;
                }
                let Some(own) = xml.find_attribute(node, Ns::None, "sheet") else {
                    // By a name or a table, which could be on any sheet.
                    read |= name.is_none();
                    continue;
                };
                if own.value.to_lowercase() == sheet.to_lowercase() {
                    read = true;
                    if let Some(name) = name {
                        out.replace(own.span.clone(), format!(" sheet=\"{}\"", escape(name)));
                    }
                }
            }
            Ok(())
        })?;
    }
    Ok(read)
}

/// Whether any formula outside a sheet names it. Refused if one names a span of
/// sheets, since what that covers hangs on their order.
pub(crate) fn used(
    draft: &Draft,
    book: &Book,
    texts: &[(usize, String)],
    sheet: usize,
) -> Result<bool, Refusal> {
    let name = book.sheets.get(sheet).ok_or(UNREADABLE)?.name.as_str();
    named(draft, book, texts, name, Some(sheet))
}

/// Whether any formula names a sheet of this name, there or not. Those of the sheet
/// `own` don't count.
pub(crate) fn named(
    draft: &Draft,
    book: &Book,
    texts: &[(usize, String)],
    name: &str,
    own: Option<usize>,
) -> Result<bool, Refusal> {
    let probe = Recasting::new(book, Recast::Rename(name, "?"));
    let spans = Refusal("a formula in the workbook may read a span of sheets");
    let mut used = false;
    let mut judge = |text: &str, on: Option<&str>, counts: bool| {
        let found = probe.formula(text, on).map_err(|_| spans)?;
        used |= counts && found.text != text;
        Ok::<_, Refusal>(())
    };
    for (on, text) in texts {
        judge(text, Some(&book.sheets[*on].name), own != Some(*on))?;
    }
    for name in &book.names {
        let counts = own.is_none() || name.sheet != own;
        judge(&name.formula, None, counts)?;
    }
    for chart in charts(draft)? {
        let source = draft.text(&chart)?;
        let xml = Xml::parse(&source, draft.parts)?;
        for node in xml.nodes.iter().filter(|n| in_chart(n)) {
            if !node.text.trim().is_empty() {
                judge(&node.text, None, true)?;
            }
        }
    }
    Ok(used)
}

/// Has Excel work out every formula when it opens the workbook.
pub(crate) fn recalculated(draft: &mut Draft, main: &str) -> Result<(), Refusal> {
    draft.change(main, |xml, out| {
        // A second one beside one among alternatives would be one too many.
        if xml.hides(0, Ns::Sheet, "calcPr") {
            return Ok(());
        }
        let set = " fullCalcOnLoad=\"1\"";
        if let Some(node) = xml.child(0, Ns::Sheet, "calcPr") {
            let element = &xml.nodes[node];
            let name = element.span.start + 1 + element.qname.len();
            let own = xml.find_attribute(node, Ns::None, "fullCalcOnLoad");
            out.replace(own.map_or(name..name, |own| own.span.clone()), set);
            return Ok(());
        }
        let before = [
            "fileVersion",
            "fileSharing",
            "workbookPr",
            "workbookProtection",
            "bookViews",
            "sheets",
            "functionGroups",
            "externalReferences",
            "definedNames",
        ];
        let place = |&n: &usize| before.iter().any(|b| xml.is(n, Ns::Sheet, b));
        let last = xml.children(0).filter(place).last().ok_or(UNREADABLE)?;
        let at = xml.nodes[last].span.end;
        out.replace(at..at, format!("<{}calcPr{set}/>", xml.nodes[0].prefix()));
        Ok(())
    })
}

pub(crate) fn remove(
    draft: &mut Draft,
    main: &str,
    book: &Book,
    sheet: usize,
) -> Result<(), Refusal> {
    let part = book.sheets[sheet].part.as_ref().map(|p| p.0);
    let part = part.ok_or(Refusal("that sheet has no cells"))?;
    let mut link = None;
    draft.change(main, |xml, out| {
        let all = entries(xml);
        let shown =
            |&&n: &&usize| !matches!(xml.attribute(n, "state"), Some("hidden" | "veryHidden"));
        let entry = *all.get(sheet).ok_or(NO_SHEET)?;
        if !all.iter().filter(shown).any(|&n| n != entry) {
            return Err(Refusal("the only sheet in sight can't be removed"));
        }
        let own = xml
            .find_attribute(entry, Ns::Link, "id")
            .ok_or(UNREADABLE)?;
        link = Some(own.value.clone().into_owned());
        out.replace(xml.nodes[entry].span.clone(), "");
        let new = |own: usize| (own != sheet).then(|| own - usize::from(own > sheet));
        recounted(xml, &new, out);
        Ok(())
    })?;
    if let Some(link) = link {
        draft.unlink(main, &link)?;
    }
    draft.remove(&draft.parts.name(part))
}
