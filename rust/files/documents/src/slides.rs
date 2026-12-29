//! The slides of a presentation in the order it lists them, each found through
//! its relationship, and the paragraphs of their shapes and table cells.

use crate::{
    Edit, Expected, Mark, Outline, Paragraph, Plan, Refusal, TextChange,
    draft::append,
    parts::Parts,
    text::{self, Item, Runs},
    word::{first, relocked},
    xml::{Ns, Splices, Xml, escape},
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Shape {
    pub name: String,
    pub title: bool,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Slide {
    pub shapes: Vec<Shape>,
}

/// A shape as found, before its text is judged.
pub(crate) struct Found {
    /// The shape's element.
    pub node: usize,
    pub name: String,
    pub title: bool,
    pub paragraphs: Vec<Runs>,
    /// The paragraphs' elements.
    pub nodes: Vec<usize>,
    /// Why none of its text can be changed.
    pub locked: Option<&'static str>,
}

fn item(xml: &Xml, node: usize, locked: Option<&'static str>) -> Option<Item> {
    let element = &xml.nodes[node];
    if element.ns != Ns::Drawing {
        return Some(Item::object(
            "the range crosses something that isn't plain text",
        ));
    }
    let text = |lock| {
        xml.child(node, Ns::Drawing, "t").map(|t| Item {
            node: Some(t),
            place: Some((node, t)),
            element: Some(node),
            text: xml.nodes[t].text.clone(),
            lock,
        })
    };
    match element.local() {
        "r" => text(locked),
        "fld" => text(Some("the range crosses a field")),
        "br" => Some(Item::fixed('\n', "the range crosses a line break")),
        "pPr" | "endParaRPr" => None,
        _ => Some(Item::object(
            "the range crosses something that isn't plain text",
        )),
    }
}

/// The paragraphs of a `txBody`.
fn body(
    xml: &Xml,
    node: usize,
    locked: Option<&'static str>,
    (found, nodes): (&mut Vec<Runs>, &mut Vec<usize>),
) {
    for paragraph in xml.children(node).filter(|&n| xml.is(n, Ns::Drawing, "p")) {
        let items = xml.children(paragraph);
        let items = items.filter_map(|n| item(xml, n, locked));
        found.push(Runs(items.collect()));
        nodes.push(paragraph);
    }
}

pub(crate) fn named(xml: &Xml, shape: usize, wrapper: &str) -> (String, bool) {
    let properties = xml.child(shape, Ns::Slide, wrapper);
    let named = properties.and_then(|p| xml.child(p, Ns::Slide, "cNvPr"));
    let name = named.and_then(|n| xml.attribute(n, "name"));
    let placeholder = properties.and_then(|p| xml.path(p, Ns::Slide, &["nvPr", "ph"]));
    let kind = placeholder.and_then(|p| xml.attribute(p, "type"));
    (
        name.unwrap_or_default().to_owned(),
        matches!(kind, Some("title" | "ctrTitle")),
    )
}

fn shape(xml: &Xml, node: usize) -> Option<Found> {
    let text = xml.child(node, Ns::Slide, "txBody")?;
    let (name, title) = named(xml, node, "nvSpPr");
    // A lock counts wherever in the shape it stands, among alternatives too.
    let mut locks = xml
        .descendants(node)
        .filter(|&n| xml.is(n, Ns::Drawing, "spLocks"));
    let refused = locks.any(|l| matches!(xml.attribute(l, "noTextEdit"), Some("1" | "true")));
    let locked = refused.then_some("the shape's text is locked");
    let (mut paragraphs, mut nodes) = (Vec::new(), Vec::new());
    body(xml, text, locked, (&mut paragraphs, &mut nodes));
    Some(Found {
        node,
        nodes,
        locked,
        name,
        title,
        paragraphs,
    })
}

fn table(xml: &Xml, frame: usize) -> Option<Found> {
    let data = xml.path(frame, Ns::Drawing, &["graphic", "graphicData"])?;
    let table = xml.child(data, Ns::Drawing, "tbl")?;
    let rows = xml
        .children(table)
        .filter(|&n| xml.is(n, Ns::Drawing, "tr"));
    let cells = rows.flat_map(|row| xml.children(row));
    let (mut paragraphs, mut nodes) = (Vec::new(), Vec::new());
    for cell in cells.filter(|&n| xml.is(n, Ns::Drawing, "tc")) {
        if let Some(text) = xml.child(cell, Ns::Drawing, "txBody") {
            body(xml, text, None, (&mut paragraphs, &mut nodes));
        }
    }
    let (name, title) = named(xml, frame, "nvGraphicFramePr");
    Some(Found {
        node: frame,
        nodes,
        locked: None,
        name,
        title,
        paragraphs,
    })
}

/// Shapes in document order. A group's members count where the group stands.
pub(crate) fn shapes(xml: &Xml) -> Result<Vec<Found>, Refusal> {
    let tree = xml.path(0, Ns::Slide, &["cSld", "spTree"]);
    let tree = tree.filter(|_| xml.is(0, Ns::Slide, "sld"));
    let tree = tree.ok_or(Refusal("a slide has no shape tree"))?;
    let mut found = Vec::new();
    let mut open: Vec<usize> = xml.nodes[tree].children.iter().rev().copied().collect();
    while let Some(node) = open.pop() {
        if xml.is(node, Ns::Slide, "sp") {
            found.extend(shape(xml, node));
        } else if xml.is(node, Ns::Slide, "graphicFrame") {
            found.extend(table(xml, node));
        } else if xml.is(node, Ns::Slide, "grpSp") {
            open.extend(xml.nodes[node].children.iter().rev());
        }
    }
    Ok(found)
}

/// The slide parts in presentation order, and whether editing is restricted.
pub(crate) fn order(parts: &Parts, main: usize) -> Result<(Vec<usize>, bool), Refusal> {
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    if !xml.is(0, Ns::Slide, "presentation") {
        return Err(Refusal("the presentation is unreadable"));
    }
    let links = parts.links(&parts.name(main))?;
    let targets: BTreeMap<&str, Option<usize>> = links
        .iter()
        .filter(|l| l.kind == "slide")
        .map(|l| {
            (
                l.id.as_str(),
                l.target.as_deref().and_then(|t| parts.find(t)),
            )
        })
        .collect();
    let list = xml.child(0, Ns::Slide, "sldIdLst");
    // Slides are addressed by their place in the list.
    if list.is_some_and(|l| xml.uncertain(l)) || xml.hides(0, Ns::Slide, "sldId") {
        return Err(Refusal("the presentation is unreadable"));
    }
    let ids = list.into_iter().flat_map(|l| xml.children(l));
    let slides = ids.filter(|&n| xml.is(n, Ns::Slide, "sldId")).map(|n| {
        let id = xml
            .find_attribute(n, Ns::Link, "id")
            .map(|a| a.value.as_ref());
        let target = id.and_then(|id| targets.get(id).copied().flatten());
        target.ok_or(Refusal("a slide is missing"))
    });
    let slides = slides.collect::<Result<Vec<_>, _>>()?;
    let mut sorted = slides.clone();
    sorted.sort_unstable();
    if sorted.windows(2).any(|w| w[0] == w[1]) {
        return Err(Refusal("a slide is listed twice"));
    }
    let mut all = xml.descendants(0);
    let guarded = all.any(|n| xml.is(n, Ns::Slide, "modifyVerifier"));
    Ok((slides, guarded))
}

/// What each slide is known by: its number in the presentation's list, and what PowerPoint wrote
/// into it when it was made.
pub(crate) fn ids(parts: &Parts, main: usize) -> Result<Vec<Mark>, Refusal> {
    let (slides_parts, _) = order(parts, main)?;
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let list = xml.child(0, Ns::Slide, "sldIdLst");
    let slides = list.into_iter().flat_map(|l| xml.children(l));
    let slides = slides.filter(|&n| xml.is(n, Ns::Slide, "sldId"));
    let marks = slides.zip(slides_parts).map(|(node, part)| {
        let source = parts.text(part)?;
        let own = Xml::parse(&source, parts)?;
        let named = |&n: &usize| own.nodes[n].local() == "creationId";
        let mut named = (0..own.nodes.len()).filter(named);
        let made = named.find_map(|n| own.attribute(n, "val"));
        Ok(Mark {
            number: xml.attribute(node, "id").unwrap_or_default().to_owned(),
            made: made.map(str::to_owned),
        })
    });
    marks.collect()
}

fn slide(found: &[Found]) -> Slide {
    let shapes = found.iter().map(|shape| Shape {
        name: shape.name.clone(),
        title: shape.title,
        paragraphs: shape.paragraphs.iter().map(Runs::paragraph).collect(),
    });
    Slide {
        shapes: shapes.collect(),
    }
}

pub(crate) fn outline(parts: &Parts, main: usize) -> Result<Outline, Refusal> {
    let mut slides = Vec::new();
    for part in order(parts, main)?.0 {
        let source = parts.text(part)?;
        let xml = Xml::parse(&source, parts)?;
        slides.push(slide(&shapes(&xml)?));
    }
    Ok(Outline::Slides(slides))
}

type Wanted<'a> = BTreeMap<usize, BTreeMap<(usize, usize), Vec<&'a TextChange>>>;

fn grouped(edits: &[Edit]) -> Result<Wanted<'_>, Refusal> {
    let mut wanted = Wanted::new();
    for edit in edits {
        let Edit::Slide {
            slide,
            shape,
            paragraph,
            change,
        } = edit
        else {
            return Err(Refusal("that edit doesn't apply to a presentation"));
        };
        let slide = wanted.entry(*slide).or_default();
        slide.entry((*shape, *paragraph)).or_default().push(change);
    }
    Ok(wanted)
}

/// Puts the first run into a paragraph, formatted as its end is.
fn typed(xml: &Xml, paragraph: usize, text: &str, splices: &mut Splices) {
    let p = xml.nodes[paragraph].prefix();
    let end = xml.child(paragraph, Ns::Drawing, "endParaRPr");
    let format = end.map(|end| {
        let source = &xml.source[xml.nodes[end].span.clone()];
        source.replace("endParaRPr", "rPr")
    });
    let format = format.unwrap_or_default();
    let made = format!("<{p}r>{format}<{p}t>{}</{p}t></{p}r>", escape(text));
    match end {
        Some(end) => {
            let at = xml.nodes[end].span.start;
            splices.replace(at..at, made);
        }
        None => append(xml, paragraph, &made, splices),
    }
}

/// Edit one slide part, noting in `expected` how it must then read.
fn edited(
    parts: &Parts,
    part: usize,
    wanted: &BTreeMap<(usize, usize), Vec<&TextChange>>,
    expected: &mut Slide,
) -> Result<Option<String>, Refusal> {
    let source = parts.text(part)?;
    let xml = Xml::parse(&source, parts)?;
    let found = shapes(&xml)?;
    let mut splices = Splices::default();
    for (&(shape, paragraph), changes) in wanted {
        let shape_found = found.get(shape).ok_or(Refusal("no such shape"))?;
        let runs = shape_found.paragraphs.get(paragraph);
        let runs = runs.ok_or(Refusal("no such paragraph"))?;
        if let Some(text) = first(runs, shape_found.locked, changes)? {
            typed(&xml, shape_found.nodes[paragraph], text, &mut splices);
            expected.shapes[shape].paragraphs[paragraph].text = text.to_owned();
            continue;
        }
        let Some((rewrites, whole)) = runs.plan(changes)? else {
            continue;
        };
        for (node, new) in rewrites {
            text::write(&xml, node, &new, false, &mut splices)?;
        }
        expected.shapes[shape].paragraphs[paragraph] = relocked(runs, whole, changes);
    }
    if splices.is_empty() {
        return Ok(None);
    }
    splices.apply(&source).map(Some)
}

pub(crate) fn plan(parts: &Parts, main: usize, edits: &[Edit]) -> Result<Option<Plan>, Refusal> {
    let wanted = grouped(edits)?;
    let (order, guarded) = order(parts, main)?;
    let Outline::Slides(mut expected) = outline(parts, main)? else {
        return Err(Refusal("the presentation is unreadable"));
    };
    let mut replace = Vec::new();
    for (index, changes) in wanted {
        let &part = order.get(index).ok_or(Refusal("no such slide"))?;
        if let Some(text) = edited(parts, part, &changes, &mut expected[index])? {
            replace.push((part, text));
        }
    }
    if replace.is_empty() {
        return Ok(None);
    }
    if guarded {
        return Err(Refusal("the presentation is protected"));
    }
    Ok(Some(Plan {
        replace,
        remove: Vec::new(),
        add: Vec::new(),
        stale_caches: Vec::new(),
        expected: Expected::Outline(Outline::Slides(expected)),
    }))
}
