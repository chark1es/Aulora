//! Works out a structural edit twice: as splices of the XML, and as what the
//! model must then be. The two are compared when the result is read again.

use super::model::{
    self, Addresses, Align, Block, CellModel, ListItem, Lists, ParagraphModel, RowModel,
    TableModel, TextFormat, WordModel,
};
use super::props::{self, Kind, NO_PREFIX};
use super::tables::{self, SECTION, Table, removable};
use super::{WordEdit, lists, runs};
use crate::{
    Expected, Plan, Refusal,
    draft::{Draft, append},
    parts::{self, Parts},
    shown::Shown,
    text::{Locked, Runs},
    word::{self, Body},
    xml::{Ns, Splices, Xml, escape_value, writable},
};
use std::{collections::HashSet, ops::Range};

const NO_PARAGRAPH: Refusal = Refusal("no such paragraph");
const NO_RANGE: Refusal = Refusal("the range isn't in the paragraph");
const TRACKED: Refusal = Refusal("the range crosses a tracked change");
const UNORDERED: Refusal = Refusal("the paragraph's markup is out of order");
const HIDDEN: Refusal = Refusal("part of the document stands where this editor can't show it");

const LINKED: Refusal = Refusal("a part of that text is a link already");
/// Browsers and Office take no more.
const LONGEST: usize = 2048;

/// What the engine has to know to make a link or to take one away.
#[derive(Default)]
struct Linking {
    /// The new relationship, and the namespace that it is named in.
    id: Option<String>,
    space: String,
    /// The character styles that make a text look like a link.
    styles: Vec<String>,
}

/// How a new link looks, as Word shows it. A style for it may not be there.
fn link_look() -> TextFormat {
    TextFormat {
        underline: Some(true),
        color: Some("0563C1".to_owned()),
        ..TextFormat::default()
    }
}

/// Only what leads to a page or to a person. Anything else could start a program.
fn addressed(target: &str) -> Result<(), Refusal> {
    let lower = target.to_ascii_lowercase();
    let mut kinds = ["https://", "http://", "mailto:"].into_iter();
    let rest = kinds.find_map(|kind| lower.strip_prefix(kind));
    let sound = |c: char| writable(c) && !c.is_control() && !c.is_whitespace();
    if rest.is_none_or(str::is_empty) || !target.chars().all(sound) {
        return Err(Refusal("a link leads to https://, http:// or mailto:"));
    }
    if target.len() > LONGEST {
        return Err(Refusal("the address is too long"));
    }
    Ok(())
}

/// The document part and what stands in it.
struct Editing<'a, 'x> {
    xml: &'a Xml<'x>,
    body: Body,
}

impl<'a, 'x> Editing<'a, 'x> {
    fn new(xml: &'a Xml<'x>) -> Result<Self, Refusal> {
        let body = word::body(xml)?;
        Ok(Self { xml, body })
    }

    /// A paragraph that is as the caller saw it and free to change.
    fn paragraph(&self, index: usize, seen: Option<&str>) -> Result<usize, Refusal> {
        let &(node, lock) = self.body.paragraphs.get(index).ok_or(NO_PARAGRAPH)?;
        if seen.is_some_and(|seen| self.body.runs[index].paragraph().text != seen) {
            return Err(Refusal("the paragraph changed since it was read"));
        }
        if let Some(reason) = lock {
            return Err(Refusal(reason));
        }
        if self.xml.nodes[node].prefix().is_empty() {
            return Err(NO_PREFIX);
        }
        // What a new or a joined paragraph takes over has to come first.
        let props = self.properties(node);
        if props.is_some() && props != self.xml.children(node).next() {
            return Err(UNORDERED);
        }
        Ok(node)
    }

    fn properties(&self, paragraph: usize) -> Option<usize> {
        self.xml.child(paragraph, Ns::Word, "pPr")
    }

    fn source(&self, node: Option<usize>) -> &'x str {
        node.map_or("", |n| &self.xml.source[self.xml.nodes[n].span.clone()])
    }

    /// The paragraph's mark must not be a tracked change of its own, since that
    /// says how the paragraph joins the next.
    fn settled(&self, paragraph: usize) -> Result<Option<usize>, Refusal> {
        let props = self.properties(paragraph);
        let tracked = |n: usize| {
            let name = self.xml.nodes[n].local();
            let own = ["ins", "del", "moveFrom", "moveTo", "pPrChange", "rPrChange"];
            self.xml.nodes[n].ns == Ns::Word && own.contains(&name)
        };
        if props.is_some_and(|p| self.xml.descendants(p).any(tracked)) {
            return Err(TRACKED);
        }
        Ok(props)
    }

    fn ends_section(&self, props: Option<usize>) -> bool {
        props.is_some_and(|p| self.xml.child(p, Ns::Word, "sectPr").is_some())
    }

    /// The element around a paragraph, and the paragraph's place in it.
    fn around(&self, node: usize) -> Result<(usize, usize), Refusal> {
        let holds = |n: &usize| self.xml.nodes[*n].children.contains(&node);
        let parent = (0..node).rev().find(holds).ok_or(NO_PARAGRAPH)?;
        let mut children = self.xml.children(parent);
        let place = children.position(|n| n == node);
        Ok((parent, place.ok_or(NO_PARAGRAPH)?))
    }

    fn format_text(
        &self,
        index: usize,
        range: &Range<usize>,
        (format, clear): (&TextFormat, bool),
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let found = &self.body.runs[index];
        runs::locked(found, std::slice::from_ref(range))?;
        for (node, made) in runs::formatted(self.xml, found, range, format, clear)? {
            out.replace(self.xml.nodes[node].span.clone(), made);
        }
        Ok(())
    }

    fn link(
        &self,
        index: usize,
        range: &Range<usize>,
        linking: &Linking,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let (paragraph, found) = (self.body.paragraphs[index].0, &self.body.runs[index]);
        if range.is_empty() {
            return Err(NO_RANGE);
        }
        let all = model::links(self.xml, paragraph, found, &Addresses::new()).into_iter();
        let touched = all.filter(|(_, link)| link.start < range.end && range.start < link.end);
        let touched: Vec<_> = touched.collect();
        match (&linking.id, touched.as_slice()) {
            (None, []) => Err(Refusal("no link is there")),
            (None, all) => {
                let ranges = all.iter().map(|(_, link)| link.start..link.end);
                runs::locked(found, &ranges.collect::<Vec<_>>())?;
                let runs = runs::listed(found);
                let mut each = all.iter();
                each.try_for_each(|(node, _)| self.unlink(*node, &runs, linking, out))
            }
            (Some(id), [(node, link)]) if link.start <= range.start && range.end <= link.end => {
                let whole = link.start..link.end;
                runs::locked(found, std::slice::from_ref(&whole))?;
                self.relink(*node, id, linking, out)
            }
            (Some(id), []) => self.new_link(paragraph, range, id, linking, found, out),
            _ => Err(LINKED),
        }
    }

    /// The prefix to name a relationship with, and what declares it if nothing does yet.
    fn link_prefix(&self, node: usize, linking: &Linking) -> (String, String) {
        let scope = self.xml.scope(node);
        let known = scope
            .iter()
            .filter(|(prefix, (ns, _))| *ns == Ns::Link && !prefix.is_empty());
        if let Some(prefix) = known.map(|(prefix, _)| *prefix).min() {
            return (prefix.to_owned(), String::new());
        }
        // One that means something else has to go on meaning that.
        let mut free = (0..).map(|n| {
            if n == 0 {
                "r".to_owned()
            } else {
                format!("r{n}")
            }
        });
        let prefix = free.find(|prefix| !scope.contains_key(prefix.as_str()));
        let prefix = prefix.unwrap_or_default();
        let declared = format!(" xmlns:{prefix}=\"{}\"", linking.space);
        (prefix, declared)
    }

    fn new_link(
        &self,
        paragraph: usize,
        range: &Range<usize>,
        id: &str,
        linking: &Linking,
        found: &Runs,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        runs::locked(found, std::slice::from_ref(range))?;
        let own = &self.xml.nodes[paragraph];
        let (prefix, declared) = self.link_prefix(paragraph, linking);
        let name = format!("{}hyperlink", own.prefix());
        let open = format!("<{name}{declared} {prefix}:id=\"{}\">", escape_value(id));
        let close = format!("</{name}>");
        let look = link_look();
        let made = runs::wrapped(self.xml, found, range, (&look, false), (&open, &close))?;
        let children: HashSet<usize> = own.children.iter().copied().collect();
        for (node, made) in made {
            if !children.contains(&node) {
                let why = "a link can't begin, end or go through a control or a change";
                return Err(Refusal(why));
            }
            out.replace(self.xml.nodes[node].span.clone(), made);
        }
        Ok(())
    }

    /// Another address for a link that is there.
    fn relink(
        &self,
        node: usize,
        id: &str,
        linking: &Linking,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let element = &self.xml.nodes[node];
        let (prefix, declared) = self.link_prefix(node, linking);
        let new = format!("{declared} {prefix}:id=\"{}\"", escape_value(id));
        let at = element.span.start + 1 + element.qname.len();
        out.replace(at..at, new);
        let old = [
            (Ns::Link, "id"),
            (Ns::Word, "anchor"),
            (Ns::None, "anchor"),
            (Ns::Word, "docLocation"),
            (Ns::None, "docLocation"),
        ];
        for (ns, name) in old {
            if let Some(attribute) = self.xml.find_attribute(node, ns, name) {
                out.replace(attribute.span.clone(), "");
            }
        }
        Ok(())
    }

    /// Leaves the text of a link, without the look of one.
    fn unlink(
        &self,
        node: usize,
        runs: &[runs::Run],
        linking: &Linking,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let (xml, element) = (self.xml, &self.xml.nodes[node]);
        // What stands in it may need a name that only it explains. The text itself needs none.
        let used = |name: &str| {
            xml.descendants(node).any(|n| {
                let own = &xml.nodes[n];
                xml.source[own.span.start..own.content.start].contains(name)
            })
        };
        let declared = xml.declared(node);
        let needed = declared.split("xmlns").skip(1).any(|one| {
            let name = one
                .strip_prefix(':')
                .and_then(|rest| rest.split('=').next());
            name.is_none_or(|name| used(&format!("{}:", name.trim())))
        });
        if needed {
            return Err(NO_PREFIX);
        }
        out.replace(element.span.start..element.content.start, "");
        out.replace(element.content.end..element.span.end, "");
        let from = runs.partition_point(|run| xml.nodes[run.node].span.start < element.span.start);
        let inside = runs[from..].iter();
        let inside = inside.take_while(|run| xml.nodes[run.node].span.start < element.span.end);
        for run in inside {
            let Some(own) = xml.child(run.node, Ns::Word, "rPr") else {
                continue;
            };
            let mut sets: Vec<props::Set> = vec![("color", None), ("u", None)];
            let style = xml.child(own, Ns::Word, "rStyle");
            let style = style.and_then(|style| xml.own(style, "val"));
            if style.is_some_and(|style| linking.styles.iter().any(|own| own == style)) {
                sets.push(("rStyle", None));
            }
            let p = xml.nodes[run.node].prefix();
            let made = props::rebuilt(xml, Some(own), p, Kind::Run, &sets)?;
            out.replace(xml.nodes[own].span.clone(), made);
        }
        Ok(())
    }

    fn format_paragraph(
        &self,
        node: usize,
        sets: &[props::Set],
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let p = self.xml.nodes[node].prefix();
        let own = self.properties(node);
        let made = props::rebuilt(self.xml, own, p, Kind::Paragraph, sets)?;
        match own {
            Some(own) => out.replace(self.xml.nodes[own].span.clone(), made),
            None => crate::draft::prepend(self.xml, node, &made, out),
        }
        Ok(())
    }

    /// The offsets a paragraph's child covers, by what is shown of it. This has to
    /// count as the model does: an element this editor doesn't know is one
    /// character there, whether or not it is a run.
    fn extent(&self, elements: &[runs::Element], child: usize, at: usize) -> Range<usize> {
        let inside = runs::within(elements, &self.xml.nodes[child].span);
        inside.map_or(at..at, |(start, end)| start..end)
    }

    fn split(
        &self,
        index: usize,
        node: usize,
        at: usize,
        out: &mut Splices,
    ) -> Result<(), Refusal> {
        let (xml, found) = (self.xml, &self.body.runs[index]);
        let element = &xml.nodes[node];
        let shown = found.paragraph();
        if at > shown.text.chars().count() {
            return Err(NO_RANGE);
        }
        let spans = found.spans();
        let cut = spans.iter().any(|(start, end)| *start < at && at < *end);
        let mut held = shown.locked.iter().filter(|_| cut);
        let mut whole = shown.locked.iter().filter(|l| word::whole(l.reason));
        let inside = |l: &&Locked| l.start < at && at < l.end;
        if let Some(inside) = held.find(inside).or_else(|| whole.find(inside)) {
            return Err(Refusal(inside.reason));
        }
        let props = self.settled(node)?;
        let p = element.prefix();
        let declared = xml.declared(node);
        let between = format!(
            "</{0}><{0}{declared}>{1}",
            element.qname,
            self.source(props)
        );
        if self.ends_section(props) {
            // The section ends with the later of the two.
            self.format_paragraph(node, &[("sectPr", None)], out)?;
        }
        let (mut offset, mut place) = (0, element.content.end);
        let elements = runs::elements(xml, found);
        for child in xml.children(node).filter(|&n| Some(n) != props) {
            let extent = self.extent(&elements, child, offset);
            let span = &xml.nodes[child].span;
            offset = extent.end;
            if extent.start < at && at < extent.end {
                if !xml.is(child, Ns::Word, "r") {
                    let why = "a paragraph can't be split inside a link or a control";
                    return Err(Refusal(why));
                }
                let run = runs::Run {
                    node: child,
                    start: extent.start,
                    end: extent.end,
                };
                let (own, places) = (runs::properties(xml, child), runs::places(found));
                let before = runs::part(xml, &places, &run, &(extent.start..at), own)?;
                let after = runs::part(xml, &places, &run, &(at..extent.end), own)?;
                out.replace(span.clone(), format!("{before}{between}{after}"));
                return Ok(());
            }
            // What closes a range stays with what it closes.
            let closes = xml.nodes[child].local().ends_with("End");
            if extent.start >= at && !(extent.is_empty() && closes) {
                place = span.start;
                break;
            }
        }
        if at < shown.text.chars().count() {
            out.replace(place..place, between);
            return Ok(());
        }
        // Nothing follows, so the new one gets a run to type in, like the last.
        let last = runs::listed(found);
        let last = last.last().map_or("", |r| runs::properties(xml, r.node));
        let run = format!("<{p}r>{last}<{p}t></{p}t></{p}r>");
        if element.empty {
            let end = element.span.end;
            out.replace(
                end..end,
                format!("<{0}{declared}>{run}</{0}>", element.qname),
            );
        } else {
            out.replace(place..place, format!("{between}{run}"));
        }
        Ok(())
    }

    fn join(&self, node: usize, index: usize, out: &mut Splices) -> Result<(), Refusal> {
        let (parent, place) = self.around(node)?;
        let next = self.xml.nodes[parent].children.get(place + 1).copied();
        let next = next.filter(|&n| self.xml.is(n, Ns::Word, "p"));
        let next = next.ok_or(Refusal("no paragraph follows that one directly"))?;
        self.paragraph(index + 1, None)?;
        let (own, theirs) = (self.settled(node)?, self.settled(next)?);
        if self.ends_section(own) || self.ends_section(theirs) {
            return Err(SECTION);
        }
        if !self.xml.portable(next, node) {
            return Err(NO_PREFIX);
        }
        let element = &self.xml.nodes[next];
        let from = theirs.map_or(element.content.start, |t| self.xml.nodes[t].span.end);
        let moved = &self.xml.source[from..element.content.end];
        append(self.xml, node, moved, out);
        out.replace(element.span.clone(), "");
        Ok(())
    }

    fn remove(&self, node: usize, out: &mut Splices) -> Result<(), Refusal> {
        let (parent, place) = self.around(node)?;
        removable(self.xml, node)?;
        let siblings = &self.xml.nodes[parent].children;
        let is = |n: Option<&usize>, name: &str| n.is_some_and(|&n| self.xml.is(n, Ns::Word, name));
        // A cell, like the document itself, ends with a paragraph.
        let before = place.checked_sub(1).and_then(|b| siblings.get(b));
        let needed = match siblings.get(place + 1) {
            None => true,
            after => is(after, "sectPr"),
        };
        if needed && !is(before, "p") {
            return Err(Refusal("a paragraph has to stay there"));
        }
        out.replace(self.xml.nodes[node].span.clone(), "");
        Ok(())
    }

    /// Whether a paragraph already follows, as one must after a new table.
    fn followed(&self, node: usize) -> Result<bool, Refusal> {
        let (parent, place) = self.around(node)?;
        let next = self.xml.nodes[parent].children.get(place + 1);
        Ok(next.is_some_and(|&n| self.xml.is(n, Ns::Word, "p")))
    }
}

/// The new state of a paragraph's look, as properties.
fn paragraph_sets(
    p: &str,
    style: Option<&String>,
    align: Option<Align>,
    list: Option<Option<(String, u8)>>,
) -> Vec<props::Set> {
    let mut sets: Vec<props::Set> = Vec::new();
    if let Some(style) = style {
        let made = format!("<{p}pStyle {p}val=\"{}\"/>", escape_value(style));
        sets.push(("pStyle", (!style.is_empty()).then_some(made)));
    }
    if let Some(list) = list {
        // Nought takes away a list that the style gives.
        let (number, level) = list.unwrap_or_else(|| ("0".to_owned(), 0));
        let number = escape_value(&number);
        let made = format!(
            "<{p}numPr><{p}ilvl {p}val=\"{level}\"/><{p}numId {p}val=\"{number}\"/></{p}numPr>"
        );
        sets.push(("numPr", Some(made)));
    }
    if let Some(align) = align {
        sets.push(("jc", Some(props::align(p, align))));
    }
    sets
}

/// The lists the paragraphs beside one are in, those it is in itself first.
fn near(editing: &Editing, index: usize) -> Vec<String> {
    let around = [Some(index), index.checked_sub(1), Some(index + 1)];
    let nodes = around
        .into_iter()
        .filter_map(|i| editing.body.paragraphs.get(i?));
    let lists = nodes.filter_map(|&(node, _)| {
        let props = editing.properties(node);
        model::numbered(editing.xml, props).map(|(number, _)| number.to_owned())
    });
    lists.collect()
}

fn known_lists(draft: &Draft, main: &str) -> Result<Lists, Refusal> {
    let links = draft.links(main)?;
    let part = links.into_iter().find(|l| l.kind == "numbering");
    let Some(part) = part.and_then(|l| l.target) else {
        return Ok(Lists::new());
    };
    let source = draft.text(&part)?;
    Ok(model::lists(&Xml::parse(&source, draft.parts)?))
}

pub(crate) fn plan(parts: &Parts, main: usize, edit: &WordEdit) -> Result<Option<Plan>, Refusal> {
    let mut expected = model::read(parts, main)?;
    let name = parts.name(main);
    let mut draft = Draft::new(parts);
    let mut number = None;
    let mut linking = Linking::default();
    if let WordEdit::Link { target, .. } = edit {
        let is = |style: &&model::Style| {
            let name = style.name.to_ascii_lowercase();
            style.kind == "character" && ["hyperlink", "followedhyperlink"].contains(&name.as_str())
        };
        let styles = expected.styles.iter().filter(is);
        let styles = styles.map(|style| style.id.clone());
        linking.styles = styles.collect();
        let space = if draft.strict()? {
            parts::STRICT
        } else {
            parts::TRANSITIONAL
        };
        space.trim_end_matches('/').clone_into(&mut linking.space);
        if !target.is_empty() {
            addressed(target)?;
            linking.id = Some(draft.link_outside(&name, "hyperlink", target)?);
        }
    }
    if let WordEdit::FormatParagraph {
        paragraph,
        list: Some(list),
        ..
    } = edit
    {
        if list.level > 8 {
            return Err(Refusal("a list has nine levels"));
        }
        let source = parts.text(main)?;
        let xml = Xml::parse(&source, parts)?;
        let near = near(&Editing::new(&xml)?, *paragraph);
        let known = known_lists(&draft, &name)?;
        let used = lists::named(&xml, "numId");
        number = Some(lists::number(
            &mut draft, &name, *list, &near, &known, used,
        )?);
    }
    let mut followed = true;
    let addressed = addresses(&expected.blocks);
    draft.change(&name, |xml, out| {
        let editing = Editing::new(xml)?;
        // An address the model doesn't show would put every later one out.
        if addressed != (editing.body.paragraphs.len(), editing.body.tables.len()) {
            return Err(HIDDEN);
        }
        followed = make(&editing, edit, number.as_deref(), &linking, out)?;
        Ok(())
    })?;
    if matches!(edit, WordEdit::Link { .. }) {
        forget(&mut draft, &name, &parts.text(main)?)?;
    }
    expect(&mut expected, edit, followed)?;
    let plan = draft.plan(Vec::new(), Expected::Word(expected))?;
    if plan.replace.is_empty() && plan.add.is_empty() {
        return Ok(None);
    }
    word::allowed(parts, main)?;
    Ok(Some(plan))
}

/// Takes away the addresses that nothing leads to any more: whoever gets the file could still
/// read them.
fn forget(draft: &mut Draft, name: &str, before: &str) -> Result<(), Refusal> {
    let now = draft.text(name)?;
    let links = draft.links(name)?.into_iter();
    for link in links.filter(|link| link.kind == "hyperlink") {
        let named = |text: &str| {
            let mut quotes = ['"', '\''].iter();
            quotes.any(|q| text.contains(&format!("{q}{}{q}", link.id)))
        };
        if named(before) && !named(&now) {
            draft.unlink(name, &link.id)?;
        }
    }
    Ok(())
}

/// The elements that an edit takes away. None for one that takes nothing away, and for a place
/// that isn't there.
pub(crate) fn gone(xml: &Xml, edit: &WordEdit) -> Result<Option<Vec<usize>>, Refusal> {
    let body = word::body(xml)?;
    let rows = |table: usize| {
        let table = body.tables.get(table);
        table.map(|table| model::within(xml, table.0, "tr"))
    };
    Ok(match edit {
        WordEdit::RemoveParagraph { paragraph, .. } => {
            let found = body.paragraphs.get(*paragraph);
            found.map(|found| vec![found.0])
        }
        WordEdit::RemoveRow { table, row, .. } => {
            let found = rows(*table).and_then(|rows| rows.get(*row).copied());
            found.map(|row| vec![row])
        }
        WordEdit::RemoveColumn { table, column, .. } => rows(*table).map(|rows| {
            let cells = rows.into_iter();
            let cells = cells.filter_map(|row| model::within(xml, row, "tc").get(*column).copied());
            cells.collect()
        }),
        _ => None,
    })
}

/// The splices. Returns whether a paragraph follows where a table goes.
fn make(
    editing: &Editing,
    edit: &WordEdit,
    number: Option<&str>,
    linking: &Linking,
    out: &mut Splices,
) -> Result<bool, Refusal> {
    match edit {
        WordEdit::FormatText {
            paragraph,
            seen,
            start,
            end,
            format,
            clear,
        } => {
            editing.paragraph(*paragraph, Some(seen))?;
            if start > end || *end > seen.chars().count() {
                return Err(NO_RANGE);
            }
            editing.format_text(*paragraph, &(*start..*end), (format, *clear), out)?;
        }
        WordEdit::Link {
            paragraph,
            seen,
            start,
            end,
            ..
        } => {
            editing.paragraph(*paragraph, Some(seen))?;
            if start > end || *end > seen.chars().count() {
                return Err(NO_RANGE);
            }
            editing.link(*paragraph, &(*start..*end), linking, out)?;
        }
        WordEdit::FormatParagraph {
            paragraph,
            seen,
            style,
            align,
            list,
            no_list,
        } => {
            let node = editing.paragraph(*paragraph, Some(seen))?;
            editing.settled(node)?;
            let p = editing.xml.nodes[node].prefix();
            let list = match (list, no_list) {
                (Some(_), true) => {
                    return Err(Refusal("a paragraph is either in a list or not"));
                }
                (Some(list), false) => {
                    let number = number.unwrap_or_default().to_owned();
                    Some(Some((number, list.level)))
                }
                (None, true) => Some(None),
                (None, false) => None,
            };
            let sets = paragraph_sets(p, style.as_ref(), *align, list);
            if !sets.is_empty() {
                editing.format_paragraph(node, &sets, out)?;
            }
        }
        WordEdit::SplitParagraph {
            paragraph,
            seen,
            at,
        } => {
            let node = editing.paragraph(*paragraph, Some(seen))?;
            editing.split(*paragraph, node, *at, out)?;
        }
        WordEdit::JoinParagraphs { paragraph, seen } => {
            let node = editing.paragraph(*paragraph, Some(seen))?;
            editing.join(node, *paragraph, out)?;
        }
        WordEdit::RemoveParagraph { paragraph, seen } => {
            let node = editing.paragraph(*paragraph, Some(seen))?;
            editing.remove(node, out)?;
        }
        WordEdit::InsertTable {
            paragraph,
            seen,
            rows,
            columns,
        } => {
            let node = editing.paragraph(*paragraph, Some(seen))?;
            let followed = editing.followed(node)?;
            let p = editing.xml.nodes[node].prefix();
            let declared = editing.xml.declared(node);
            let mut made = tables::new(p, &declared, *rows, *columns)?;
            if !followed {
                made += &format!("<{p}p{declared}></{p}p>");
            }
            let end = editing.xml.nodes[node].span.end;
            out.replace(end..end, made);
            return Ok(followed);
        }
        WordEdit::InsertRow { table, seen, row } => {
            Table::open(editing.xml, &editing.body, *table)?.insert_row(*seen, *row, out)?;
        }
        WordEdit::RemoveRow { table, seen, row } => {
            Table::open(editing.xml, &editing.body, *table)?.remove_row(*seen, *row, out)?;
        }
        WordEdit::InsertColumn {
            table,
            seen,
            column,
        } => {
            let table = Table::open(editing.xml, &editing.body, *table)?;
            table.insert_column(*seen, *column, out)?;
        }
        WordEdit::RemoveColumn {
            table,
            seen,
            column,
        } => {
            let table = Table::open(editing.xml, &editing.body, *table)?;
            table.remove_column(*seen, *column, out)?;
        }
    }
    Ok(true)
}

// What the model must be after an edit.

/// The blocks a paragraph is among, and its place there.
fn siblings(blocks: &mut Vec<Block>, index: usize) -> Option<(&mut Vec<Block>, usize)> {
    let own = |b: &Block| matches!(b, Block::Paragraph(p) if p.index == index);
    if let Some(at) = blocks.iter().position(own) {
        return Some((blocks, at));
    }
    let tables = blocks.iter_mut().filter_map(|b| match b {
        Block::Table(table) => Some(table),
        _ => None,
    });
    let mut cells = tables
        .flat_map(|t| &mut t.rows)
        .flat_map(|row| &mut row.cells);
    cells.find_map(|cell| siblings(&mut cell.blocks, index))
}

fn paragraph(model: &mut WordModel, index: usize) -> Result<&mut ParagraphModel, Refusal> {
    let (blocks, at) = siblings(&mut model.blocks, index).ok_or(NO_PARAGRAPH)?;
    match &mut blocks[at] {
        Block::Paragraph(found) => Ok(found),
        _ => Err(NO_PARAGRAPH),
    }
}

fn table(blocks: &mut [Block], index: usize) -> Option<&mut TableModel> {
    for block in blocks {
        let Block::Table(found) = block else { continue };
        if found.index == index {
            return Some(found);
        }
        let mut cells = found.rows.iter_mut().flat_map(|row| &mut row.cells);
        if let Some(inner) = cells.find_map(|cell| table(&mut cell.blocks, index)) {
            return Some(inner);
        }
    }
    None
}

/// How many paragraphs and tables the blocks hold.
fn addresses(blocks: &[Block]) -> (usize, usize) {
    let (mut paragraphs, mut tables) = (0, 0);
    for block in blocks {
        match block {
            Block::Paragraph(_) => paragraphs += 1,
            Block::Table(found) => {
                tables += 1;
                for cell in found.rows.iter().flat_map(|row| &row.cells) {
                    let inside = addresses(&cell.blocks);
                    paragraphs += inside.0;
                    tables += inside.1;
                }
            }
            Block::Other => {}
        }
    }
    (paragraphs, tables)
}

/// Addresses are places in document order.
fn renumber(blocks: &mut [Block], next: &mut (usize, usize)) {
    for block in blocks {
        match block {
            Block::Paragraph(found) => {
                found.index = next.0;
                next.0 += 1;
            }
            Block::Table(found) => {
                found.index = next.1;
                next.1 += 1;
                for cell in found.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    renumber(&mut cell.blocks, next);
                }
            }
            Block::Other => {}
        }
    }
}

/// Changes what a paragraph shows.
fn reshown<T>(found: &mut ParagraphModel, change: impl FnOnce(&mut Shown) -> T) -> T {
    let mut shown = Shown {
        text: std::mem::take(&mut found.text),
        locked: std::mem::take(&mut found.locked),
        runs: std::mem::take(&mut found.runs),
        links: std::mem::take(&mut found.links),
    };
    let made = change(&mut shown);
    (found.text, found.locked, found.runs) = (shown.text, shown.locked, shown.runs);
    found.links = shown.links;
    made
}

/// An empty paragraph like another, or like none.
fn blank(like: Option<&ParagraphModel>) -> Block {
    Block::Paragraph(ParagraphModel {
        index: 0,
        text: String::new(),
        locked: Vec::new(),
        runs: Vec::new(),
        links: Vec::new(),
        style: like.and_then(|l| l.style.clone()),
        align: like.and_then(|l| l.align),
        list: like.and_then(|l| l.list),
    })
}

fn blank_cell(like: &CellModel) -> CellModel {
    let first = like.blocks.iter().find_map(|b| match b {
        Block::Paragraph(found) => Some(found),
        _ => None,
    });
    CellModel {
        span: like.span,
        continues: false,
        blocks: vec![blank(first)],
    }
}

fn expect_table(model: &mut WordModel, edit: &WordEdit) -> Result<(), Refusal> {
    let (WordEdit::InsertRow { table: index, .. }
    | WordEdit::RemoveRow { table: index, .. }
    | WordEdit::InsertColumn { table: index, .. }
    | WordEdit::RemoveColumn { table: index, .. }) = edit
    else {
        return Ok(());
    };
    let found = table(&mut model.blocks, *index).ok_or(Refusal("no such table"))?;
    match edit {
        WordEdit::InsertRow { row, .. } => {
            let like = &found.rows[(*row).min(found.rows.len() - 1)];
            let cells = like.cells.iter().map(blank_cell).collect();
            found.rows.insert(*row, RowModel { cells });
        }
        WordEdit::RemoveRow { row, .. } => drop(found.rows.remove(*row)),
        WordEdit::InsertColumn { column, .. } => {
            for row in &mut found.rows {
                let made = blank_cell(&row.cells[(*column).min(row.cells.len() - 1)]);
                row.cells.insert(*column, made);
            }
        }
        WordEdit::RemoveColumn { column, .. } => {
            for row in &mut found.rows {
                row.cells.remove(*column);
            }
        }
        _ => {}
    }
    Ok(())
}

fn expect(model: &mut WordModel, edit: &WordEdit, followed: bool) -> Result<(), Refusal> {
    match edit {
        WordEdit::FormatText {
            paragraph: index,
            start,
            end,
            format,
            clear,
            ..
        } => {
            let found = paragraph(model, *index)?;
            reshown(found, |shown| {
                shown.format(&(*start..*end), format, *clear);
            });
        }
        WordEdit::Link {
            paragraph: index,
            start,
            end,
            target,
            ..
        } => {
            let found = paragraph(model, *index)?;
            reshown(found, |shown| {
                shown.link(&(*start..*end), target, &link_look());
            });
        }
        WordEdit::FormatParagraph {
            paragraph: index,
            style,
            align,
            list,
            no_list,
            ..
        } => {
            if let Some(style) = style.as_ref().filter(|s| !s.is_empty()) {
                let mut styles = model.styles.iter();
                if !styles.any(|s| s.id == *style && s.kind == "paragraph") {
                    return Err(Refusal("the document has no such style"));
                }
            }
            let found = paragraph(model, *index)?;
            if let Some(style) = style {
                found.style = (!style.is_empty()).then(|| style.clone());
            }
            found.align = align.or(found.align);
            let kept: Option<ListItem> = found.list.filter(|_| !no_list);
            found.list = list.or(kept);
        }
        WordEdit::SplitParagraph {
            paragraph: index,
            at,
            ..
        } => {
            let (blocks, place) = siblings(&mut model.blocks, *index).ok_or(NO_PARAGRAPH)?;
            if let Block::Paragraph(found) = &mut blocks[place] {
                let rest = reshown(found, |shown| shown.split(*at));
                let after = ParagraphModel {
                    text: rest.text,
                    locked: rest.locked,
                    runs: rest.runs,
                    links: rest.links,
                    ..found.clone()
                };
                blocks.insert(place + 1, Block::Paragraph(after));
            }
        }
        WordEdit::JoinParagraphs {
            paragraph: index, ..
        } => {
            let (blocks, place) = siblings(&mut model.blocks, *index).ok_or(NO_PARAGRAPH)?;
            let next = blocks.remove(place + 1);
            if let (Block::Paragraph(found), Block::Paragraph(next)) = (&mut blocks[place], next) {
                let next = Shown {
                    text: next.text,
                    locked: next.locked,
                    runs: next.runs,
                    links: next.links,
                };
                reshown(found, |shown| shown.join(next));
            }
        }
        WordEdit::RemoveParagraph {
            paragraph: index, ..
        } => {
            let (blocks, place) = siblings(&mut model.blocks, *index).ok_or(NO_PARAGRAPH)?;
            blocks.remove(place);
        }
        WordEdit::InsertTable {
            paragraph: index,
            rows,
            columns,
            ..
        } => {
            let cell = CellModel {
                span: 1,
                continues: false,
                blocks: vec![blank(None)],
            };
            let row = RowModel {
                cells: vec![cell; *columns],
            };
            let made = Block::Table(TableModel {
                index: 0,
                rows: vec![row; *rows],
            });
            let (blocks, place) = siblings(&mut model.blocks, *index).ok_or(NO_PARAGRAPH)?;
            if !followed {
                blocks.insert(place + 1, blank(None));
            }
            blocks.insert(place + 1, made);
        }
        _ => expect_table(model, edit)?,
    }
    renumber(&mut model.blocks, &mut (0, 0));
    Ok(())
}
