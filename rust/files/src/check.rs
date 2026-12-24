//! Does the content match the declared type? Nothing more is parsed here.

use crate::package::{self, Entry};
use flate2::read::DeflateDecoder;
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use serde::Serialize;
use std::io::Read;

/// The only entry this check decompresses.
const MAX_TYPES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Docx,
    Xlsx,
    Pptx,
    Pdf,
}

impl Format {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        [Self::Docx, Self::Xlsx, Self::Pptx, Self::Pdf]
            .into_iter()
            .find(|f| f.as_str() == text)
    }

    pub(crate) fn check(self, bytes: &[u8]) -> Result<(), &'static str> {
        match self {
            Self::Pdf => pdf(bytes),
            Self::Docx => ooxml(bytes, "wordprocessingml.document", "word/document.xml"),
            Self::Xlsx => ooxml(bytes, "spreadsheetml.sheet", "xl/workbook.xml"),
            Self::Pptx => ooxml(bytes, "presentationml.presentation", "ppt/presentation.xml"),
        }
    }
}

fn pdf(bytes: &[u8]) -> Result<(), &'static str> {
    let tail = &bytes[bytes.len().saturating_sub(1024)..];
    if bytes.starts_with(b"%PDF-") && tail.windows(5).any(|w| w == b"%%EOF") {
        Ok(())
    } else {
        Err("not a PDF")
    }
}

/// `kind` names the main part's content type, which macro-enabled and template
/// packages do not carry.
fn ooxml(bytes: &[u8], kind: &str, main: &str) -> Result<(), &'static str> {
    let entries = package::entries(bytes)?;
    if !entries.iter().any(|e| e.name == main.as_bytes()) {
        return Err("main part is missing");
    }
    let types = entries
        .iter()
        .find(|e| e.name == b"[Content_Types].xml")
        .ok_or("content types are missing")?;
    let wanted = format!("application/vnd.openxmlformats-officedocument.{kind}.main+xml");
    match override_of(&content_types(types)?, &format!("/{main}"))? {
        Some(declared) if declared == wanted => Ok(()),
        _ => Err("content does not match the declared type"),
    }
}

// Declared sizes can lie, so the read itself is capped.
fn content_types(entry: &Entry) -> Result<String, &'static str> {
    let source: Box<dyn Read + '_> = if entry.deflated {
        Box::new(DeflateDecoder::new(entry.data))
    } else {
        Box::new(entry.data)
    };
    let mut text = String::new();
    source
        .take(MAX_TYPES + 1)
        .read_to_string(&mut text)
        .map_err(|_| "content types are unreadable")?;
    if text.len() as u64 > MAX_TYPES {
        return Err("content types are too large");
    }
    Ok(text)
}

/// The content type that an `Override` directly under `Types` gives `part`.
/// Comments, other elements and other parts' overrides say nothing about it.
fn override_of(xml: &str, part: &str) -> Result<Option<String>, &'static str> {
    const BAD: &str = "content types are unreadable";
    let mut reader = Reader::from_str(xml);
    let (mut depth, mut found) = (0usize, None);
    loop {
        let (element, opens) = match reader.read_event().map_err(|_| BAD)? {
            Event::Start(element) => (element, true),
            Event::Empty(element) => (element, false),
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or(BAD)?;
                continue;
            }
            Event::DocType(_) => return Err(BAD),
            Event::Eof => return Ok(found),
            _ => continue,
        };
        let name = element.local_name();
        if depth == 0 && name.as_ref() != b"Types" {
            return Err(BAD);
        }
        if depth == 1 && name.as_ref() == b"Override" {
            let (named, kind) = attributes(&element)?;
            if named.eq_ignore_ascii_case(part) && found.replace(kind).is_some() {
                return Err("the main part is declared twice");
            }
        }
        depth += usize::from(opens);
    }
}

fn attributes(element: &BytesStart) -> Result<(String, String), &'static str> {
    const BAD: &str = "content types are unreadable";
    let (mut part, mut kind) = (String::new(), String::new());
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|_| BAD)?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| BAD)?
            .into_owned();
        match attribute.key.as_ref() {
            b"PartName" => part = value,
            b"ContentType" => kind = value,
            _ => {}
        }
    }
    Ok((part, kind))
}
