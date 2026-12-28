//! A package while a structural edit is being worked out: parts as they are to
//! be, with those that are new. Each change to a part is made
//! on what the last one left, so an edit can be a row of small steps.

use crate::{
    Expected, Plan, Refusal,
    parts::{self, Link, Parts},
    xml::{Splices, Xml, escape},
};
use std::collections::BTreeMap;

const TYPES: &str = "[Content_Types].xml";
const MISSING: Refusal = Refusal("a part of the file is missing");

pub(crate) struct Draft<'p, 'a> {
    pub parts: &'p Parts<'a>,
    replaced: BTreeMap<usize, String>,
    added: Vec<(String, Vec<u8>)>,
}

impl<'p, 'a> Draft<'p, 'a> {
    pub fn new(parts: &'p Parts<'a>) -> Self {
        Self {
            parts,
            replaced: BTreeMap::new(),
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
        self.parts.find(name).is_some() || self.added.iter().any(|a| a.0.eq_ignore_ascii_case(name))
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

    pub fn links(&self, source: &str) -> Result<Vec<Link>, Refusal> {
        let name = parts::relationships(source);
        if !self.has(&name) {
            return Ok(Vec::new());
        }
        self.parts.links_in(&self.text(&name)?, source)
    }

    /// Adds a relationship of a known kind and returns its ID. The target is as
    /// the relationship writes it.
    pub fn link(&mut self, source: &str, kind: &str, target: &str) -> Result<String, Refusal> {
        let links = self.links(source)?;
        let taken = |id: &String| links.iter().any(|l| l.id.eq_ignore_ascii_case(id));
        let mut free = (1..).map(|n| format!("rId{n}")).filter(|id| !taken(id));
        let id = free.next().unwrap_or_default();
        let name = parts::relationships(source);
        if !self.has(&name) {
            let empty = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                </Relationships>";
            self.put(&name, empty.to_owned());
        }
        // The package's own say which class of the format it is in.
        let strict = self.text("_rels/.rels")?.contains(parts::STRICT);
        let base = if strict {
            parts::STRICT
        } else {
            parts::TRANSITIONAL
        };
        self.change(&name, |xml, splices| {
            let made = format!(
                "<{}Relationship Id=\"{id}\" Type=\"{base}{kind}\" Target=\"{}\"/>",
                xml.nodes[0].prefix(),
                escape(target)
            );
            append(xml, 0, &made, splices);
            Ok(())
        })?;
        Ok(id)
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

    /// The first name `folder/stemN.xml` nothing has.
    pub fn free_name(&self, folder: &str, stem: &str) -> String {
        let slash = if folder.is_empty() { "" } else { "/" };
        let mut names = (1..).map(|n: u32| format!("{folder}{slash}{stem}{n}.xml"));
        names.find(|name| !self.has(name)).unwrap_or_default()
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
            remove: Vec::new(),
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
