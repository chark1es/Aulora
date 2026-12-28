//! The parts of an open package: inflated under limits that trust no declared
//! size, with their checksums checked, and found through their relationships.

use crate::{
    Limits, Refusal,
    package::{self, Archive, Entry},
    xml::{Ns, Xml},
};
use flate2::{Crc, read::DeflateDecoder};
use std::{cell::Cell, collections::HashMap, io::Read};

const BROKEN: Refusal = Refusal("a part of the file is damaged");
const AMBIGUOUS: Refusal = Refusal("the package's entry names can be read two ways");
/// The extra field that gives an entry another name, which some readers take.
const UNICODE_PATH: u16 = 0x7075;
const BAD_LINK: Refusal = Refusal("a relationship in the file is unreadable");
pub(crate) const TRANSITIONAL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
pub(crate) const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/";

pub(crate) struct Parts<'a> {
    pub bytes: &'a [u8],
    pub archive: Archive<'a>,
    pub limits: Limits,
    /// By name in lower case, which the reader has made unique.
    names: HashMap<Vec<u8>, usize>,
    inflated: Cell<u64>,
    pub nodes: Cell<usize>,
}

/// One relationship of a part.
pub(crate) struct Link {
    pub id: String,
    /// The type's last segment, for the types of either conformance class.
    pub kind: String,
    /// The part it names, if it names one inside the package.
    pub target: Option<String>,
    /// The address it names otherwise, as it is written.
    pub outside: Option<String>,
}

impl<'a> Parts<'a> {
    pub fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, Refusal> {
        let archive = package::archive(bytes).map_err(Refusal)?;
        if archive.entries.iter().any(|e| renamed(bytes, e)) {
            return Err(AMBIGUOUS);
        }
        let names = archive.entries.iter().enumerate();
        let names = names
            .map(|(i, e)| (e.name.to_ascii_lowercase(), i))
            .collect();
        Ok(Self {
            bytes,
            archive,
            limits,
            names,
            inflated: Cell::new(0),
            nodes: Cell::new(0),
        })
    }

    /// Each public call is bounded by itself, not by the ones before it.
    pub fn reset(&self) {
        self.inflated.set(0);
        self.nodes.set(0);
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.names
            .get(&name.as_bytes().to_ascii_lowercase())
            .copied()
    }

    pub fn name(&self, part: usize) -> String {
        String::from_utf8_lossy(self.archive.entries[part].name).into_owned()
    }

    fn inflate(&self, part: usize) -> Result<Vec<u8>, Refusal> {
        let entry = &self.archive.entries[part];
        let left = self.limits.total - self.inflated.get().min(self.limits.total);
        let cap = self.limits.part.min(left);
        let source: Box<dyn Read + '_> = if entry.deflated {
            Box::new(DeflateDecoder::new(entry.data))
        } else {
            Box::new(entry.data)
        };
        let mut found = Vec::new();
        let read = source.take(cap + 1).read_to_end(&mut found);
        self.inflated.set(self.inflated.get() + found.len() as u64);
        if found.len() as u64 > cap {
            return Err(Refusal("a part of the file is too large to edit"));
        }
        read.map_err(|_| BROKEN)?;
        Ok(found)
    }

    /// A part's bytes, which must be what the directory says they are.
    pub fn read(&self, part: usize) -> Result<Vec<u8>, Refusal> {
        let entry = &self.archive.entries[part];
        let found = self.inflate(part)?;
        let mut crc = Crc::new();
        crc.update(&found);
        if found.len() as u64 != entry.unpacked || u64::from(crc.sum()) != entry.crc {
            return Err(BROKEN);
        }
        // A reader going by the local header would check another sum.
        let local = &self.bytes[entry.local.start + 14..entry.local.start + 18];
        if !entry.described && local != (entry.crc as u32).to_le_bytes() {
            return Err(BROKEN);
        }
        Ok(found)
    }

    pub fn text(&self, part: usize) -> Result<String, Refusal> {
        String::from_utf8(self.read(part)?).map_err(|_| Refusal("a part of the file isn't UTF-8"))
    }

    pub fn text_of(&self, name: &str) -> Result<String, Refusal> {
        let part = self.find(name);
        self.text(part.ok_or(Refusal("a part of the file is missing"))?)
    }

    /// The relationships of a part, or of the package for "". None is fine.
    pub fn links(&self, source: &str) -> Result<Vec<Link>, Refusal> {
        let Some(part) = self.find(&relationships(source)) else {
            return Ok(Vec::new());
        };
        self.links_in(&self.text(part)?, source)
    }

    /// The relationships some text holds, which belongs to `source`.
    pub fn links_in(&self, text: &str, source: &str) -> Result<Vec<Link>, Refusal> {
        let folder = source.rsplit_once('/').map_or("", |s| s.0);
        let xml = Xml::parse(text, self)?;
        // Relationships allow no alternatives, and a hidden one could be the
        // settings that forbid an edit.
        if xml.uncertain(0) {
            return Err(BAD_LINK);
        }
        let found = xml
            .children(0)
            .filter(|&n| xml.is(n, Ns::Rel, "Relationship"));
        found.map(|n| link(&xml, n, folder)).collect()
    }

    /// The one part a relationship of `kind` names, if the source has one.
    pub fn linked(&self, source: &str, kind: &str) -> Result<Option<usize>, Refusal> {
        let links = self.links(source)?;
        let mut found = links.iter().filter(|l| l.kind == kind);
        let Some(first) = found.next() else {
            return Ok(None);
        };
        if found.next().is_some() {
            return Err(BAD_LINK);
        }
        let target = first.target.as_deref().and_then(|t| self.find(t));
        target.map(Some).ok_or(BAD_LINK)
    }

    /// A signature covers the parts an edit would change.
    pub fn signed(&self) -> Result<bool, Refusal> {
        let folder = self.names.keys().any(|n| n.starts_with(b"_xmlsignatures/"));
        let links = self.links("")?;
        Ok(folder || links.iter().any(|l| l.kind.contains("digital-signature")))
    }
}

/// The part that holds another's relationships.
pub(crate) fn relationships(source: &str) -> String {
    match source.rsplit_once('/') {
        Some((folder, file)) => format!("{folder}/_rels/{file}.rels"),
        None => format!("_rels/{source}.rels"),
    }
}

/// Whether an extra field, in either header, names the entry otherwise.
fn renamed(bytes: &[u8], entry: &Entry) -> bool {
    let number = |at: &[u8]| usize::from(u16::from_le_bytes([at[0], at[1]]));
    let central = &bytes[entry.central.clone()];
    let local = &bytes[entry.local.start..entry.local.end - entry.data.len()];
    [(central, 46, 28), (local, 30, 26)]
        .into_iter()
        .any(|(header, fixed, lengths)| {
            let start = fixed + number(&header[lengths..]);
            let mut extra = &header[start..start + number(&header[lengths + 2..])];
            while extra.len() >= 4 {
                let (id, length) = (number(extra), number(&extra[2..]));
                let body = extra.get(4..4 + length).unwrap_or_default();
                // A version, the old name's checksum, then the other name.
                if id == usize::from(UNICODE_PATH) && body.get(5..) != Some(entry.name) {
                    return true;
                }
                extra = extra.get(4 + length..).unwrap_or_default();
            }
            false
        })
}

fn link(xml: &Xml, node: usize, folder: &str) -> Result<Link, Refusal> {
    let kind = xml.attribute(node, "Type").ok_or(BAD_LINK)?;
    let kind = kind
        .strip_prefix(TRANSITIONAL)
        .or_else(|| kind.strip_prefix(STRICT))
        .unwrap_or(kind);
    let target = xml.attribute(node, "Target").ok_or(BAD_LINK)?;
    let external = xml.attribute(node, "TargetMode") == Some("External");
    Ok(Link {
        id: xml.attribute(node, "Id").ok_or(BAD_LINK)?.to_owned(),
        kind: kind.to_owned(),
        target: (!external).then(|| resolve(folder, target)).flatten(),
        outside: external.then(|| target.to_owned()),
    })
}

/// A target relative to its source's folder. None if it leaves the package.
fn resolve(folder: &str, target: &str) -> Option<String> {
    let (folder, target) = match target.strip_prefix('/') {
        Some(rooted) => ("", rooted),
        None => (folder, target),
    };
    let mut path: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
    for segment in target.split('/') {
        match segment {
            "" => return None,
            "." => {}
            ".." => drop(path.pop()?),
            other => path.push(other),
        }
    }
    Some(path.join("/"))
}
