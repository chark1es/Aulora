//! Does the content match the declared type? Nothing more is parsed here.

use crate::{opc, package};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Docx,
    Xlsx,
    Pptx,
    Pdf,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Docx, Self::Xlsx, Self::Pptx, Self::Pdf]
            .into_iter()
            .find(|f| f.as_str() == text)
    }

    /// Returns the main part's name for an Office package.
    pub fn check(self, bytes: &[u8]) -> Result<Option<String>, &'static str> {
        match self {
            Self::Pdf => pdf(bytes).map(|()| None),
            Self::Docx => ooxml(bytes, "wordprocessingml.document").map(Some),
            Self::Xlsx => ooxml(bytes, "spreadsheetml.sheet").map(Some),
            Self::Pptx => ooxml(bytes, "presentationml.presentation").map(Some),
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
fn ooxml(bytes: &[u8], kind: &str) -> Result<String, &'static str> {
    let main = opc::main_part(&package::entries(bytes)?)?;
    let wanted = format!("application/vnd.openxmlformats-officedocument.{kind}.main+xml");
    match main.content_type {
        Some(declared) if declared == wanted => Ok(main.name),
        _ => Err("content does not match the declared type"),
    }
}
