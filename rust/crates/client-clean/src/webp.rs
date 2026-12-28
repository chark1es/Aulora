//! WebP: chunks in a RIFF file, and in an animation once more in each frame.
use crate::{
    Why,
    edits::{Piece, push},
    exif,
    source::Source,
};
use std::ops::Range;

const DRAWN: [&[u8; 4]; 7] = [
    b"VP8X", b"VP8 ", b"VP8L", b"ALPH", b"ANIM", b"ANMF", b"ICCP",
];
const IN_A_FRAME: [&[u8; 4]; 3] = [b"VP8 ", b"VP8L", b"ALPH"];
/// Where a frame's own chunks begin.
const FRAME: u64 = 16;
/// What the first chunk says about the others.
const HAS_XMP: u8 = 0x04;
const HAS_EXIF: u8 = 0x08;
const MOST_NOTES: u64 = 256 * 1024;

struct Chunk {
    name: [u8; 4],
    /// From its name on.
    start: u64,
    body: Range<u64>,
    /// With the byte that makes its length even.
    end: u64,
}

/// The chunk that begins at `at`, inside of what ends at `limit`.
async fn chunk(source: &mut Source, at: u64, limit: u64) -> Result<Chunk, Why> {
    if limit.saturating_sub(at) < 8 {
        return Err(Why::Damaged);
    }
    let name = source.array(at).await?;
    let length = u64::from(u32::from_le_bytes(source.array(at + 4).await?));
    let body = at + 8..at + 8 + length;
    if body.end > limit {
        return Err(Why::Damaged);
    }
    // Some programs forget the last one.
    let end = (body.end + length % 2).min(limit);
    Ok(Chunk {
        name,
        start: at,
        body,
        end,
    })
}

fn head(name: &[u8; 4], length: u64) -> Result<Piece, Why> {
    let length = u32::try_from(length).map_err(|_| Why::TooLarge)?;
    let mut all = name.to_vec();
    all.extend(length.to_le_bytes());
    Ok(Piece::New(all))
}

/// A frame of an animation, without chunks that no picture needs.
async fn frame(source: &mut Source, outer: &Chunk) -> Result<Vec<Piece>, Why> {
    let mut at = outer.body.start + FRAME;
    if at > outer.body.end {
        return Err(Why::Damaged);
    }
    let mut inside = vec![Piece::Keep(outer.body.start..at)];
    while at < outer.body.end {
        let inner = chunk(source, at, outer.body.end).await?;
        if IN_A_FRAME.contains(&&inner.name) {
            push(&mut inside, Piece::Keep(inner.start..inner.end));
        } else if &inner.name == b"EXIF" {
            source.tells.unsure();
        } else {
            source.listen(inner.body.clone()).await?;
        }
        at = inner.end;
    }
    let length: u64 = inside.iter().map(Piece::size).sum();
    if length == outer.body.end - outer.body.start {
        return Ok(vec![Piece::Keep(outer.start..outer.end)]);
    }
    let mut all = vec![head(b"ANMF", length)?];
    all.append(&mut inside);
    all.push(Piece::Zeros(length % 2));
    Ok(all)
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let length = u64::from(u32::from_le_bytes(source.array(4).await?));
    let limit = 8 + length;
    if limit > source.size || length < 4 {
        return Err(Why::Damaged);
    }
    let (mut at, mut inside) = (12, Vec::new());
    // The flags of the first chunk, and which way up the picture was held.
    let (mut flags, mut way) = (None, None);
    let mut drawn = false;
    while at < limit {
        let next = chunk(source, at, limit).await?;
        at = next.end;
        if &next.name == b"EXIF" {
            let length = next.body.end - next.body.start;
            if length > MOST_NOTES {
                source.tells.unsure();
                continue;
            }
            let mut tells = source.tells;
            let notes = source.read(next.body.start, length).await?;
            tells.exif(notes);
            let turned = exif::turned(notes);
            source.tells = tells;
            if flags.is_some() && way.is_none() {
                way = turned;
                if let Some(way) = way {
                    let notes = exif::fresh(way);
                    push(&mut inside, head(b"EXIF", notes.len() as u64)?);
                    push(&mut inside, Piece::New(notes.to_vec()));
                }
            }
            continue;
        }
        if !DRAWN.contains(&&next.name) {
            source.listen(next.body).await?;
            continue;
        }
        drawn |= matches!(&next.name, b"VP8 " | b"VP8L" | b"ANMF");
        if &next.name == b"VP8X" {
            if next.start != 12 || next.body.end - next.body.start != 10 {
                return Err(Why::Damaged);
            }
            flags = Some(source.byte(next.body.start).await?);
        } else if &next.name == b"ANMF" {
            for piece in frame(source, &next).await? {
                push(&mut inside, piece);
            }
        } else {
            push(&mut inside, Piece::Keep(next.start..next.end));
        }
    }
    if !drawn {
        return Err(Why::Damaged);
    }
    let mut body = Vec::new();
    if let Some(flags) = flags {
        let kept = flags & !(HAS_XMP | HAS_EXIF);
        let flags = if way.is_some() { kept | HAS_EXIF } else { kept };
        push(&mut body, Piece::Keep(12..20));
        push(&mut body, Piece::New(vec![flags]));
        push(&mut body, Piece::Keep(21..30));
    }
    for piece in inside {
        push(&mut body, piece);
    }
    let size: u64 = body.iter().map(Piece::size).sum();
    let mut all = Vec::new();
    push(&mut all, head(b"RIFF", 4 + size)?);
    push(&mut all, Piece::Keep(8..12));
    for piece in body {
        push(&mut all, piece);
    }
    Ok(all)
}
