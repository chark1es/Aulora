//! A part's XML as a tree that remembers where every node stood, so that an
//! edit can replace byte ranges of the original and leave the rest alone.
//! Names are resolved to namespaces; prefixes are never compared.

use crate::{Refusal, parts::Parts};
use quick_xml::{Reader, events::Event};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::Range,
};

const BAD: Refusal = Refusal("a part of the file isn't well-formed XML");
const DEEP: Refusal = Refusal("a part of the file is nested too deeply");
const BIG: Refusal = Refusal("the file has too many elements to edit");
const MAX_ATTRIBUTES: usize = 1024;

/// The namespaces the editors read, in either conformance class.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ns {
    /// No namespace.
    None,
    Word,
    Drawing,
    Slide,
    Sheet,
    Link,
    Rel,
    Compatibility,
    /// The `xml:` prefix's own namespace.
    Xml,
    Word14,
    Word15,
    Other,
}

fn namespace(uri: &str) -> Ns {
    const OLD: &str = "http://schemas.openxmlformats.org/";
    const NEW: &str = "http://purl.oclc.org/ooxml/";
    let known = |old: &str, new: &str| {
        uri.strip_prefix(OLD) == Some(old) || uri.strip_prefix(NEW) == Some(new)
    };
    match uri {
        "" => Ns::None,
        "http://www.w3.org/XML/1998/namespace" => Ns::Xml,
        "http://schemas.microsoft.com/office/word/2010/wordml" => Ns::Word14,
        "http://schemas.microsoft.com/office/word/2012/wordml" => Ns::Word15,
        _ if known("wordprocessingml/2006/main", "wordprocessingml/main") => Ns::Word,
        _ if known("drawingml/2006/main", "drawingml/main") => Ns::Drawing,
        _ if known("presentationml/2006/main", "presentationml/main") => Ns::Slide,
        _ if known("spreadsheetml/2006/main", "spreadsheetml/main") => Ns::Sheet,
        _ if known(
            "officeDocument/2006/relationships",
            "officeDocument/relationships",
        ) =>
        {
            Ns::Link
        }
        _ if uri.strip_prefix(OLD) == Some("package/2006/relationships") => Ns::Rel,
        _ if uri.strip_prefix(OLD) == Some("markup-compatibility/2006") => Ns::Compatibility,
        _ => Ns::Other,
    }
}

pub(crate) struct Attribute<'a> {
    ns: Ns,
    local: &'a str,
    pub value: Cow<'a, str>,
    /// From the blank before the name to the closing quote.
    pub span: Range<usize>,
}

impl Attribute<'_> {
    /// Whether it is the element's own, of this name.
    pub fn plain(&self, name: &str) -> bool {
        self.ns == Ns::None && self.local == name
    }
}

pub(crate) struct Node<'a> {
    pub ns: Ns,
    pub qname: &'a str,
    /// From `<` to after the closing `>`.
    pub span: Range<usize>,
    /// Between the tags; empty at the end of a self-closing element.
    pub content: Range<usize>,
    pub empty: bool,
    pub attributes: Vec<Attribute<'a>>,
    pub children: Vec<usize>,
    /// The character data directly inside.
    pub text: String,
    /// Holds a comment or a processing instruction, which new text would drop.
    pub marked: bool,
    /// `xml:space="preserve"` as inherited here.
    preserves: bool,
}

impl Node<'_> {
    pub fn local(&self) -> &str {
        self.qname.rsplit_once(':').map_or(self.qname, |n| n.1)
    }

    pub fn prefix(&self) -> &str {
        let end = self.qname.find(':').map_or(0, |n| n + 1);
        &self.qname[..end]
    }
}

/// Node 0 is the root element.
pub(crate) struct Xml<'a> {
    pub source: &'a str,
    pub nodes: Vec<Node<'a>>,
}

/// The prefixes in scope, and which ones each open element declared.
#[derive(Default)]
struct Scopes<'a> {
    bound: HashMap<&'a str, Vec<Ns>>,
    declared: Vec<Vec<&'a str>>,
}

impl<'a> Scopes<'a> {
    fn resolve(&self, qname: &'a str, attribute: bool) -> Result<(Ns, &'a str), Refusal> {
        let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
        if prefix == "xml" {
            return Ok((Ns::Xml, local));
        }
        if attribute && prefix.is_empty() {
            return Ok((Ns::None, local));
        }
        match self.bound.get(prefix).and_then(|b| b.last()) {
            Some(ns) => Ok((*ns, local)),
            None if prefix.is_empty() => Ok((Ns::None, local)),
            None => Err(BAD),
        }
    }

    fn open(&mut self, attributes: &[(&'a str, Cow<'a, str>, Range<usize>)]) {
        let mut mine = Vec::new();
        for (name, value, _) in attributes {
            let prefix = match name.strip_prefix("xmlns") {
                Some("") => "",
                Some(rest) => match rest.strip_prefix(':') {
                    Some(prefix) => prefix,
                    None => continue,
                },
                None => continue,
            };
            self.bound.entry(prefix).or_default().push(namespace(value));
            mine.push(prefix);
        }
        self.declared.push(mine);
    }

    fn close(&mut self) {
        for prefix in self.declared.pop().into_iter().flatten() {
            self.bound.get_mut(prefix).and_then(Vec::pop);
        }
    }
}

/// XML 1.0 has no way to write these.
pub(crate) fn writable(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

/// A name as XML with namespaces has it: at most one prefix, and neither part
/// empty or starting with a digit. An element of any other name is one that some
/// programs refuse to read and others read as something else.
fn qualified(name: &str) -> bool {
    let starts = |c: char| {
        matches!(c, 'A'..='Z' | 'a'..='z' | '_' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
            | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}'
            | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
            | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}'
            | '\u{10000}'..='\u{effff}')
    };
    let follows = |c: char| {
        starts(c)
            || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}'
                | '\u{203f}'..='\u{2040}')
    };
    let plain = |part: &str| part.starts_with(starts) && part.chars().all(follows);
    match name.split_once(':') {
        Some((prefix, local)) => plain(prefix) && plain(local),
        None => plain(name),
    }
}

fn reference(body: &str) -> Result<char, Refusal> {
    let code = match body {
        "amp" => return Ok('&'),
        "lt" => return Ok('<'),
        "gt" => return Ok('>'),
        "quot" => return Ok('"'),
        "apos" => return Ok('\''),
        _ => match body.strip_prefix("#x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => body.strip_prefix('#').and_then(|n| n.parse().ok()),
        },
    };
    let found = code.and_then(char::from_u32).filter(|c| writable(*c));
    found.ok_or(BAD)
}

/// Character data as a parser hands it on: line ends become one newline and,
/// in an attribute, every literal blank a space. References are expanded.
fn decode(raw: &str, attribute: bool) -> Result<Cow<'_, str>, Refusal> {
    let plain = |c: char| c != '&' && c != '\r' && !(attribute && matches!(c, '\n' | '\t'));
    if raw.chars().all(plain) {
        return Ok(Cow::Borrowed(raw));
    }
    let mut made = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '&' => {
                let (body, after) = rest.split_once(';').ok_or(BAD)?;
                made.push(reference(body)?);
                rest = after;
            }
            '\r' => {
                rest = rest.strip_prefix('\n').unwrap_or(rest);
                made.push(if attribute { ' ' } else { '\n' });
            }
            '\n' | '\t' if attribute => made.push(' '),
            other => made.push(other),
        }
    }
    Ok(Cow::Owned(made))
}

type Raw<'a> = (&'a str, Cow<'a, str>, Range<usize>);

/// The attributes of a start tag that begins at `at`, after its name.
fn attributes(tag: &str, from: usize, at: usize) -> Result<Vec<Raw<'_>>, Refusal> {
    let blank = |c: char| c.is_ascii_whitespace();
    let body = tag.strip_suffix('>').ok_or(BAD)?;
    let body = body.strip_suffix('/').unwrap_or(body);
    let (mut found, mut seen, mut next) = (Vec::new(), HashSet::new(), from);
    loop {
        let rest = &body[next..];
        let name_on = rest.trim_start_matches(blank);
        if name_on.is_empty() {
            return Ok(found);
        }
        if name_on.len() == rest.len() || found.len() == MAX_ATTRIBUTES {
            return Err(BAD);
        }
        let (name, value) = name_on.split_once('=').ok_or(BAD)?;
        let name = name.trim_end_matches(blank);
        let value = value.trim_start_matches(blank);
        let quote = value
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))
            .ok_or(BAD)?;
        let (inside, after) = value[1..].split_once(quote).ok_or(BAD)?;
        if !qualified(name) {
            return Err(BAD);
        }
        if inside.contains('<') || !seen.insert(name) {
            return Err(BAD);
        }
        let end = body.len() - after.len();
        found.push((name, decode(inside, true)?, at + next..at + end));
        next = end;
    }
}

struct Builder<'a, 'p> {
    xml: Xml<'a>,
    scopes: Scopes<'a>,
    open: Vec<usize>,
    rooted: bool,
    parts: &'p Parts<'p>,
}

impl<'a> Builder<'a, '_> {
    fn element(&mut self, span: Range<usize>, empty: bool) -> Result<(), Refusal> {
        if self.open.is_empty() && std::mem::replace(&mut self.rooted, true) {
            return Err(BAD);
        }
        if self.open.len() >= self.parts.limits.depth {
            return Err(DEEP);
        }
        self.parts.nodes.set(self.parts.nodes.get() + 1);
        if self.parts.nodes.get() > self.parts.limits.nodes {
            return Err(BIG);
        }
        let tag = &self.xml.source[span.clone()];
        let end = tag[1..].find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>');
        let end = end.ok_or(BAD)? + 1;
        let node = self.node(&tag[1..end], attributes(tag, end, span.start)?, span, empty)?;
        let index = self.xml.nodes.len();
        if let Some(&parent) = self.open.last() {
            self.xml.nodes[parent].children.push(index);
        }
        self.xml.nodes.push(node);
        if empty {
            self.scopes.close();
        } else {
            self.open.push(index);
        }
        Ok(())
    }

    fn node(
        &mut self,
        qname: &'a str,
        raw: Vec<Raw<'a>>,
        span: Range<usize>,
        empty: bool,
    ) -> Result<Node<'a>, Refusal> {
        self.scopes.open(&raw);
        if !qualified(qname) {
            return Err(BAD);
        }
        let (ns, _) = self.scopes.resolve(qname, false)?;
        let mut attributes = Vec::with_capacity(raw.len());
        for (name, value, span) in raw {
            if name == "xmlns" || name.starts_with("xmlns:") {
                continue;
            }
            let (ns, local) = self.scopes.resolve(name, true)?;
            attributes.push(Attribute {
                ns,
                local,
                value,
                span,
            });
        }
        let inherited = self
            .open
            .last()
            .is_some_and(|&p| self.xml.nodes[p].preserves);
        let space = attributes
            .iter()
            .find(|a| a.ns == Ns::Xml && a.local == "space");
        let preserves = space.map_or(inherited, |s| s.value == "preserve");
        Ok(Node {
            ns,
            qname,
            content: span.end..span.end,
            span,
            empty,
            attributes,
            children: Vec::new(),
            text: String::new(),
            marked: false,
            preserves,
        })
    }

    fn close(&mut self, span: Range<usize>) -> Result<(), Refusal> {
        let index = self.open.pop().ok_or(BAD)?;
        let node = &mut self.xml.nodes[index];
        node.content.end = span.start;
        node.span.end = span.end;
        self.scopes.close();
        Ok(())
    }

    fn characters(&mut self, text: &str) -> Result<(), Refusal> {
        match self.open.last() {
            Some(&parent) => self.xml.nodes[parent].text.push_str(text),
            None if text.chars().all(|c| c.is_ascii_whitespace()) => {}
            None => return Err(BAD),
        }
        Ok(())
    }

    fn event(&mut self, event: Event, span: Range<usize>) -> Result<(), Refusal> {
        let raw = &self.xml.source[span.clone()];
        match event {
            Event::Start(_) => self.element(span, false),
            Event::Empty(_) => self.element(span, true),
            Event::End(_) => self.close(span),
            Event::Text(_) | Event::GeneralRef(_) => {
                let text = decode(raw, false)?;
                self.characters(&text)
            }
            Event::CData(_) => {
                let inside = raw
                    .strip_prefix("<![CDATA[")
                    .and_then(|r| r.strip_suffix("]]>"));
                let inside = inside.ok_or(BAD)?.replace("\r\n", "\n").replace('\r', "\n");
                self.characters(&inside)
            }
            Event::Comment(_) | Event::PI(_) => {
                if let Some(&parent) = self.open.last() {
                    self.xml.nodes[parent].marked = true;
                }
                Ok(())
            }
            Event::Decl(_) => declared(raw),
            Event::DocType(_) => Err(Refusal("a part of the file holds a DTD")),
            Event::Eof => Ok(()),
        }
    }
}

/// Only UTF-8 is read, so a declaration may claim nothing else.
fn declared(declaration: &str) -> Result<(), Refusal> {
    let lower = declaration.to_ascii_lowercase();
    let claims = lower.contains("encoding");
    if claims && !(lower.contains("\"utf-8\"") || lower.contains("'utf-8'")) {
        return Err(Refusal("a part of the file isn't UTF-8"));
    }
    Ok(())
}

impl<'a> Xml<'a> {
    pub fn parse(source: &'a str, parts: &Parts) -> Result<Self, Refusal> {
        if !source.chars().all(writable) {
            return Err(BAD);
        }
        let skipped = if source.starts_with('\u{feff}') { 3 } else { 0 };
        // The reader would leave out a second one, and count from after it.
        if source[skipped..].starts_with('\u{feff}') {
            return Err(BAD);
        }
        let mut reader = Reader::from_str(&source[skipped..]);
        let mut builder = Builder {
            xml: Xml {
                source,
                nodes: Vec::new(),
            },
            scopes: Scopes::default(),
            open: Vec::new(),
            rooted: false,
            parts,
        };
        let mut at = skipped;
        loop {
            let event = reader.read_event().map_err(|_| BAD)?;
            let end = skipped + usize::try_from(reader.buffer_position()).map_err(|_| BAD)?;
            if matches!(event, Event::Eof) {
                break;
            }
            builder.event(event, at..end)?;
            at = end;
        }
        if !builder.rooted || !builder.open.is_empty() {
            return Err(BAD);
        }
        Ok(builder.xml)
    }

    pub fn is(&self, node: usize, ns: Ns, local: &str) -> bool {
        let found = &self.nodes[node];
        found.ns == ns && found.local() == local
    }

    pub fn children(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[node].children.iter().copied()
    }

    /// Every element under `node`, in document order.
    pub fn descendants(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[node].span.end;
        let later = node + 1..self.nodes.len();
        later.take_while(move |&n| self.nodes[n].span.start < end)
    }

    /// The elements a reader might find in `node`: its children, looking through
    /// compatibility alternatives and elements this crate doesn't know.
    pub fn reachable(&self, node: usize) -> Vec<usize> {
        // A stack, filled backwards so that document order comes out.
        let mut open: Vec<usize> = self.nodes[node].children.iter().rev().copied().collect();
        let mut found = Vec::new();
        while let Some(at) = open.pop() {
            match self.nodes[at].ns {
                Ns::Compatibility | Ns::Other => {
                    open.extend(self.nodes[at].children.iter().rev());
                }
                _ => found.push(at),
            }
        }
        found
    }

    /// Whether compatibility alternatives stand under `node`, so that what is or
    /// isn't there can't be told.
    pub fn uncertain(&self, node: usize) -> bool {
        self.descendants(node)
            .any(|n| self.nodes[n].ns == Ns::Compatibility)
    }

    /// Whether such an element stands among alternatives somewhere under `node`.
    pub fn hides(&self, node: usize, ns: Ns, local: &str) -> bool {
        let mut until = 0;
        self.descendants(node).any(|n| {
            if self.nodes[n].ns == Ns::Compatibility {
                until = until.max(self.nodes[n].span.end);
            }
            self.nodes[n].span.start < until && self.is(n, ns, local)
        })
    }

    pub fn child(&self, node: usize, ns: Ns, local: &str) -> Option<usize> {
        self.children(node).find(|&n| self.is(n, ns, local))
    }

    /// Follow a chain of first children in one namespace.
    pub fn path(&self, node: usize, ns: Ns, names: &[&str]) -> Option<usize> {
        let mut names = names.iter();
        names.try_fold(node, |at, name| self.child(at, ns, name))
    }

    pub fn find_attribute(&self, node: usize, ns: Ns, local: &str) -> Option<&Attribute<'a>> {
        let mut found = self.nodes[node].attributes.iter();
        found.find(|a| a.ns == ns && a.local == local)
    }

    /// The IDs of relationships that an element names.
    pub fn linked(&self, node: usize) -> impl Iterator<Item = &str> + '_ {
        let own = self.nodes[node].attributes.iter();
        own.filter(|a| a.ns == Ns::Link).map(|a| a.value.as_ref())
    }

    /// An attribute with no namespace.
    pub fn attribute(&self, node: usize, local: &str) -> Option<&str> {
        self.find_attribute(node, Ns::None, local)
            .map(|a| a.value.as_ref())
    }

    /// An attribute in the element's own namespace, as WordprocessingML writes,
    /// or in none: a restriction stated that way still counts.
    pub fn own(&self, node: usize, local: &str) -> Option<&str> {
        let ns = self.nodes[node].ns;
        let found = self.find_attribute(node, ns, local);
        let found = found.or_else(|| self.find_attribute(node, Ns::None, local));
        found.map(|a| a.value.as_ref())
    }

    pub fn preserves(&self, node: usize) -> bool {
        self.nodes[node].preserves
    }

    /// The namespaces an element itself declares: each prefix, what it stands
    /// for, and the declaration as written.
    fn declarations(&self, node: usize) -> Vec<(&'a str, Cow<'a, str>, &'a str)> {
        let element = &self.nodes[node];
        let source: &'a str = self.source;
        let tag = &source[element.span.start..element.content.start];
        let all = attributes(tag, 1 + element.qname.len(), 0).unwrap_or_default();
        let own = all.into_iter().filter_map(|(name, value, span)| {
            let prefix = match name.strip_prefix("xmlns")? {
                "" => "",
                rest => rest.strip_prefix(':')?,
            };
            Some((prefix, value, &tag[span]))
        });
        own.collect()
    }

    /// Those declarations, for an element of the same name put beside this one.
    pub fn declared(&self, node: usize) -> String {
        let own = self.declarations(node).into_iter();
        own.map(|(_, _, written)| written).collect()
    }

    /// The prefixes that can be used inside an element.
    pub fn scope(&self, node: usize) -> HashMap<&'a str, (Ns, Cow<'a, str>)> {
        let span = &self.nodes[node].span;
        let around = |&n: &usize| {
            let own = &self.nodes[n].span;
            own.start <= span.start && span.end <= own.end
        };
        let mut found = HashMap::new();
        // From the outside in, so that the nearest one counts.
        for n in (0..=node).filter(around) {
            for (prefix, uri, _) in self.declarations(n) {
                found.insert(prefix, (namespace(&uri), uri));
            }
        }
        found
    }

    /// Whether what stands inside one element would mean the same inside another.
    pub fn portable(&self, from: usize, to: usize) -> bool {
        let there = self.scope(to);
        let own = self.declarations(from);
        own.iter()
            .all(|(prefix, uri, _)| there.get(prefix).is_some_and(|known| known.1 == *uri))
    }
}

pub(crate) fn escape(text: &str) -> String {
    let mut made = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => made.push_str("&amp;"),
            '<' => made.push_str("&lt;"),
            '>' => made.push_str("&gt;"),
            '"' => made.push_str("&quot;"),
            '\r' => made.push_str("&#13;"),
            other => made.push(other),
        }
    }
    made
}

/// The same for an attribute, where a literal line end or tab reads as a blank.
pub(crate) fn escape_value(text: &str) -> String {
    escape(text).replace('\n', "&#10;").replace('\t', "&#9;")
}

/// Replacements of byte ranges. Ranges may touch but not overlap; several at
/// one point are made in the order they were added.
#[derive(Default)]
pub(crate) struct Splices(Vec<(Range<usize>, String)>);

impl Splices {
    pub fn replace(&mut self, range: Range<usize>, with: impl Into<String>) {
        self.0.push((range, with.into()));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn apply(mut self, source: &str) -> Result<String, Refusal> {
        self.0.sort_by_key(|(range, _)| (range.start, range.end));
        let (mut made, mut at) = (String::with_capacity(source.len()), 0);
        for (range, with) in self.0 {
            let kept = source.get(at..range.start);
            made.push_str(kept.ok_or(Refusal("these edits can't be made together"))?);
            made.push_str(&with);
            at = range.end;
        }
        made.push_str(&source[at..]);
        Ok(made)
    }
}
