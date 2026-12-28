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
        (at(0, b"RIFF") && at(8, b"WAVE"), "audio/wav"),
        (at(0, b"OggS"), "audio/ogg"),
        (at(0, b"fLaC"), "audio/flac"),
        (at(0, b"ID3") || mp3(head), "audio/mpeg"),
        (at(0, b"\x1a\x45\xdf\xa3"), "video/webm"),
        (at(0, b"%PDF-"), "application/pdf"),
    ];
    let found = found.into_iter().find_map(|(is, mime)| is.then_some(mime));
    found.or_else(|| boxed(head))
}

/// The family of MP4 says in its first box what it is: one main brand, and others that
/// it can be read as.
fn boxed(head: &[u8]) -> Option<&'static str> {
    if head.get(4..8)? != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes(head.get(..4)?.try_into().ok()?);
    let end = head.len().min(usize::try_from(size).ok()?);
    let main = head.get(8..12)?;
    let mut others = head.get(16..end).unwrap_or_default().chunks(4);
    let avif = |brand: &[u8]| brand == b"avif" || brand == b"avis";
    Some(if avif(main) || others.any(avif) {
        "image/avif"
    } else {
        match main {
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => "image/heic",
            b"M4A " | b"M4B " => "audio/mp4",
            b"qt  " => "video/quicktime",
            _ => "video/mp4",
        }
    })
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
                | ("audio/webm", "video/webm")
                | ("audio/mp4" | "audio/x-m4a" | "video/quicktime", "video/mp4")
                | ("audio/x-wav" | "audio/wave", "audio/wav")
                | ("audio/mp3", "audio/mpeg")
        )
}

const UNKNOWN: &str = "application/octet-stream";

/// What the uploader says a file is, in one form. Nothing has been judged yet.
pub(super) fn declared(mime: &str) -> String {
    let mime = mime.split(';').next().unwrap_or_default();
    let mime = mime.trim().to_ascii_lowercase();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/.+-_".contains(&b);
    let valid = mime.split('/').filter(|part| !part.is_empty()).count() == 2
        && mime.len() <= 127
        && mime.bytes().all(plain);
    if valid { mime } else { UNKNOWN.into() }
}

/// What to say a file is, once its first bytes are here: what was declared, unless that
/// is a type that is shown and the bytes are something else.
pub(super) fn settle(mime: &str, detected: Option<&str>) -> String {
    let mime = declared(mime);
    let kind = |mime: &str| mime.split('/').next().map(str::to_owned);
    match detected {
        Some(found) if alike(&mime, found) => mime,
        // It was claimed to be another shown type, or another name of this one.
        Some(found) if mime == UNKNOWN || inline(&mime) || kind(&mime) == kind(found) => {
            found.into()
        }
        None if inline(&mime) => UNKNOWN.into(),
        // It is only ever saved, never shown by itself, so its name does no harm.
        _ => mime,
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

/// A picture that every browser shows.
pub(super) fn picture(mime: &str) -> bool {
    mime.starts_with("image/") && inline(mime)
}

#[cfg(test)]
pub(crate) mod tests {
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

    /// The first bytes of tiny files. A browser made the PNG, JPEG, WebP, WebM and MP4
    /// ones, and Python the WAV one. The others are written as their formats say.
    pub(crate) const HEADS: &[(&str, &[u8])] = &[
        (
            "image/png",
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x02\x08\x06\0\0\0\x72\xb6\x0d\x24",
        ),
        (
            "image/jpeg",
            b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xff\xe2\x01\xd8ICC_PROFILE\0",
        ),
        (
            "image/gif",
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;",
        ),
        (
            "image/webp",
            b"RIFF\x1a\x02\0\0WEBPVP8X\x0a\0\0\0\x20\0\0\0\x01\0\0\x01\0\0ICCP",
        ),
        (
            "image/avif",
            b"\0\0\0\x20ftypavif\0\0\0\0avifmif1miafMA1B",
        ),
        // The general image format, with AV1 in it.
        ("image/avif", b"\0\0\0\x1cftypmif1\0\0\0\0mif1avifmiaf"),
        (
            "audio/wav",
            b"RIFF\x34\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data",
        ),
        (
            "audio/ogg",
            b"OggS\0\x02\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\x01\x13OpusHead\x01\x01",
        ),
        (
            "audio/flac",
            b"fLaC\0\0\0\x22\x10\0\x10\0\0\0\0\0\0\0\x0a\xc4\x40\xf0\0\0\0\0",
        ),
        ("audio/mpeg", b"ID3\x04\0\0\0\0\0\x23TSSE"),
        // Without a tag, it starts with a frame.
        ("audio/mpeg", b"\xff\xfb\x90\x64\0\0\0\0"),
        ("audio/mp4", b"\0\0\0\x1cftypM4A \0\0\x02\0M4A isomiso2"),
        (
            "audio/mp4",
            b"\0\0\0\x24ftypisom\0\0\x02\0isomiso6iso2vp09mp41\0\0\x02\x5dmoov",
        ),
        (
            "audio/webm",
            b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\xf7\x81\x01\x42\xf2\x81\x04\x42\xf3\x81\x08\x42\x82\x84webm",
        ),
        (
            "video/webm",
            b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\xf7\x81\x01\x42\xf2\x81\x04\x42\xf3\x81\x08\x42\x82\x84webm",
        ),
        (
            "video/mp4",
            b"\0\0\0\x24ftypisom\0\0\x02\0isomiso6iso2vp09mp41\0\0\x02\xb7moov",
        ),
        ("video/quicktime", b"\0\0\0\x14ftypqt  \0\0\x02\0qt  "),
    ];

    #[test]
    fn every_shown_type_is_known_by_its_first_bytes() {
        for (mime, head) in HEADS {
            let found = detect(head).unwrap_or_else(|| panic!("{mime} isn't known"));
            assert_eq!(settle(mime, Some(found)), *mime);
            // In the two steps of an upload.
            assert_eq!(settle(&declared(mime), Some(found)), *mime);
            assert!(inline(mime) && inline(found), "{mime} as {found}");
            assert_eq!(settle("", Some(found)), found, "it said nothing");
            assert_eq!(settle(mime, None), UNKNOWN, "{mime} without the bytes");
        }
        assert_eq!(settle("image/jpg", Some("image/jpeg")), "image/jpeg");
    }

    #[test]
    fn a_picture_that_browsers_do_not_show_keeps_its_name() {
        let heic = detect(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic");
        assert_eq!(settle("image/heic", heic), "image/heic");
        assert_eq!(settle("image/bmp", detect(b"BM....")), "image/bmp");
        assert!(!inline("image/heic") && !inline("image/bmp"));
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
