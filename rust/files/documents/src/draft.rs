//! A package while a structural edit is being worked out: parts as they are to
//! be, with those that are new and those that go. Each change to a part is made
//! on what the last one left, so an edit can be a row of small steps.

use crate::{
    Expected, Plan, Refusal,
    parts::{self, Link, Parts},
    write::{self, Change, Changes},
    xml::{Splices, Xml, escape},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{BuildHasher, RandomState},
    ops::Range,
};

const TYPES: &str = "[Content_Types].xml";
const MISSING: Refusal = Refusal("a part of the file is missing");
const TWICE: Refusal = Refusal("two relationships in the file have the same ID");

/// A number for a new slide or sheet, by chance. **The next one after the highest won't do**: a
/// slide that somebody has just removed can have had it, and whoever still looks at that one
/// would then write into the new one.
pub(crate) fn unused(range: Range<u32>, is_taken: impl Fn(u32) -> bool) -> Option<u32> {
    let (first, room) = (range.start, u64::from(range.end - range.start));
    let chance = RandomState::new();
    let some = (0..1000_u32).map(|nth| first + (chance.hash_one(nth) % room) as u32);
    some.chain(range).find(|number| !is_taken(*number))
}

pub(crate) struct Draft<'p, 'a> {
    pub parts: &'p Parts<'a>,
    replaced: BTreeMap<usize, String>,
    removed: BTreeSet<usize>,
    added: Vec<(String, Vec<u8>)>,
}

impl<'p, 'a> Draft<'p, 'a> {
    pub fn new(parts: &'p Parts<'a>) -> Self {
        Self {
            parts,
            replaced: BTreeMap::new(),
            removed: BTreeSet::new(),
            added: Vec::new(),
        }
    }

    /// The part as it stands now, by name.
    pub fn text(&self, name: &str) -> Result<String, Refusal> {
        if let Some((_, content)) = self.added.iter().find(|a| a.0.eq_ignore_ascii_case(name)) {
            return String::from_utf8(content.clone()).map_err(|_| MISSING);
        }
        let part = self.parts.find(name).ok_or(MISSING)?;
        match self.replaced.get(&part) {
            Some(text) => Ok(text.clone()),
            None => self.parts.text(part),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        let there = self.parts.find(name);
        there.is_some_and(|part| !self.removed.contains(&part))
            || self.added.iter().any(|a| a.0.eq_ignore_ascii_case(name))
    }

    /// Gives a part new text, or adds it.
    pub fn put(&mut self, name: &str, text: String) {
        if let Some(added) = self
            .added
            .iter_mut()
            .find(|a| a.0.eq_ignore_ascii_case(name))
        {
            added.1 = text.into_bytes();
            return;
        }
        match self.parts.find(name) {
            Some(part) => {
                self.replaced.insert(part, text);
            }
            None => self.added.push((name.to_owned(), text.into_bytes())),
        }
    }

    /// Splices of a part as it stands now.
    pub fn change(
        &mut self,
        name: &str,
        edit: impl FnOnce(&Xml, &mut Splices) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let source = self.text(name)?;
        let xml = Xml::parse(&source, self.parts)?;
        let mut splices = Splices::default();
        edit(&xml, &mut splices)?;
        if !splices.is_empty() {
            let text = splices.apply(&source)?;
            self.put(name, text);
        }
        Ok(())
    }

    /// Takes a part away with its relationships and its content type.
    pub fn remove(&mut self, name: &str) -> Result<(), Refusal> {
        for name in [name.to_owned(), parts::relationships(name)] {
            if let Some(part) = self.parts.find(&name) {
                self.replaced.remove(&part);
                self.removed.insert(part);
            }
        }
        let own = format!("/{name}");
        self.change(TYPES, |xml, splices| {
            for node in xml.children(0) {
                let named = xml.attribute(node, "PartName");
                if named.is_some_and(|n| n.eq_ignore_ascii_case(&own)) {
                    splices.replace(xml.nodes[node].span.clone(), "");
                }
            }
            Ok(())
        })
    }

    pub fn links(&self, source: &str) -> Result<Vec<Link>, Refusal> {
        let name = parts::relationships(source);
        if !self.has(&name) {
            return Ok(Vec::new());
        }
        let links = self.parts.links_in(&self.text(&name)?, source)?;
        // A change to one of two would be made to both.
        let ids = links.iter().map(|l| l.id.as_str());
        let apart = ids.collect::<BTreeSet<_>>().len() == links.len();
        apart.then_some(links).ok_or(TWICE)
    }

    /// Adds a relationship of a known kind and returns its ID. The target is as
    /// the relationship writes it.
    pub fn link(&mut self, source: &str, kind: &str, target: &str) -> Result<String, Refusal> {
        self.link_to(source, kind, target, "")
    }

    /// The same to an address outside the package.
    pub fn link_outside(
        &mut self,
        source: &str,
        kind: &str,
        address: &str,
    ) -> Result<String, Refusal> {
        self.link_to(source, kind, address, " TargetMode=\"External\"")
    }

    fn link_to(
        &mut self,
        source: &str,
        kind: &str,
        target: &str,
        mode: &str,
    ) -> Result<String, Refusal> {
        let links = self.links(source)?;
        // The part can name one that isn't there, which the new one must not become.
        let text = self.text(source).unwrap_or_default();
        let named = |id: &str| {
            ['"', '\'']
                .iter()
                .any(|q| text.contains(&format!("{q}{id}{q}")))
        };
        let taken = |id: &String| named(id) || links.iter().any(|l| l.id.eq_ignore_ascii_case(id));
        let mut free = (1..).map(|n| format!("rId{n}")).filter(|id| !taken(id));
        let id = free.next().unwrap_or_default();
        let name = parts::relationships(source);
        if !self.has(&name) {
            let empty = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                </Relationships>";
            self.put(&name, empty.to_owned());
        }
        let base = if self.strict()? {
            parts::STRICT
        } else {
            parts::TRANSITIONAL
        };
        self.change(&name, |xml, splices| {
            let made = format!(
                "<{}Relationship Id=\"{id}\" Type=\"{base}{kind}\" Target=\"{}\"{mode}/>",
                xml.nodes[0].prefix(),
                escape(target)
            );
            append(xml, 0, &made, splices);
            Ok(())
        })?;
        Ok(id)
    }

    /// Which class of the format the package is in, by its own relationships.
    pub fn strict(&self) -> Result<bool, Refusal> {
        Ok(self.text("_rels/.rels")?.contains(parts::STRICT))
    }

    /// Takes a relationship away.
    pub fn unlink(&mut self, source: &str, id: &str) -> Result<(), Refusal> {
        self.links(source)?;
        self.change(&parts::relationships(source), |xml, splices| {
            for node in xml.children(0) {
                if xml.attribute(node, "Id") == Some(id) {
                    splices.replace(xml.nodes[node].span.clone(), "");
                }
            }
            Ok(())
        })
    }

    /// Says what a new part holds: the end of its type, after
    /// `application/vnd.openxmlformats-officedocument.`.
    pub fn declare(&mut self, name: &str, kind: &str) -> Result<(), Refusal> {
        self.declare_as(
            name,
            &format!("application/vnd.openxmlformats-officedocument.{kind}+xml"),
        )
    }

    pub fn declare_as(&mut self, name: &str, content_type: &str) -> Result<(), Refusal> {
        self.change(TYPES, |xml, splices| {
            let made = format!(
                "<{}Override PartName=\"/{}\" ContentType=\"{}\"/>",
                xml.nodes[0].prefix(),
                escape(name),
                escape(content_type)
            );
            append(xml, 0, &made, splices);
            Ok(())
        })
    }

    /// Whether nothing has this name, and nothing is left of a part that had it: its
    /// relationships or its type would become the new one's.
    pub fn free(&self, name: &str) -> bool {
        if self.has(name) || self.has(&parts::relationships(name)) {
            return false;
        }
        let types = self.text(TYPES).unwrap_or_default().to_ascii_lowercase();
        let lower = name.to_ascii_lowercase();
        let typed = |quote: &char| types.contains(&format!("{quote}/{lower}{quote}"));
        !['"', '\''].iter().any(typed)
    }

    /// The first name `folder/stemN.xml` that is free.
    pub fn free_name(&self, folder: &str, stem: &str) -> String {
        let slash = if folder.is_empty() { "" } else { "/" };
        let mut names = (1..).map(|n: u32| format!("{folder}{slash}{stem}{n}.xml"));
        names.find(|name| self.free(name)).unwrap_or_default()
    }

    /// The package as it would be written now.
    pub fn preview(&self) -> Result<Vec<u8>, Refusal> {
        let mut changes = Changes::new();
        for (part, text) in &self.replaced {
            changes.insert(*part, Change::Replace(text.clone().into_bytes()));
        }
        for part in &self.removed {
            changes.insert(*part, Change::Remove);
        }
        write::rewrite(self.parts.bytes, &self.parts.archive, &changes, &self.added)
    }

    pub fn plan(self, stale_caches: Vec<String>, expected: Expected) -> Result<Plan, Refusal> {
        let mut replace = Vec::new();
        for (part, text) in self.replaced {
            // One that came back to what it was isn't a change.
            if self.parts.text(part)? != text {
                replace.push((part, text));
            }
        }
        Ok(Plan {
            replace,
            remove: self.removed.into_iter().collect(),
            add: self.added,
            stale_caches,
            expected,
        })
    }
}

/// Puts XML after an element's last child, opening it if it is empty.
pub(crate) fn append(xml: &Xml, node: usize, made: &str, splices: &mut Splices) {
    let element = &xml.nodes[node];
    if element.empty {
        let tail = element.span.end - 2..element.span.end;
        splices.replace(tail, format!(">{made}</{}>", element.qname));
    } else {
        splices.replace(element.content.end..element.content.end, made);
    }
}

/// Puts XML before an element's first child, opening it if it is empty.
pub(crate) fn prepend(xml: &Xml, node: usize, made: &str, splices: &mut Splices) {
    let element = &xml.nodes[node];
    if element.empty {
        append(xml, node, made, splices);
    } else {
        splices.replace(element.content.start..element.content.start, made);
    }
}
