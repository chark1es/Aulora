//! What a file's first bytes say it is, and how it may be served.

/// The type that a browser may show or play inside a page, if the bytes are one.
/// Nothing here can run a script: an SVG or HTML file is never among them.
pub(crate) fn detect(head: &[u8]) -> Option<&'static str> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    let found = [
        (at(0, b"\x89PNG\r\n\x1a\n"), "image/png"),
        (at(0, b"\xff\xd8\xff"), "image/jpeg"),
        (at(0, b"GIF87a") || at(0, b"GIF89a"), "image/gif"),
        (at(0, b"RIFF") && at(8, b"WEBP"), "image/webp"),
        (at(4, b"ftypavif") || at(4, b"ftypavis"), "image/avif"),
        (at(0, b"RIFF") && at(8, b"WAVE"), "audio/wav"),
        (at(0, b"OggS"), "audio/ogg"),
        (at(0, b"fLaC"), "audio/flac"),
        (at(0, b"ID3") || mp3(head), "audio/mpeg"),
        (at(4, b"ftypM4A"), "audio/mp4"),
        (at(4, b"ftypqt"), "video/quicktime"),
        (at(4, b"ftyp"), "video/mp4"),
        (at(0, b"\x1a\x45\xdf\xa3"), "video/webm"),
        (at(0, b"%PDF-"), "application/pdf"),
    ];
    found.into_iter().find_map(|(is, mime)| is.then_some(mime))
}

/// A frame header: eleven bits set, layer 3, and neither a bad rate nor frequency.
fn mp3(head: &[u8]) -> bool {
    matches!(head, [0xff, b, c, ..] if b & 0xe6 == 0xe2 && c >> 4 != 15 && c & 0x0c != 0x0c)
}

/// Containers hold sound or pictures, and only the uploader's program looked inside.
fn alike(declared: &str, detected: &str) -> bool {
    declared == detected
        || matches!(
            (declared, detected),
            ("video/ogg" | "audio/opus", "audio/ogg")
                | ("audio/webm" | "video/x-matroska", "video/webm")
                | ("audio/mp4" | "audio/x-m4a" | "video/quicktime", "video/mp4")
                | ("audio/x-wav" | "audio/wave", "audio/wav")
                | ("audio/mp3", "audio/mpeg")
        )
}

/// What to say a file is: what was declared, unless that is a type that is shown and
/// the bytes are something else.
pub(super) fn settle(declared: &str, detected: Option<&str>) -> String {
    let declared = declared
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/.+-_".contains(&b);
    let valid = declared.split('/').filter(|part| !part.is_empty()).count() == 2
        && declared.len() <= 127
        && declared.bytes().all(plain);
    let shown = ["image/", "audio/", "video/"]
        .iter()
        .any(|kind| declared.starts_with(kind));
    match detected {
        Some(found) if valid && alike(&declared, found) => declared,
        Some(found) if !valid || shown => found.into(),
        // An SVG keeps its name. It is only ever saved, never shown by itself.
        None if shown && declared != "image/svg+xml" => "application/octet-stream".into(),
        _ if valid => declared,
        _ => "application/octet-stream".into(),
    }
}

/// The type for a response that may be shown inside a page. Everything else is sent
/// as bytes to save.
pub(crate) fn inline(mime: &str) -> bool {
    matches!(
        mime,
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/avif"
            | "audio/wav"
            | "audio/x-wav"
            | "audio/wave"
            | "audio/ogg"
            | "audio/opus"
            | "audio/flac"
            | "audio/mpeg"
            | "audio/mp3"
            | "audio/mp4"
            | "audio/x-m4a"
            | "audio/webm"
            | "video/mp4"
            | "video/webm"
            | "video/ogg"
            | "video/quicktime"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n....";

    #[test]
    fn the_bytes_decide_what_is_shown() {
        assert_eq!(settle("image/png", detect(PNG)), "image/png");
        assert_eq!(settle("IMAGE/PNG; a=b", detect(PNG)), "image/png");
        // A page in the clothes of a picture is only bytes.
        assert_eq!(
            settle("image/png", detect(b"<script>")),
            "application/octet-stream"
        );
        assert_eq!(settle("image/gif", detect(PNG)), "image/png");
        assert_eq!(settle("text/csv", detect(b"a,b")), "text/csv");
        assert_eq!(settle("text/csv", detect(PNG)), "text/csv");
        for broken in ["", "a", "a/b/c", "a/\r\nx", "/"] {
            assert_eq!(
                settle(broken, None),
                "application/octet-stream",
                "{broken:?}"
            );
        }
    }

    #[test]
    fn a_container_may_hold_either() {
        let mp4 = detect(b"\0\0\0\x18ftypisom");
        assert_eq!(settle("audio/mp4", mp4), "audio/mp4");
        assert_eq!(settle("video/mp4", mp4), "video/mp4");
        assert_eq!(
            settle("audio/webm", detect(b"\x1a\x45\xdf\xa3")),
            "audio/webm"
        );
        assert_eq!(
            settle("audio/mpeg", detect(b"\xff\xfb\x90\x00")),
            "audio/mpeg"
        );
    }

    #[test]
    fn nothing_that_can_run_a_script_is_shown() {
        for mime in ["image/svg+xml", "text/html", "application/pdf", "text/xml"] {
            assert!(!inline(mime), "{mime}");
        }
        for mime in ["image/png", "video/mp4", "audio/ogg"] {
            assert!(inline(mime), "{mime}");
        }
    }
}
