//! What the first bytes of a file say it is.

/// The type that a browser may show or play inside a page, if the bytes are one, or a PDF.
/// Nothing here can run a script: an SVG or HTML file is never among them.
pub fn detect(head: &[u8]) -> Option<&'static str> {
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

/// A frame header: eleven bits set, layer 3, and neither a bad rate nor frequency. Three bytes of
/// anything can look like that, so it only counts if something else says too that it is a sound.
pub(crate) fn mp3(head: &[u8]) -> bool {
    matches!(head, [0xff, b, c, ..] if b & 0xe6 == 0xe2 && c >> 4 != 15 && c & 0x0c != 0x0c)
}
