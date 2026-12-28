//! The text of shapes: formatting part of a paragraph, its alignment and
//! bullet, and splitting and joining paragraphs.

use super::props::{self, Sets};
use crate::{
    Align, ListKind, Refusal, TextFormat,
    slides::Found,
    text::Runs,
    xml::{Ns, Splices, Xml, escape},
};
use std::ops::Range;

const BREAK: &str = "the range crosses a line break";
const NO_RANGE: Refusal = Refusal("the range isn't in the paragraph");
const LOST: Refusal = Refusal("the text there holds markup that an edit would lose");

/// A paragraph that is as the caller saw it and free to change.
pub(crate) fn paragraph<'f>(
    found: &'f [Found],
    text: usize,
    paragraph: usize,
    seen: &str,
) -> Result<(usize, &'f Runs), Refusal> {
    let shape = found.get(text).ok_or(Refusal("no such shape"))?;
    let runs = shape.paragraphs.get(paragraph);
    let runs = runs.ok_or(Refusal("no such paragraph"))?;
    if runs.paragraph().text != seen {
        return Err(Refusal("the paragraph changed since it was read"));
    }
    if let Some(reason) = shape.locked {
        return Err(Refusal(reason));
    }
    Ok((shape.nodes[paragraph], runs))
}

fn source<'x>(xml: &'x Xml, node: Option<usize>) -> &'x str {
    node.map_or("", |n| &xml.source[xml.nodes[n].span.clone()])
}

/// A paragraph's own properties come first and those of its end last. In any other
/// order, what goes to which side of a cut would differ from what is shown.
fn ordered(xml: &Xml, paragraph: usize) -> Result<(), Refusal> {
    let children = &xml.nodes[paragraph].children;
    let sound = children.iter().enumerate().all(|(at, &n)| {
        let first = !xml.is(n, Ns::Drawing, "pPr") || at == 0;
        first && (!xml.is(n, Ns::Drawing, "endParaRPr") || at + 1 == children.len())
    });
    let why = "the paragraph's markup is out of order";
    sound.then_some(()).ok_or(Refusal(why))
}

/// Part of a run's text as a run of its own, with these properties.
fn part(xml: &Xml, run: usize, text: &str, properties: &str) -> Result<String, Refusal> {
    let element = &xml.nodes[run];
    let known = |&n: &usize| {
        let node = &xml.nodes[n];
        node.ns == Ns::Drawing && matches!(node.local(), "rPr" | "t")
    };
    // Only the first text element of a run is shown.
    let texts = xml.children(run).filter(|&n| xml.is(n, Ns::Drawing, "t"));
    let stray = element.marked || !element.text.trim().is_empty() || texts.count() > 1;
    if stray || !xml.children(run).all(|n| known(&n)) {
        return Err(LOST);
    }
    let open = &xml.source[element.span.start..element.content.start];
    let t = xml.child(run, Ns::Drawing, "t");
    if t.is_some_and(|t| xml.nodes[t].marked || !xml.nodes[t].children.is_empty()) {
        return Err(LOST);
    }
    let declared = t.map(|t| xml.declared(t)).unwrap_or_default();
    let t = t.map_or("t", |t| xml.nodes[t].qname);
    let name = element.qname;
    Ok(format!(
        "{open}{properties}<{t}{declared}>{}</{t}></{name}>",
        escape(text)
    ))
}

/// The runs with where each stands.
fn listed(runs: &Runs) -> impl Iterator<Item = (usize, &str, usize, usize)> {
    let each = runs.0.iter().zip(runs.spans());
    each.filter_map(|(item, (start, end))| Some((item.place?.0, item.text.as_str(), start, end)))
}

pub(crate) fn format(
    xml: &Xml,
    runs: &Runs,
    range: &Range<usize>,
    (format, clear): (&TextFormat, bool),
    out: &mut Splices,
) -> Result<(), Refusal> {
    if range.start > range.end || range.end > runs.paragraph().text.chars().count() {
        return Err(NO_RANGE);
    }
    let inside = |start: usize, end: usize| start < range.end && end > range.start;
    let mut held = runs.0.iter().zip(runs.spans());
    let reason = held.find_map(|(item, (start, end))| {
        item.lock
            .filter(|&reason| inside(start, end) && reason != BREAK)
    });
    if let Some(reason) = reason {
        return Err(Refusal(reason));
    }
    for (run, text, start, end) in listed(runs) {
        if !inside(start, end) {
            continue;
        }
        let a = xml.nodes[run].prefix();
        let own = xml.child(run, Ns::Drawing, "rPr");
        let sets = props::run_sets(a, format, clear)?;
        let new = props::rebuilt(xml, own, &format!("{a}rPr"), props::RUN, &sets)?;
        let old = source(xml, own);
        let cuts = [start, range.start.max(start), range.end.min(end), end];
        let mut made = String::new();
        for (at, properties) in [(0, old), (1, new.as_str()), (2, old)] {
            let piece = cuts[at]..cuts[at + 1];
            if !piece.is_empty() {
                let text = text.chars().skip(piece.start - start);
                let text: String = text.take(piece.len()).collect();
                made += &part(xml, run, &text, properties)?;
            }
        }
        out.replace(xml.nodes[run].span.clone(), made);
    }
    Ok(())
}

/// What a paragraph's own properties are to say.
pub(crate) struct Look {
    pub align: Option<Align>,
    pub level: Option<u8>,
    /// `Some(None)` shows no bullet.
    pub list: Option<Option<ListKind>>,
}

pub(crate) fn look(
    xml: &Xml,
    paragraph: usize,
    look: &Look,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let a = xml.nodes[paragraph].prefix();
    let mut sets = Sets::default();
    if let Some(align) = look.align {
        let value = match align {
            Align::Left => "l",
            Align::Center => "ctr",
            Align::Right => "r",
            Align::Justify => "just",
        };
        sets.attributes.push(("algn", Some(value.to_owned())));
    }
    if let Some(level) = look.level {
        if level > 8 {
            return Err(Refusal("text can be indented eight levels"));
        }
        sets.attributes.push(("lvl", Some(level.to_string())));
    }
    let own = xml.child(paragraph, Ns::Drawing, "pPr");
    if let Some(list) = look.list {
        sets.dropped = vec!["buNone", "buAutoNum", "buChar", "buBlip"];
        sets.children.push(match list {
            None => ("buNone", format!("<{a}buNone/>")),
            Some(ListKind::Number) => {
                let made = format!("<{a}buAutoNum type=\"arabicPeriod\"/>");
                ("buAutoNum", made)
            }
            Some(ListKind::Bullet) => ("buChar", format!("<{a}buChar char=\"\u{2022}\"/>")),
        });
        let indented = own.is_some_and(|p| xml.attribute(p, "marL").is_some());
        if list.is_some() && !indented {
            // Room for the bullet: three eighths of an inch.
            sets.attributes.push(("marL", Some("342900".to_owned())));
            sets.attributes.push(("indent", Some("-342900".to_owned())));
        }
    }
    if sets.attributes.is_empty() && sets.children.is_empty() {
        return Ok(());
    }
    let made = props::rebuilt(xml, own, &format!("{a}pPr"), props::PARAGRAPH, &sets)?;
    match own {
        Some(own) => out.replace(xml.nodes[own].span.clone(), made),
        None => crate::draft::prepend(xml, paragraph, &made, out),
    }
    Ok(())
}

pub(crate) fn split(
    xml: &Xml,
    paragraph: usize,
    runs: &Runs,
    at: usize,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let element = &xml.nodes[paragraph];
    let length = runs.paragraph().text.chars().count();
    if at > length {
        return Err(NO_RANGE);
    }
    ordered(xml, paragraph)?;
    let props = xml.child(paragraph, Ns::Drawing, "pPr");
    let (name, declared) = (element.qname, xml.declared(paragraph));
    let between = format!("</{name}><{name}{declared}>{}", source(xml, props));
    let end = xml.child(paragraph, Ns::Drawing, "endParaRPr");
    if element.empty {
        let after = element.span.end;
        out.replace(after..after, format!("<{name}{declared}></{name}>"));
        return Ok(());
    }
    if at == length {
        // The new one's text is to look like the last run.
        let last = listed(runs).last().map(|r| r.0);
        let last = last.and_then(|r| xml.child(r, Ns::Drawing, "rPr"));
        let place = end.map_or(element.content.end, |e| xml.nodes[e].span.start);
        let made = match (end, last) {
            (None, Some(last)) => {
                let mark = source(xml, Some(last)).replace("rPr", "endParaRPr");
                format!("{between}{mark}")
            }
            _ => between,
        };
        out.replace(place..place, made);
        return Ok(());
    }
    let mut spans = runs.spans().into_iter();
    let held = xml.children(paragraph).filter(|&n| {
        let known = xml.nodes[n].ns == Ns::Drawing;
        !(known && matches!(xml.nodes[n].local(), "pPr" | "endParaRPr"))
    });
    for child in held {
        // Every child is one item, but a run or field with no text element.
        let worded = ["r", "fld"].iter().any(|n| xml.is(child, Ns::Drawing, n));
        let counted = !worded || xml.child(child, Ns::Drawing, "t").is_some();
        let (start, stop) = match counted {
            true => spans.next().ok_or(NO_RANGE)?,
            false => continue,
        };
        let span = &xml.nodes[child].span;
        if start < at && at < stop {
            let (text, own) = (
                xml.child(child, Ns::Drawing, "t"),
                xml.child(child, Ns::Drawing, "rPr"),
            );
            let text = text.map_or("", |t| xml.nodes[t].text.as_str());
            if !xml.is(child, Ns::Drawing, "r") {
                return Err(Refusal("the range crosses a field"));
            }
            let own = source(xml, own);
            let (first, second): (String, String) = (
                text.chars().take(at - start).collect(),
                text.chars().skip(at - start).collect(),
            );
            let first = part(xml, child, &first, own)?;
            let second = part(xml, child, &second, own)?;
            out.replace(span.clone(), format!("{first}{between}{second}"));
            return Ok(());
        }
        if start >= at {
            out.replace(span.start..span.start, between);
            return Ok(());
        }
    }
    Err(NO_RANGE)
}

/// Puts the next paragraph's content at the end of this one.
pub(crate) fn join(
    xml: &Xml,
    paragraph: usize,
    next: usize,
    out: &mut Splices,
) -> Result<(), Refusal> {
    // Two cells' paragraphs follow each other here but stand apart.
    let around = |node: usize| {
        (0..node)
            .rev()
            .find(|&n| xml.nodes[n].children.contains(&node))
    };
    if around(paragraph) != around(next) {
        return Err(Refusal("no paragraph follows that one directly"));
    }
    ordered(xml, paragraph)?;
    ordered(xml, next)?;
    if !xml.portable(next, paragraph) {
        let why = "the slide's markup is written in a way this editor can't add to";
        return Err(Refusal(why));
    }
    let element = &xml.nodes[next];
    let props = xml.child(next, Ns::Drawing, "pPr");
    let from = props.map_or(element.content.start, |p| xml.nodes[p].span.end);
    let moved = &xml.source[from..element.content.end];
    // One end is enough: the later one's, if it has any.
    let theirs = xml.child(next, Ns::Drawing, "endParaRPr").is_some();
    match xml.child(paragraph, Ns::Drawing, "endParaRPr") {
        Some(end) if theirs => out.replace(xml.nodes[end].span.clone(), moved),
        Some(end) => {
            let at = xml.nodes[end].span.start;
            out.replace(at..at, moved);
        }
        None => crate::draft::append(xml, paragraph, moved, out),
    }
    out.replace(element.span.clone(), "");
    Ok(())
}
