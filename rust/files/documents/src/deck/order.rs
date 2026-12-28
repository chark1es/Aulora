//! The slides themselves: their order, new ones, copies and removal. A slide is
//! a part, a relationship, an entry in the presentation's list and, where the
//! presentation has sections, an entry there.

use super::model::{Layout, layouts, number};
use crate::{
    Refusal,
    draft::{Draft, append},
    parts::relationships,
    slides,
    xml::{Ns, Splices, Xml, escape},
};
use std::collections::BTreeSet;

const NO_SLIDE: Refusal = Refusal("no such slide");
const UNREADABLE: Refusal = Refusal("the presentation is unreadable");
/// What a copy may share with the slide it is made from.
const SHARED: [&str; 7] = [
    "slideLayout",
    "image",
    "hyperlink",
    "video",
    "audio",
    "slide",
    "http://schemas.microsoft.com/office/2007/relationships/media",
];

/// The entries of the presentation's list.
fn entries(xml: &Xml) -> Vec<usize> {
    let list = xml.child(0, Ns::Slide, "sldIdLst");
    let entries = list.into_iter().flat_map(|l| xml.children(l));
    entries.filter(|&n| xml.is(n, Ns::Slide, "sldId")).collect()
}

/// A slide's entry in a section, by the slide's ID.
fn sectioned(xml: &Xml, id: Option<&str>) -> Option<usize> {
    let mut all = xml.descendants(0);
    all.find(|&n| {
        let node = &xml.nodes[n];
        node.ns == Ns::Other && node.local() == "sldId" && xml.attribute(n, "id") == id
    })
    .filter(|_| id.is_some())
}

fn relationship<'x>(xml: &'x Xml, entry: usize) -> Option<&'x str> {
    let id = xml.find_attribute(entry, Ns::Link, "id");
    id.map(|a| a.value.as_ref())
}

/// Puts `made` beside an entry: after it, or in front.
fn beside(xml: &Xml, entry: usize, after: bool, made: &str, out: &mut Splices) {
    let span = &xml.nodes[entry].span;
    let at = if after { span.end } else { span.start };
    out.replace(at..at, made);
}

pub(crate) fn shift(draft: &mut Draft, main: &str, from: usize, to: usize) -> Result<(), Refusal> {
    draft.change(main, |xml, out| {
        let entries = entries(xml);
        let (Some(&moved), Some(&there)) = (entries.get(from), entries.get(to)) else {
            return Err(NO_SLIDE);
        };
        if from == to {
            return Ok(());
        }
        let source = |n: usize| &xml.source[xml.nodes[n].span.clone()];
        let after = to > from;
        beside(xml, there, after, source(moved), out);
        out.replace(xml.nodes[moved].span.clone(), "");
        // The slide goes to the section its new neighbour is in.
        let own = sectioned(xml, xml.attribute(moved, "id"));
        let near = sectioned(xml, xml.attribute(there, "id"));
        if let (Some(own), Some(near)) = (own, near) {
            beside(xml, near, after, source(own), out);
            out.replace(xml.nodes[own].span.clone(), "");
        }
        Ok(())
    })
}

/// Lists a new slide as number `at`.
fn list(draft: &mut Draft, main: &str, at: usize, link: &str) -> Result<(), Refusal> {
    draft.change(main, |xml, out| {
        let entries = entries(xml);
        let ids = entries.iter().filter_map(|&n| number::<u32>(xml, n, "id"));
        let last = ids.max().unwrap_or(255).max(255);
        // A section can still list a slide that is gone, and would get this one too.
        let named = (0..xml.nodes.len()).filter(|&n| xml.nodes[n].local() == "sldId");
        let named: BTreeSet<u32> = named.filter_map(|n| number(xml, n, "id")).collect();
        let mut free = last.saturating_add(1)..1 << 31;
        let id = free.find(|id| !named.contains(id)).ok_or(UNREADABLE)?;
        // The prefix relationships have here, from an entry that has one. It may
        // be declared on that entry alone.
        let mut all = entries.iter().copied().chain(0..xml.nodes.len());
        let linked = all.find_map(|n| {
            let id = xml.find_attribute(n, Ns::Link, "id")?;
            let name = xml.source[id.span.clone()].split('=').next()?;
            Some((name.trim(), xml.declared(n)))
        });
        let (linked, declared) = linked.ok_or(UNREADABLE)?;
        let p = xml.nodes[0].prefix();
        let made = format!(
            "<{p}sldId{declared} id=\"{id}\" {linked}=\"{}\"/>",
            escape(link)
        );
        let before = at.checked_sub(1).and_then(|b| entries.get(b));
        let near = match (before, entries.first()) {
            (Some(&before), _) => (before, true),
            (None, Some(&first)) => (first, false),
            (None, None) => return first_entry(xml, p, &made, out),
        };
        beside(xml, near.0, near.1, &made, out);
        if let Some(section) = sectioned(xml, xml.attribute(near.0, "id")) {
            let name = xml.nodes[section].qname;
            let declared = xml.declared(section);
            let made = format!("<{name}{declared} id=\"{id}\"/>");
            beside(xml, section, near.1, &made, out);
        }
        Ok(())
    })
}

/// The first slide of a presentation that has none.
fn first_entry(xml: &Xml, p: &str, made: &str, out: &mut Splices) -> Result<(), Refusal> {
    if let Some(list) = xml.child(0, Ns::Slide, "sldIdLst") {
        append(xml, list, made, out);
        return Ok(());
    }
    let before = ["sldMasterIdLst", "notesMasterIdLst", "handoutMasterIdLst"];
    let place = |&n: &usize| before.iter().any(|name| xml.is(n, Ns::Slide, name));
    let last = xml.children(0).filter(place).last().ok_or(UNREADABLE)?;
    let list = format!("<{p}sldIdLst>{made}</{p}sldIdLst>");
    beside(xml, last, true, &list, out);
    Ok(())
}

fn folder(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |n| n.0)
}

/// From a part to another, as a relationship writes it.
fn target(name: &str) -> String {
    format!("/{name}")
}

/// A placeholder of a layout as an empty shape.
fn placeholder(at: usize, name: &str, kind: &str, written: &str) -> String {
    let id = at + 2;
    let typed = matches!(
        kind,
        "title" | "ctrTitle" | "subTitle" | "body" | "obj" | "tbl" | "chart" | "dgm" | "media"
    );
    let text = if typed {
        "<p:txBody><a:bodyPr/><a:lstStyle/><a:p></a:p></p:txBody>"
    } else {
        ""
    };
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/>\
         </p:cNvSpPr><p:nvPr><p:ph{written}/></p:nvPr></p:nvSpPr><p:spPr/>{text}</p:sp>",
        escape(name)
    )
}

fn blank(layout: &Layout, strict: bool) -> String {
    let (base, drawing, slide) = if strict {
        (
            "http://purl.oclc.org/ooxml/",
            "drawingml/main",
            "presentationml/main",
        )
    } else {
        (
            "http://schemas.openxmlformats.org/",
            "drawingml/2006/main",
            "presentationml/2006/main",
        )
    };
    let links = if strict {
        "officeDocument/relationships"
    } else {
        "officeDocument/2006/relationships"
    };
    // Dates, footers and numbers are shown only where they are put on purpose.
    let own = layout.placeholders.iter();
    let own = own.filter(|p| !matches!(p.kind.as_str(), "dt" | "ftr" | "sldNum" | "hdr"));
    let shapes: String = own
        .enumerate()
        .map(|(at, p)| placeholder(at, &p.name, &p.kind, &p.written))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <p:sld xmlns:a=\"{base}{drawing}\" xmlns:r=\"{base}{links}\" xmlns:p=\"{base}{slide}\">\
         <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/>\
         </p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld>\
         <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"
    )
}

/// The folder slides are kept in: the first one's, or the usual.
fn home(draft: &Draft, main: &str, slides: &[usize]) -> String {
    match slides.first() {
        Some(&first) => folder(&draft.parts.name(first)).to_owned(),
        None if folder(main).is_empty() => "slides".to_owned(),
        None => format!("{}/slides", folder(main)),
    }
}

pub(crate) fn add(draft: &mut Draft, main: usize, at: usize, layout: usize) -> Result<(), Refusal> {
    let known = layouts(draft.parts, main)?;
    let layout = known.get(layout).ok_or(Refusal("no such layout"))?;
    let (slides, _) = slides::order(draft.parts, main)?;
    if at > slides.len() {
        return Err(NO_SLIDE);
    }
    let main = draft.parts.name(main);
    let name = draft.free_name(&home(draft, &main, &slides), "slide");
    draft.put(&name, blank(layout, draft.strict()?));
    draft.declare(&name, "presentationml.slide")?;
    draft.link(
        &name,
        "slideLayout",
        &target(&draft.parts.name(layout.part)),
    )?;
    let link = draft.link(&main, "slide", &target(&name))?;
    list(draft, &main, at, &link)
}

/// A copy of a part under a free name beside it, relationships and all.
fn copied(draft: &mut Draft, name: &str, stem: &str, kind: &str) -> Result<String, Refusal> {
    let made = draft.free_name(folder(name), stem);
    let text = draft.text(name)?;
    draft.put(&made, text);
    draft.declare(&made, kind)?;
    let links = relationships(name);
    if draft.has(&links) {
        let text = draft.text(&links)?;
        draft.put(&relationships(&made), text);
    }
    Ok(made)
}

/// Points one relationship of a part elsewhere.
fn redirect(draft: &mut Draft, source: &str, id: &str, to: &str) -> Result<(), Refusal> {
    draft.change(&relationships(source), |xml, out| {
        for node in xml.children(0) {
            if xml.attribute(node, "Id") != Some(id) {
                continue;
            }
            if let Some(own) = xml.find_attribute(node, Ns::None, "Target") {
                let made = format!(" Target=\"{}\"", escape(&target(to)));
                out.replace(own.span.clone(), made);
            }
        }
        Ok(())
    })
}

pub(crate) fn duplicate(draft: &mut Draft, main: usize, slide: usize) -> Result<(), Refusal> {
    let (slides, _) = slides::order(draft.parts, main)?;
    let part = *slides.get(slide).ok_or(NO_SLIDE)?;
    let (main, name) = (draft.parts.name(main), draft.parts.name(part));
    let links = draft.links(&name)?;
    let mut notes = None;
    for link in &links {
        match link.kind.as_str() {
            "notesSlide" => notes = Some(link),
            kind if SHARED.contains(&kind) => {}
            // Shared, a change to one would change both.
            _ => {
                let why = "the slide holds a chart, comment or object that can't be copied yet";
                return Err(Refusal(why));
            }
        }
    }
    let made = copied(draft, &name, "slide", "presentationml.slide")?;
    if let Some(notes) = notes {
        let theirs = notes.target.as_deref().ok_or(UNREADABLE)?;
        let known = ["slide", "notesMaster", "image", "hyperlink"];
        let own = draft.links(theirs)?;
        if own.iter().any(|l| !known.contains(&l.kind.as_str())) {
            return Err(Refusal(
                "the slide's notes hold something that can't be copied",
            ));
        }
        let copy = copied(draft, theirs, "notesSlide", "presentationml.notesSlide")?;
        redirect(draft, &made, &notes.id, &copy)?;
        for back in own.iter().filter(|l| l.kind == "slide") {
            redirect(draft, &copy, &back.id, &made)?;
        }
    }
    let link = draft.link(&main, "slide", &target(&made))?;
    list(draft, &main, slide + 1, &link)
}

pub(crate) fn remove(draft: &mut Draft, main: usize, slide: usize) -> Result<(), Refusal> {
    let (slides, _) = slides::order(draft.parts, main)?;
    let part = *slides.get(slide).ok_or(NO_SLIDE)?;
    if slides.len() == 1 {
        return Err(Refusal("the only slide can't be removed"));
    }
    let (main, name) = (draft.parts.name(main), draft.parts.name(part));
    let leads = |link: &crate::parts::Link| {
        let found = link.target.as_deref().and_then(|t| draft.parts.find(t));
        found == Some(part)
    };
    for &other in slides.iter().filter(|&&s| s != part) {
        if draft.links(&draft.parts.name(other))?.iter().any(leads) {
            return Err(Refusal("another slide links to that one"));
        }
    }
    let mut gone = Vec::new();
    draft.change(&main, |xml, out| {
        let entry = *entries(xml).get(slide).ok_or(NO_SLIDE)?;
        let id = relationship(xml, entry).ok_or(UNREADABLE)?;
        let shows = xml.child(0, Ns::Slide, "custShowLst");
        let mut shows = shows.into_iter().flat_map(|n| xml.descendants(n));
        if shows.any(|n| relationship(xml, n) == Some(id)) {
            return Err(Refusal("a custom show uses that slide"));
        }
        gone.push(id.to_owned());
        if let Some(section) = sectioned(xml, xml.attribute(entry, "id")) {
            out.replace(xml.nodes[section].span.clone(), "");
        }
        out.replace(xml.nodes[entry].span.clone(), "");
        Ok(())
    })?;
    for id in gone {
        draft.unlink(&main, &id)?;
    }
    let notes = draft.links(&name)?.into_iter();
    let notes: Vec<String> = notes
        .filter(|l| l.kind == "notesSlide")
        .filter_map(|l| l.target)
        .collect();
    draft.remove(&name)?;
    for name in notes {
        draft.remove(&name)?;
    }
    Ok(())
}
