//! Does the content match the declared type? Nothing more is parsed here.

use serde::Serialize;
use std::io::{Cursor, Read};
use zip::ZipArchive;

const MAX_ENTRIES: usize = 10_000;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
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
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "not a ZIP package")?;
    bounded(&mut archive)?;
    if archive.index_for_name(main).is_none() {
        return Err("main part is missing");
    }
    let wanted = format!("application/vnd.openxmlformats-officedocument.{kind}.main+xml");
    if content_types(&mut archive)?.contains(&wanted) {
        Ok(())
    } else {
        Err("content does not match the declared type")
    }
}

fn bounded(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<(), &'static str> {
    if archive.len() > MAX_ENTRIES {
        return Err("too many entries");
    }
    let mut total = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|_| "damaged package")?;
        if entry.encrypted() {
            return Err("encrypted entry");
        }
        total = total.saturating_add(entry.size());
    }
    if total > MAX_UNPACKED {
        return Err("package unpacks too large");
    }
    Ok(())
}

// Declared sizes can lie, so the read itself is capped.
fn content_types(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<String, &'static str> {
    let entry = archive
        .by_name("[Content_Types].xml")
        .map_err(|_| "content types are missing or unreadable")?;
    let mut text = String::new();
    entry
        .take(MAX_TYPES + 1)
        .read_to_string(&mut text)
        .map_err(|_| "content types are unreadable")?;
    if text.len() as u64 > MAX_TYPES {
        return Err("content types are too large");
    }
    Ok(text)
}
