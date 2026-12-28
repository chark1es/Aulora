//! What a file is, and whether its bytes are that.

use crate::detect::{detect, mp3};
use aulora_documents::Format as Document;

/// The formats that the log keeps. Office files and PDFs have editors that know
/// their structure. Text is any UTF-8, whatever its extension says. Everything else is
/// [`Other`](Self::Other).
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
    /// One that browsers and phones play, by its bytes.
    Film,
    /// The same. A container that can hold either may be this too.
    Sound,
    /// Nothing looks into it, and it is only ever saved.
    Other,
}

const ALL: [Format; 12] = [
    Format::Docx,
    Format::Xlsx,
    Format::Pptx,
    Format::Pdf,
    Format::Png,
    Format::Jpeg,
    Format::Gif,
    Format::Webp,
    Format::Text,
    Format::Film,
    Format::Sound,
    Format::Other,
];

/// People read this, after "That doesn't work: ".
const ANOTHER_KIND: &str = "this is another kind of file";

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
            Self::Film => "film",
            Self::Sound => "sound",
            Self::Other => "other",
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

    pub fn is_media(self) -> bool {
        matches!(self, Self::Film | Self::Sound)
    }

    /// Which film or sound it is, only its bytes say: see [`detect`](crate::detect()).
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
            Self::Film | Self::Sound | Self::Other => "application/octet-stream",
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
            // Both can be in the same containers, and only a player looks inside.
            Self::Film => matches!(
                detect(bytes),
                Some("video/mp4" | "video/quicktime" | "video/webm" | "audio/ogg")
            ),
            Self::Sound => detect(bytes).is_some_and(is_media),
            Self::Other => true,
            // A NUL is no text, and Postgres and most editors refuse it.
            _ => std::str::from_utf8(bytes).is_ok_and(|text| !text.contains('\0')),
        };
        match right {
            true => Ok(()),
            false => Err(ANOTHER_KIND),
        }
    }

    /// What a new file is kept as that somebody took for this: that if its bytes agree, or else
    /// what they say. So a file with the wrong ending, or one that is damaged, is kept as well, and
    /// nothing opens it as what it isn't.
    pub(crate) fn settled(self, bytes: &[u8]) -> Self {
        if self != Self::Other && self.check(bytes).is_ok() {
            return self;
        }
        let found = match detect(bytes) {
            Some("image/png") => Self::Png,
            Some("image/jpeg") => Self::Jpeg,
            Some("image/gif") => Self::Gif,
            Some("image/webp") => Self::Webp,
            Some("application/pdf") => Self::Pdf,
            Some("audio/mpeg") if !self.is_media() && mp3(bytes) => Self::Other,
            Some(mime) if mime.starts_with("video/") => Self::Film,
            Some(mime) if is_media(mime) => Self::Sound,
            _ => Self::Other,
        };
        match found.check(bytes) {
            Ok(()) => found,
            Err(_) => Self::Other,
        }
    }
}

fn is_media(mime: &str) -> bool {
    mime.starts_with("video/") || mime.starts_with("audio/")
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
        // A new version of a picture, from a phone.
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        assert_eq!(Format::Jpeg.check(heic), Err(ANOTHER_KIND));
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

    const FILM: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2";
    const WAVE: &[u8] = b"RIFF\x24\0\0\0WAVEfmt ";

    #[test]
    fn a_film_and_a_sound_are_told_by_their_bytes() {
        assert!(Format::Film.check(FILM).is_ok());
        // A voice can be in the container of a film.
        assert!(Format::Sound.check(FILM).is_ok());
        assert!(Format::Sound.check(WAVE).is_ok());
        for (format, bytes) in [
            (Format::Film, WAVE),
            (Format::Film, b"\x89PNG\r\n\x1a\nrest".as_slice()),
            (Format::Sound, b"#!/bin/sh".as_slice()),
            (Format::Sound, b"%PDF-1.7".as_slice()),
        ] {
            assert!(format.check(bytes).is_err(), "{format:?}");
        }
        for anything in [b"".as_slice(), b"MZ\0\0", FILM] {
            assert!(Format::Other.check(anything).is_ok());
        }
    }

    #[test]
    fn a_new_file_is_what_its_bytes_say() {
        let png = b"\x89PNG\r\n\x1a\nrest".as_slice();
        // A frame of an MP3 without anything before it, and a program that begins like one.
        let frame = b"\xff\xfb\x90\x64\0\0".as_slice();
        for (claimed, bytes, kept) in [
            (Format::Film, FILM, Format::Film),
            (Format::Sound, FILM, Format::Sound),
            (Format::Film, WAVE, Format::Sound),
            (Format::Other, FILM, Format::Film),
            (Format::Other, WAVE, Format::Sound),
            (Format::Sound, frame, Format::Sound),
            (Format::Other, frame, Format::Other),
            (Format::Text, frame, Format::Other),
            (Format::Jpeg, png, Format::Png),
            (Format::Other, png, Format::Png),
            (Format::Text, b"a\0b".as_slice(), Format::Other),
            (
                Format::Docx,
                b"PK\x03\x04 cut off".as_slice(),
                Format::Other,
            ),
            (Format::Pdf, b"%PDF-1.7 cut off".as_slice(), Format::Other),
            (Format::Png, b"<script>".as_slice(), Format::Other),
            // Nobody said that it is a text, and it is only saved then.
            (Format::Other, b"<script>".as_slice(), Format::Other),
            (Format::Text, b"<script>".as_slice(), Format::Text),
        ] {
            assert_eq!(claimed.settled(bytes), kept, "{claimed:?}");
        }
    }
}
