//! A package's main part and its content type, found as OPC defines them.

use crate::package::Entry;
use flate2::read::DeflateDecoder;
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use std::{collections::HashSet, io::Read};

/// The cap on each of the two parts this check inflates.
const MAX_XML: u64 = 1024 * 1024;

/// The relationship naming the main part: transitional, then strict.
const OFFICE_DOCUMENT: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
];

const BAD_TYPES: &str = "content types are unreadable";
const BAD_RELATIONSHIPS: &str = "package relationships are unreadable";
const BAD_TARGET: &str = "main document target is invalid";
const TWICE: &str = "the main part is declared twice";

/// The main part's name, as its entry spells it, and its declared type.
pub(crate) struct Main {
    pub name: String,
    pub content_type: Option<String>,
}

pub(crate) fn main_part(entries: &[Entry]) -> Result<Main, &'static str> {
    let types = part(entries, "[Content_Types].xml").ok_or("content types are missing")?;
    let types = text(types, "content types are too large", BAD_TYPES)?;
    let relationships = part(entries, "_rels/.rels").ok_or("package relationships are missing")?;
    let relationships = text(
        relationships,
        "package relationships are too large",
        BAD_RELATIONSHIPS,
    )?;
    let target = office_document(&relationships)?;
    let entry = part(entries, &target).ok_or("main part is missing")?;
    let name = std::str::from_utf8(entry.name).map_err(|_| BAD_TARGET)?;
    Ok(Main {
        content_type: content_type(&types, name)?,
        name: name.to_owned(),
    })
}

/// Part names are equivalent regardless of ASCII case, and no two entries of a
/// package differ only in that.
fn part<'a, 'b>(entries: &'a [Entry<'b>], name: &str) -> Option<&'a Entry<'b>> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name.as_bytes()))
}

// Declared sizes can lie, so the read itself is capped.
fn text(
    entry: &Entry,
    too_large: &'static str,
    unreadable: &'static str,
) -> Result<String, &'static str> {
    let source: Box<dyn Read + '_> = if entry.deflated {
        Box::new(DeflateDecoder::new(entry.data))
    } else {
        Box::new(entry.data)
    };
    let mut bytes = Vec::new();
    source
        .take(MAX_XML + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable)?;
    if bytes.len() as u64 > MAX_XML {
        return Err(too_large);
    }
    String::from_utf8(bytes).map_err(|_| unreadable)
}

struct Element {
    name: Vec<u8>,
    attributes: Vec<(Vec<u8>, String)>,
}

impl Element {
    fn get(&self, name: &str) -> Option<&str> {
        let found = self.attributes.iter().find(|a| a.0 == name.as_bytes());
        found.map(|a| a.1.as_str())
    }
}

/// The elements directly under `root`, of a document that is exactly one
/// complete `root`. Comments and anything deeper say nothing, and a DTD is
/// refused.
fn children(xml: &str, root: &str, bad: &'static str) -> Result<Vec<Element>, &'static str> {
    let mut reader = Reader::from_str(xml.strip_prefix('\u{feff}').unwrap_or(xml));
    let (mut depth, mut rooted, mut found) = (0usize, false, Vec::new());
    loop {
        let (element, opens) = match reader.read_event().map_err(|_| bad)? {
            Event::Start(element) => (element, true),
            Event::Empty(element) => (element, false),
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or(bad)?;
                continue;
            }
            Event::DocType(_) => return Err(bad),
            Event::Eof if rooted && depth == 0 => return Ok(found),
            Event::Eof => return Err(bad),
            other if depth == 0 && !may_surround(&other) => return Err(bad),
            _ => continue,
        };
        if depth == 0 {
            if rooted || element.local_name().as_ref() != root.as_bytes() {
                return Err(bad);
            }
            rooted = true;
        }
        if depth == 1 {
            found.push(read(&element).ok_or(bad)?);
        }
        depth += usize::from(opens);
    }
}

/// What may stand before or after the root element.
fn may_surround(event: &Event) -> bool {
    match event {
        Event::Decl(_) | Event::PI(_) | Event::Comment(_) => true,
        Event::Text(text) => text.iter().all(u8::is_ascii_whitespace),
        _ => false,
    }
}

fn read(element: &BytesStart) -> Option<Element> {
    let mut attributes = Vec::new();
    // quick-xml looks for duplicates by comparing each name with every other,
    // which a hostile element with 100,000 attributes turns into minutes.
    let mut seen = HashSet::new();
    for attribute in element.attributes().with_checks(false) {
        let attribute = attribute.ok()?;
        if !seen.insert(attribute.key.as_ref().to_vec()) {
            return None;
        }
        let value = attribute.normalized_value(XmlVersion::Implicit1_0).ok()?;
        attributes.push((attribute.key.as_ref().to_vec(), value.into_owned()));
    }
    Some(Element {
        name: element.local_name().as_ref().to_vec(),
        attributes,
    })
}

/// The part the package's one `officeDocument` relationship names.
fn office_document(xml: &str) -> Result<String, &'static str> {
    let mut found = children(xml, "Relationships", BAD_RELATIONSHIPS)?
        .into_iter()
        .filter(|e| {
            e.name == b"Relationship" && e.get("Type").is_some_and(|t| OFFICE_DOCUMENT.contains(&t))
        });
    let relationship = found.next().ok_or("no main document relationship")?;
    if found.next().is_some() {
        return Err("two main document relationships");
    }
    match relationship.get("TargetMode") {
        None | Some("Internal") => {}
        Some(_) => return Err("main document is external"),
    }
    resolve(relationship.get("Target").ok_or(BAD_TARGET)?)
}

/// A target of the package's own relationships is relative to its root. No
/// segment may be empty or a dot, so none can leave it.
fn resolve(target: &str) -> Result<String, &'static str> {
    let path = target.strip_prefix('/').unwrap_or(target);
    if path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return Err(BAD_TARGET);
    }
    Ok(path.to_owned())
}

/// The type OPC gives a part: its `Override`, else the `Default` for its
/// extension. Either declared twice is ambiguous.
fn content_type(types: &str, name: &str) -> Result<Option<String>, &'static str> {
    let elements = children(types, "Types", BAD_TYPES)?;
    let only = |element: &[u8], attribute: &str, value: &str| {
        let mut found = elements.iter().filter(|e| {
            e.name == element
                && e.get(attribute)
                    .is_some_and(|v| v.eq_ignore_ascii_case(value))
        });
        let first = found.next();
        match found.next() {
            None => Ok(first.and_then(|e| e.get("ContentType")).map(str::to_owned)),
            Some(_) => Err(TWICE),
        }
    };
    let own = only(b"Override", "PartName", &format!("/{name}"))?;
    let file = name.rsplit_once('/').map_or(name, |(_, file)| file);
    let by_extension = match file.rsplit_once('.') {
        Some((_, extension)) => only(b"Default", "Extension", extension)?,
        None => None,
    };
    Ok(own.or(by_extension))
}
