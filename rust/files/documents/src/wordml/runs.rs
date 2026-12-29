//! Cutting a paragraph's runs, so that part of one can look different or go to
//! another paragraph.

use super::model::TextFormat;
use super::props::{self, Kind};
use crate::{
    Refusal,
    text::Runs,
    xml::{Ns, Xml, escape},
};
use std::{collections::HashMap, ops::Range};

/// What may be formatted and moved although no text can be typed over it.
const HARMLESS: [&str; 3] = [
    "the range crosses a tab",
    "the range crosses a line or page break",
    "the range crosses a special hyphen",
];

const LOST: Refusal = Refusal("the text there holds markup that an edit would lose");

/// The first reason nothing in these ranges may be touched. They are in order, and none is in
/// another.
pub(crate) fn locked(runs: &Runs, ranges: &[Range<usize>]) -> Result<(), Refusal> {
    let mut inside = runs.0.iter().zip(runs.spans()).filter(|(_, (start, end))| {
        let next = ranges.partition_point(|range| range.end <= *start);
        ranges.get(next).is_some_and(|range| range.start < *end)
    });
    let reason = inside.find_map(|(item, _)| item.lock.filter(|r| !HARMLESS.contains(r)));
    reason.map_or(Ok(()), |reason| Err(Refusal(reason)))
}

/// A run and the stretch of the paragraph's text it holds.
pub(crate) struct Run {
    pub node: usize,
    pub start: usize,
    pub end: usize,
}

pub(crate) fn listed(runs: &Runs) -> Vec<Run> {
    let mut found: Vec<Run> = Vec::new();
    for (item, (start, end)) in runs.0.iter().zip(runs.spans()) {
        let Some((node, _)) = item.place else {
            continue;
        };
        match found.last_mut().filter(|last| last.node == node) {
            Some(last) => last.end = end,
            None => found.push(Run { node, start, end }),
        }
    }
    found
}

/// Where each element in the runs stands in the paragraph's text. **It is made once for a
/// paragraph**: a long one can have thousands of runs, and each needs it.
pub(crate) type Places = HashMap<usize, (usize, usize)>;

pub(crate) fn places(runs: &Runs) -> Places {
    let each = runs.0.iter().zip(runs.spans());
    each.filter_map(|(item, span)| Some((item.place?.1, span)))
        .collect()
}

/// Where an element of a paragraph starts in the source, and the stretch of the text that it is.
pub(crate) type Element = (usize, (usize, usize));

/// All of them, in order. Made once for a paragraph too, to find what is inside another element.
pub(crate) fn elements(xml: &Xml, runs: &Runs) -> Vec<Element> {
    let each = runs.0.iter().zip(runs.spans());
    let each = each.filter_map(|(item, span)| Some((xml.nodes[item.element?].span.start, span)));
    let mut found: Vec<Element> = each.collect();
    found.sort_by_key(|(start, _)| *start);
    found
}

/// The stretch of the text that stands in this part of the source, if any does.
pub(crate) fn within(elements: &[Element], source: &Range<usize>) -> Option<(usize, usize)> {
    let place = |at: usize| elements.partition_point(|(start, _)| *start < at);
    let inside = elements.get(place(source.start)..place(source.end))?;
    Some((inside.first()?.1.0, inside.last()?.1.1))
}

/// The part of a run between two offsets of the paragraph, which mustn't be
/// empty, as an element of its own with these properties. What isn't text goes with what it stands in front
/// of, or with the last part.
pub(crate) fn part(
    xml: &Xml,
    places: &Places,
    run: &Run,
    range: &Range<usize>,
    properties: &str,
) -> Result<String, Refusal> {
    let element = &xml.nodes[run.node];
    // Text beside the elements isn't shown, and would go unnoticed.
    if element.marked || !element.text.trim().is_empty() {
        return Err(LOST);
    }
    let open = &xml.source[element.span.start..element.content.start];
    let mut made = format!("{open}{properties}");
    let mut at = run.start;
    let last = range.end == run.end;
    for child in xml.children(run.node) {
        if xml.is(child, Ns::Word, "rPr") {
            continue;
        }
        let node = &xml.nodes[child];
        let source = &xml.source[node.span.clone()];
        let Some(&(start, end)) = places.get(&child) else {
            if range.contains(&at) || (last && at == range.end) {
                made.push_str(source);
            }
            continue;
        };
        at = end;
        if start >= range.start && end <= range.end && start < end {
            made.push_str(source);
            continue;
        }
        let (from, to) = (start.max(range.start), end.min(range.end));
        if from < to {
            if node.marked || !node.children.is_empty() {
                return Err(LOST);
            }
            // Only text can be longer than the one character others count as.
            let shown = if xml.preserves(child) {
                node.text.as_str()
            } else {
                node.text.trim_matches([' ', '\t', '\r', '\n'])
            };
            let kept: String = shown.chars().skip(from - start).take(to - from).collect();
            let name = node.qname;
            let declared = xml.declared(child);
            made += &format!(
                "<{name}{declared} xml:space=\"preserve\">{}</{name}>",
                escape(&kept)
            );
        }
    }
    Ok(format!("{made}</{}>", element.qname))
}

/// A run's own properties as they are.
pub(crate) fn properties<'x>(xml: &'x Xml, run: usize) -> &'x str {
    let own = xml.child(run, Ns::Word, "rPr");
    own.map_or("", |n| &xml.source[xml.nodes[n].span.clone()])
}

/// The runs a range covers, cut where it starts and ends, with the format set
/// inside it: each run's element and what to put in its place.
pub(crate) fn formatted(
    xml: &Xml,
    runs: &Runs,
    range: &Range<usize>,
    format: &TextFormat,
    clear: bool,
) -> Result<Vec<(usize, String)>, Refusal> {
    wrapped(xml, runs, range, (format, clear), ("", ""))
}

/// The same with something in front of the range, and something behind it.
pub(crate) fn wrapped(
    xml: &Xml,
    runs: &Runs,
    range: &Range<usize>,
    (format, clear): (&TextFormat, bool),
    (open, close): (&str, &str),
) -> Result<Vec<(usize, String)>, Refusal> {
    let mut found = Vec::new();
    let (mut opened, places) = (false, places(runs));
    for run in listed(runs) {
        if run.start >= range.end || run.end <= range.start {
            continue;
        }
        let p = xml.nodes[run.node].prefix();
        let own = xml.child(run.node, Ns::Word, "rPr");
        let sets = props::run_sets(xml, own, p, format, clear)?;
        let new = props::rebuilt(xml, own, p, Kind::Run, &sets)?;
        let old = properties(xml, run.node);
        let cuts = [
            run.start,
            range.start.max(run.start),
            range.end.min(run.end),
            run.end,
        ];
        let mut made = String::new();
        for (at, props) in [(0, old), (1, new.as_str()), (2, old)] {
            let piece = cuts[at]..cuts[at + 1];
            if piece.is_empty() {
                continue;
            }
            let ends = at == 1 && piece.end == range.end;
            if at == 1 && !opened {
                made += open;
                opened = true;
            }
            made += &part(xml, &places, &run, &piece, props)?;
            if ends {
                made += close;
            }
        }
        found.push((run.node, made));
    }
    Ok(found)
}
