//! The paragraphs of a Word document's body, those in tables included, in
//! document order. Paragraphs inside `mc:AlternateContent` and text boxes have
//! no address: the two copies Word writes of them would drift apart.

use crate::{
    Edit, Expected, Outline, Plan, Refusal, TextChange,
    draft::append,
    parts::Parts,
    text::{self, Item, Runs},
    xml::{Ns, Splices, Xml, escape},
};
use std::collections::BTreeMap;

const TRACKED: &str = "the range crosses a tracked change";
const FIELD: &str = "the range crosses a field";
const OTHER: &str = "the range crosses something that isn't plain text";

/// Walks the body in order. A field can start in one paragraph and end in a
/// later one, so its depth carries across them.
struct Walk<'a, 'x> {
    xml: &'a Xml<'x>,
    found: Body,
    fields: usize,
}

pub(crate) type Lock = Option<&'static str>;

/// What the walk finds, each list in document order: a paragraph's or table's
/// address is its place there.
#[derive(Default)]
pub(crate) struct Body {
    pub runs: Vec<Runs>,
    /// The paragraphs' elements, and why all of one is locked.
    pub paragraphs: Vec<(usize, Lock)>,
    /// Why text typed into an empty paragraph would be locked: it may stand
    /// between the marks of a field, such as a table of contents.
    pub typing: Vec<Lock>,
    pub tables: Vec<(usize, Lock)>,
}

impl Walk<'_, '_> {
    fn word(&self, node: usize) -> &str {
        let element = &self.xml.nodes[node];
        if element.ns == Ns::Word {
            element.local()
        } else {
            ""
        }
    }

    /// Why a content control's text can't be edited, if it can't. Only plain
    /// and rich text controls hold free text.
    fn control(&self, sdt: usize) -> Lock {
        let unclear = Some("the content control's settings can't be told");
        let mut own = self.xml.children(sdt);
        if own.any(|n| self.xml.nodes[n].ns == Ns::Compatibility) {
            return unclear;
        }
        let properties = self.xml.child(sdt, Ns::Word, "sdtPr")?;
        if self.xml.uncertain(properties) {
            return unclear;
        }
        for node in self.xml.reachable(properties) {
            let element = &self.xml.nodes[node];
            if let Some(reason) = shaped(element.ns, element.local()) {
                return Some(reason);
            }
            match self.word(node) {
                "showingPlcHdr" => return Some("the text is a content control's placeholder"),
                "lock"
                    if self
                        .xml
                        .own(node, "val")
                        .is_some_and(|v| v.contains("ontentLocked")) =>
                {
                    return Some("the content control is locked");
                }
                _ => {}
            }
        }
        None
    }

    /// Whether a row's or cell's own properties mark it inserted or deleted.
    fn tracked(&self, node: usize, marks: &[&str]) -> bool {
        let own = self.xml.children(node);
        let properties = own.filter(|&n| !matches!(self.word(n), "tc" | "p" | "tbl"));
        let mut under = properties.flat_map(|n| std::iter::once(n).chain(self.xml.descendants(n)));
        under.any(|n| marks.contains(&self.word(n)))
    }

    /// Note a subtree this walk doesn't follow. A field that starts or ends
    /// somewhere in it, but not both, leaves every later run in doubt.
    fn skipped(&mut self, node: usize) {
        let balanced = |branch: usize| {
            let marks = self
                .xml
                .descendants(branch)
                .filter(|&n| self.word(n) == "fldChar");
            let kinds = marks.filter_map(|n| self.xml.own(n, "fldCharType"));
            kinds.fold(0i64, |depth, kind| match kind {
                "begin" => depth + 1,
                "end" => depth - 1,
                _ => depth,
            }) == 0
        };
        let branches = self.xml.descendants(node).filter(|&n| {
            let element = &self.xml.nodes[n];
            element.ns == Ns::Compatibility && matches!(element.local(), "Choice" | "Fallback")
        });
        if !std::iter::once(node).chain(branches).all(balanced) {
            self.fields = usize::MAX / 2;
        }
    }

    fn block(&mut self, node: usize, lock: Lock) {
        let children: Vec<usize> = self.xml.children(node).collect();
        for child in children {
            match self.word(child) {
                "p" => self.paragraph(child, lock),
                "tbl" => {
                    self.found.tables.push((child, lock));
                    self.block(child, lock);
                }
                "sdtContent" | "customXml" => self.block(child, lock),
                "tr" => {
                    let tracked = self.tracked(child, &["ins", "del"]);
                    self.block(child, lock.or(tracked.then_some(TRACKED)));
                }
                "tc" => {
                    let tracked = self.tracked(child, &["cellIns", "cellDel", "cellMerge"]);
                    self.block(child, lock.or(tracked.then_some(TRACKED)));
                }
                "sdt" => self.block(child, lock.or_else(|| self.control(child))),
                "ins" | "del" | "moveTo" | "moveFrom" => self.block(child, Some(TRACKED)),
                _ => self.skipped(child),
            }
        }
    }

    fn paragraph(&mut self, node: usize, lock: Lock) {
        let mut runs = Runs::default();
        self.found.paragraphs.push((node, lock));
        self.inline(node, lock, &mut runs);
        self.found.runs.push(runs);
        let field = (self.fields > 0).then_some(FIELD);
        self.found.typing.push(lock.or(field));
    }

    fn inline(&mut self, node: usize, lock: Lock, runs: &mut Runs) {
        let children: Vec<usize> = self.xml.children(node).collect();
        for child in children {
            match self.word(child) {
                "r" => self.run(child, lock, runs),
                "hyperlink" | "smartTag" | "customXml" | "dir" | "bdo" | "sdtContent" => {
                    self.inline(child, lock, runs);
                }
                "sdt" => self.inline(child, lock.or_else(|| self.control(child)), runs),
                "ins" | "del" | "moveTo" | "moveFrom" => self.inline(child, Some(TRACKED), runs),
                "fldSimple" => self.inline(child, Some(FIELD), runs),
                "pPr" | "sdtPr" | "sdtEndPr" | "customXmlPr" | "smartTagPr" | "proofErr"
                | "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
                | "permStart" | "permEnd" | "moveFromRangeStart" | "moveFromRangeEnd"
                | "moveToRangeStart" | "moveToRangeEnd" => {}
                _ => {
                    self.skipped(child);
                    runs.0.push(Item {
                        element: Some(child),
                        ..Item::object(OTHER)
                    });
                }
            }
        }
    }

    fn run(&mut self, run: usize, lock: Lock, runs: &mut Runs) {
        // A change of formatting counts wherever the run states it.
        let mut under = self.xml.descendants(run);
        let changed = under.any(|n| self.word(n) == "rPrChange").then_some(());
        let lock = lock.or(changed.map(|_| TRACKED));
        let children: Vec<usize> = self.xml.children(run).collect();
        for child in children {
            let mut item = match self.word(child) {
                "rPr" | "lastRenderedPageBreak" | "instrText" | "delInstrText" => continue,
                "t" => self.text(child, lock),
                "tab" => Item::fixed('\t', "the range crosses a tab"),
                "br" | "cr" => Item::fixed('\n', "the range crosses a line or page break"),
                "noBreakHyphen" => Item::fixed('\u{2011}', "the range crosses a special hyphen"),
                "softHyphen" => Item::fixed('\u{ad}', "the range crosses a special hyphen"),
                "fldChar" => {
                    match self.xml.own(child, "fldCharType") {
                        Some("begin") => self.fields += 1,
                        Some("end") => self.fields = self.fields.saturating_sub(1),
                        _ => {}
                    }
                    Item::object(FIELD)
                }
                "footnoteReference" | "endnoteReference" => {
                    Item::object("the range crosses a footnote or endnote reference")
                }
                "commentReference" | "annotationRef" => {
                    Item::object("the range crosses a comment reference")
                }
                "drawing" | "pict" | "object" => {
                    self.skipped(child);
                    Item::object("the range crosses a drawing")
                }
                "delText" => Item::object(TRACKED),
                _ => {
                    self.skipped(child);
                    Item::object(OTHER)
                }
            };
            item.place = Some((run, child));
            item.element = Some(child);
            runs.0.push(item);
        }
    }

    fn text(&self, node: usize, lock: Lock) -> Item {
        let text = &self.xml.nodes[node].text;
        let text = if self.xml.preserves(node) {
            text.as_str()
        } else {
            text.trim_matches([' ', '\t', '\r', '\n'])
        };
        Item {
            node: Some(node),
            place: None,
            element: Some(node),
            text: text.to_owned(),
            lock: lock.or((self.fields > 0).then_some(FIELD)),
        }
    }
}

/// Whether a locked stretch is one thing however many characters it has: a field
/// or a tracked change can't be cut between two of them, as two pictures can.
pub(crate) fn whole(reason: &str) -> bool {
    [FIELD, TRACKED].contains(&reason)
}

/// The reason a control's property gives for leaving its content alone: what
/// it holds must match something the control records, or isn't typed at all.
fn shaped(ns: Ns, name: &str) -> Lock {
    Some(match (ns, name) {
        (Ns::Word | Ns::Word15, "dataBinding") => "the text is bound to data stored elsewhere",
        (Ns::Word14, "checkbox") => "the range crosses a checkbox",
        (Ns::Word14, "entityPicker") => "the range crosses an entity picker",
        (Ns::Word, "dropDownList") => "the range crosses a drop-down list",
        (Ns::Word, "comboBox") => "the range crosses a combo box",
        (Ns::Word, "date") => "the range crosses a date picker",
        (Ns::Word, "picture") => "the range crosses a picture control",
        (Ns::Word, "citation") => "the range crosses a citation",
        (Ns::Word, "bibliography") => "the range crosses a bibliography",
        (Ns::Word, "equation") => "the range crosses an equation",
        (Ns::Word, "group") => "the range crosses a grouped region",
        (Ns::Word, "docPartObj" | "docPartList") => "the range crosses a building block",
        _ => return None,
    })
}

/// Whether every field that starts under an element ends there, by the count that
/// decides what else is locked.
pub(crate) fn balanced(xml: &Xml, node: usize) -> bool {
    // So many that no end is taken for one too many.
    const OPEN: usize = usize::MAX / 4;
    let mut walk = Walk {
        xml,
        found: Body::default(),
        fields: OPEN,
    };
    if walk.word(node) == "p" {
        walk.paragraph(node, None);
    } else {
        walk.block(node, None);
    }
    walk.fields == OPEN
}

pub(crate) fn body(xml: &Xml) -> Result<Body, Refusal> {
    let body = xml.child(0, Ns::Word, "body");
    let body = body.filter(|_| xml.is(0, Ns::Word, "document"));
    let body = body.ok_or(Refusal("the document has no body to edit"))?;
    let mut walk = Walk {
        xml,
        found: Body::default(),
        fields: 0,
    };
    walk.block(body, None);
    Ok(walk.found)
}

pub(crate) fn outline(parts: &Parts, main: usize) -> Result<Outline, Refusal> {
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let found = body(&xml)?.runs;
    Ok(Outline::Word(found.iter().map(Runs::paragraph).collect()))
}

fn on(xml: &Xml, node: usize, attribute: &str) -> bool {
    !matches!(
        xml.own(node, attribute),
        Some("0" | "false" | "off" | "none")
    )
}

/// An edit that isn't tracked breaks the rules these settings state.
pub(crate) fn allowed(parts: &Parts, main: usize) -> Result<(), Refusal> {
    let Some(settings) = parts.linked(&parts.name(main), "settings")? else {
        return Ok(());
    };
    let source = parts.text(settings)?;
    let xml = Xml::parse(&source, parts)?;
    // A setting counts wherever it stands, among alternatives too.
    for node in xml.reachable(0) {
        if xml.is(node, Ns::Word, "trackRevisions") && on(&xml, node, "val") {
            return Err(Refusal("tracked changes are switched on"));
        }
        let protected = xml.is(node, Ns::Word, "documentProtection")
            && xml.own(node, "enforcement").is_some()
            && on(&xml, node, "enforcement");
        let password = xml.is(node, Ns::Word, "writeProtection")
            && xml.nodes[node].attributes.len()
                > usize::from(xml.own(node, "recommended").is_some());
        if protected || password {
            return Err(Refusal("the document is protected"));
        }
    }
    Ok(())
}

fn grouped(edits: &[Edit]) -> Result<BTreeMap<usize, Vec<&TextChange>>, Refusal> {
    let mut by_paragraph: BTreeMap<usize, Vec<&TextChange>> = BTreeMap::new();
    for edit in edits {
        let Edit::Word { paragraph, change } = edit else {
            return Err(Refusal("that edit doesn't apply to a Word document"));
        };
        by_paragraph.entry(*paragraph).or_default().push(change);
    }
    Ok(by_paragraph)
}

pub(crate) fn plan(parts: &Parts, main: usize, edits: &[Edit]) -> Result<Option<Plan>, Refusal> {
    let wanted = grouped(edits)?;
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let body = body(&xml)?;
    let found = &body.runs;
    let mut expected: Vec<_> = found.iter().map(Runs::paragraph).collect();
    let mut splices = Splices::default();
    for (index, changes) in wanted {
        let runs = found.get(index).ok_or(Refusal("no such paragraph"))?;
        if let Some(text) = first(runs, body.typing[index], &changes)? {
            typed(&xml, body.paragraphs[index].0, text, &mut splices)?;
            expected[index].text = text.to_owned();
            continue;
        }
        let Some((rewrites, whole)) = runs.plan(&changes)? else {
            continue;
        };
        for (node, new) in rewrites {
            text::write(&xml, node, &new, true, &mut splices)?;
        }
        expected[index] = relocked(runs, whole, &changes);
    }
    if splices.is_empty() {
        return Ok(None);
    }
    allowed(parts, main)?;
    Ok(Some(Plan {
        replace: vec![(main, splices.apply(&source)?)],
        remove: Vec::new(),
        add: Vec::new(),
        stale_caches: Vec::new(),
        expected: Expected::Outline(Outline::Word(expected)),
    }))
}

/// The text to give a paragraph that has no run to hold it, if that is what the
/// changes ask.
pub(crate) fn first<'c>(
    runs: &Runs,
    lock: Lock,
    changes: &[&'c TextChange],
) -> Result<Option<&'c str>, Refusal> {
    let [change] = changes else { return Ok(None) };
    let empty = runs.0.is_empty() && change.seen.is_empty() && change.end == 0;
    if !empty || change.text.is_empty() {
        return Ok(None);
    }
    text::new_text(&change.text)?;
    match lock {
        Some(reason) => Err(Refusal(reason)),
        None => Ok(Some(&change.text)),
    }
}

/// Puts the first run into a paragraph, formatted as its mark is.
fn typed(xml: &Xml, paragraph: usize, text: &str, splices: &mut Splices) -> Result<(), Refusal> {
    let p = xml.nodes[paragraph].prefix();
    let mark = xml.path(paragraph, Ns::Word, &["pPr", "rPr"]);
    let changed = mark.is_some_and(|m| {
        let mut under = xml.children(m);
        under.any(|n| xml.is(n, Ns::Word, "rPrChange") || tracks(xml, n))
    });
    if changed || mark.is_some_and(|m| xml.uncertain(m)) {
        return Err(Refusal(TRACKED));
    }
    let format = mark.map_or("", |m| &xml.source[xml.nodes[m].span.clone()]);
    let text = escape(text);
    let made = format!("<{p}r>{format}<{p}t xml:space=\"preserve\">{text}</{p}t></{p}r>");
    append(xml, paragraph, &made, splices);
    Ok(())
}

/// Whether a paragraph mark's property says the mark was added or taken away.
fn tracks(xml: &Xml, node: usize) -> bool {
    let names = ["ins", "del", "moveFrom", "moveTo"];
    names.iter().any(|name| xml.is(node, Ns::Word, name))
}

/// The paragraph as it must read: the new text, with each locked stretch moved
/// by what the edits before it added or took away.
pub(crate) fn relocked(runs: &Runs, text: String, changes: &[&TextChange]) -> crate::Paragraph {
    let mut paragraph = runs.paragraph();
    let mut shifts: Vec<(usize, usize, usize)> = changes
        .iter()
        .map(|c| (c.end, c.text.chars().count(), c.end - c.start))
        .collect();
    shifts.sort_unstable();
    // Both run forwards, so each change is counted once.
    let (mut next, mut added, mut removed) = (0, 0, 0);
    for locked in &mut paragraph.locked {
        while let Some(shift) = shifts.get(next).filter(|s| s.0 <= locked.start) {
            added += shift.1;
            removed += shift.2;
            next += 1;
        }
        locked.start = locked.start + added - removed;
        locked.end = locked.end + added - removed;
    }
    // Two stretches that the edit brought together read as one.
    paragraph.locked.dedup_by(|next, last| {
        let joined = last.end == next.start && last.reason == next.reason;
        if joined {
            last.end = next.end;
        }
        joined
    });
    paragraph.text = text;
    paragraph
}
