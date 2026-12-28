//! PNG: a list of chunks, each with a checksum.
use crate::{
    Why,
    edits::{Piece, push},
    exif,
    source::Source,
};
use std::ops::Range;

pub const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What a picture or an animation is drawn from. Everything else goes.
const DRAWN: [&[u8; 4]; 21] = [
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sRGB", b"sBIT",
    b"cICP", b"mDCV", b"cLLI", b"bKGD", b"pHYs", b"hIST", b"sPLT", b"acTL", b"fcTL", b"fdAT",
    b"mDCv",
];
/// Notes are a few kilobytes. In longer ones the orientation isn't looked for.
const MOST_NOTES: u64 = 256 * 1024;

fn checksum(parts: [&[u8]; 2]) -> u32 {
    let mut sum = u32::MAX;
    for byte in parts.into_iter().flatten() {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
        }
    }
    !sum
}

fn chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut all = (body.len() as u32).to_be_bytes().to_vec();
    all.extend(name);
    all.extend(body);
    all.extend(checksum([name, body]).to_be_bytes());
    all
}

/// Looks at a chunk that goes.
async fn told(source: &mut Source, name: &[u8; 4], body: Range<u64>) -> Result<(), Why> {
    source.listen(body.clone()).await?;
    let start = source
        .read(body.start, (body.end - body.start).min(80))
        .await?;
    // Packed. Some programs put all notes of a camera there, under a name of their own.
    let packed = name == b"zTXt" && start.starts_with(b"Raw profile")
        || name == b"iTXt" && start.starts_with(b"XML:com.adobe.xmp\0\x01");
    if packed || name == b"eXIf" {
        source.tells.unsure();
    }
    // Who made it with what, signed.
    source.tells.camera |= name == b"caBX";
    Ok(())
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let mut at = SIGNATURE.len() as u64;
    let mut all = vec![Piece::Keep(0..at)];
    let mut turned = false;
    loop {
        // A file without its end is damaged, and `read` says so.
        let length = u64::from(u32::from_be_bytes(source.array(at).await?));
        let name: [u8; 4] = source.array(at + 4).await?;
        let end = at + 12 + length;
        if end > source.size || (at == 8) != (&name == b"IHDR") {
            return Err(Why::Damaged);
        }
        if DRAWN.contains(&&name) {
            push(&mut all, Piece::Keep(at..end));
        } else if &name == b"eXIf" && length <= MOST_NOTES {
            let mut tells = source.tells;
            let notes = source.read(at + 8, length).await?;
            tells.exif(notes);
            if let Some(way) = exif::turned(notes).filter(|_| !turned) {
                turned = true;
                push(&mut all, Piece::New(chunk(b"eXIf", &exif::fresh(way))));
            }
            source.tells = tells;
        } else if name[0].is_ascii_uppercase() {
            // Its own name says that nobody can draw the picture without it.
            return Err(Why::Unsupported);
        } else if &name != b"tIME" {
            // That is only when a program saved it last.
            told(source, &name, at + 8..end - 4).await?;
        }
        if &name == b"IEND" {
            source.listen(end..source.size).await?;
            return Ok(all);
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_that_of_every_png() {
        assert_eq!(chunk(b"IEND", b""), b"\0\0\0\0IEND\xae\x42\x60\x82");
    }
}
