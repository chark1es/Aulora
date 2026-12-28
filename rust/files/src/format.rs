//! What a file is, and whether its bytes are that.

use aulora_documents::Format as Document;

/// The formats that the log keeps. Office files and PDFs have editors that know
/// their structure. Text is any UTF-8, whatever its extension says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Format {
    Docx,
    Xlsx,
    Pptx,
    Pdf,
    Png,
    Jpeg,
    Gif,
    Webp,
    Text,
}

const ALL: [Format; 9] = [
    Format::Docx,
    Format::Xlsx,
    Format::Pptx,
    Format::Pdf,
    Format::Png,
    Format::Jpeg,
    Format::Gif,
    Format::Webp,
    Format::Text,
];

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Text => "text",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        ALL.into_iter().find(|f| f.as_str() == text)
    }

    /// Office files and PDFs. Only these are kept the same in Drive.
    pub fn document(self) -> Option<Document> {
        match self {
            Self::Docx => Some(Document::Docx),
            Self::Xlsx => Some(Document::Xlsx),
            Self::Pptx => Some(Document::Pptx),
            Self::Pdf => Some(Document::Pdf),
            _ => None,
        }
    }

    pub fn is_image(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::Gif | Self::Webp)
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Pptx => {
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            }
            Self::Pdf => "application/pdf",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Text => "text/plain; charset=utf-8",
        }
    }

    pub(crate) fn check(self, bytes: &[u8]) -> Result<(), &'static str> {
        if let Some(document) = self.document() {
            return document.check(bytes).map(drop);
        }
        let right = match self {
            Self::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            Self::Jpeg => bytes.starts_with(b"\xff\xd8\xff"),
            Self::Gif => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
            Self::Webp => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
            // A NUL is no text, and Postgres and most editors refuse it.
            _ => std::str::from_utf8(bytes).is_ok_and(|text| !text.contains('\0')),
        };
        match right {
            true => Ok(()),
            false => Err("the content is not what its type says"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_back() {
        for format in ALL {
            assert_eq!(Format::parse(format.as_str()), Some(format));
        }
        assert_eq!(Format::parse("svg"), None);
    }

    #[test]
    fn images_and_text_have_to_be_what_they_say() {
        let samples: [(Format, &[u8]); 5] = [
            (Format::Png, b"\x89PNG\r\n\x1a\nrest"),
            (Format::Jpeg, b"\xff\xd8\xff\xe0rest"),
            (Format::Gif, b"GIF89a\x01\0\x01\0\x80\0\0"),
            (Format::Webp, b"RIFF\0\0\0\0WEBPrest"),
            (Format::Text, "Grüße\n".as_bytes()),
        ];
        for (format, bytes) in samples {
            for (other, _) in samples {
                assert_eq!(other.check(bytes).is_ok(), other == format, "{other:?}");
            }
        }
        assert!(Format::Text.check(b"").is_ok());
        assert!(Format::Text.check(b"a\0b").is_err());
        assert!(Format::Text.check(b"\xff\xfe").is_err());
    }
}
