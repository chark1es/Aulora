//! WebM and Matroska: elements with a number, a length, and what they hold. Some name
//! places in the file, so nothing is ever moved: a private element becomes a `Void` one of
//! the same length, full of zeros.
use crate::{
    Why,
    edits::{Edits, Piece},
    source::Source,
};

pub const SIGNATURE: &[u8] = b"\x1a\x45\xdf\xa3";
const VOID: u8 = 0xec;

const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114d_9b74;
const INFO: u32 = 0x1549_a966;
const TRACKS: u32 = 0x1654_ae6b;
const CLUSTER: u32 = 0x1f43_b675;
const CUES: u32 = 0x1c53_bb6b;
const CHAPTERS: u32 = 0x1043_a770;
const ATTACHMENTS: u32 = 0x1941_a469;
const TAGS: u32 = 0x1254_c367;
/// What can follow a cluster that doesn't say where it ends.
const OUTER: [u32; 8] = [
    SEEK_HEAD,
    INFO,
    TRACKS,
    CLUSTER,
    CUES,
    CHAPTERS,
    ATTACHMENTS,
    TAGS,
];

// In the notes about the film: how long its moments are, how many there are, and which
// programs made it. A player may expect those two.
const SCALE: u32 = 0x002a_d7b1;
const DURATION: u32 = 0x4489;
const DATE: u32 = 0x4461;
const MUXER: u32 = 0x4d80;
const WRITER: u32 = 0x5741;

const TRACK: u32 = 0xae;
const TRACK_NAME: u32 = 0x536e;
const TRACK_KIND: u32 = 0x83;
/// A track for programs, not for people.
const DATA: u8 = 0x21;
const CHECKSUM: u32 = 0xbf;

const SIMPLE_BLOCK: u32 = 0xa3;
const BLOCK_GROUP: u32 = 0xa0;
/// In one list. Real ones have some ten.
const MOST: usize = 10_000;

struct Element {
    id: u32,
    start: u64,
    body: u64,
    end: u64,
    /// It was written before anybody knew its length. `end` is then as far as it can go.
    open: bool,
}

/// The element that begins at `at`, inside of what ends at `limit`.
async fn element(source: &mut Source, at: u64, limit: u64) -> Result<Element, Why> {
    let first = source.byte(at).await?;
    let width = u64::from(first.leading_zeros()) + 1;
    if width > 4 {
        return Err(Why::Damaged);
    }
    let mut id = 0_u32;
    for place in at..at + width {
        id = (id << 8) | u32::from(source.byte(place).await?);
    }
    let start = at;
    let at = at + width;
    let first = source.byte(at).await?;
    let width = u64::from(first.leading_zeros()) + 1;
    if width > 8 {
        return Err(Why::Damaged);
    }
    let mut length = u64::from(first) & ((1_u64 << (8 - width)) - 1);
    for place in at + 1..at + width {
        length = (length << 8) | u64::from(source.byte(place).await?);
    }
    let body = at + width;
    let open = length == (1_u64 << (7 * width)) - 1;
    if open && !matches!(id, SEGMENT | CLUSTER) {
        return Err(Why::Unsupported);
    }
    let mut end = if open { limit } else { body + length };
    // A film that was cut off can still be seen up to there.
    if matches!(id, SEGMENT | CLUSTER | SIMPLE_BLOCK | BLOCK_GROUP) {
        end = end.min(limit);
    }
    if body > limit || end > limit {
        return Err(Why::Damaged);
    }
    Ok(Element {
        id,
        start,
        body,
        end,
        open,
    })
}

fn blank(part: &Element, edits: &mut Edits) -> Result<(), Why> {
    // The shortest element has two bytes.
    let size = part.end - part.start;
    let mut head = vec![VOID];
    if size < 10 {
        head.push(0x80 | (size - 2) as u8);
    } else {
        head.extend(((1_u64 << 56) | (size - 9)).to_be_bytes());
    }
    let body = part.start + head.len() as u64;
    edits.write(part.start, &head)?;
    edits.zeros(body..part.end)
}

/// Makes it blank, and looks at what it told.
async fn hide(source: &mut Source, part: &Element, edits: &mut Edits) -> Result<(), Why> {
    source.listen(part.body..part.end).await?;
    blank(part, edits)
}

async fn list(source: &mut Source, outer: &Element) -> Result<Vec<Element>, Why> {
    let (mut all, mut at) = (Vec::new(), outer.body);
    while at < outer.end {
        if all.len() >= MOST {
            return Err(Why::TooLarge);
        }
        let next = element(source, at, outer.end).await?;
        at = next.end;
        all.push(next);
    }
    Ok(all)
}

async fn info(source: &mut Source, part: &Element, edits: &mut Edits) -> Result<(), Why> {
    for part in list(source, part).await? {
        match part.id {
            SCALE | DURATION => {}
            MUXER | WRITER => edits.zeros(part.body..part.end)?,
            _ => {
                if part.id == DATE {
                    source.tells.camera = true;
                }
                hide(source, &part, edits).await?;
            }
        }
    }
    Ok(())
}

async fn tracks(source: &mut Source, part: &Element, edits: &mut Edits) -> Result<(), Why> {
    for track in list(source, part).await? {
        if track.id != TRACK {
            hide(source, &track, edits).await?;
            continue;
        }
        for part in list(source, &track).await? {
            if matches!(part.id, TRACK_NAME | CHECKSUM) {
                hide(source, &part, edits).await?;
            } else if part.id == TRACK_KIND
                && part.end > part.body
                && source.byte(part.end - 1).await? == DATA
            {
                return Err(Why::Unsupported);
            }
        }
    }
    Ok(())
}

/// The end of a cluster that doesn't say so itself.
async fn cluster(source: &mut Source, mut at: u64, limit: u64) -> Result<u64, Why> {
    while at < limit {
        let next = element(source, at, limit).await?;
        if OUTER.contains(&next.id) {
            break;
        }
        at = next.end;
    }
    Ok(at)
}

/// Whether there is something to hear and nothing to see. The tracks stand before the first
/// picture.
pub async fn is_sound(source: &mut Source) -> Result<bool, Why> {
    let size = source.size;
    let header = element(source, 0, size).await?;
    let segment = element(source, header.end, size).await?;
    let mut at = segment.body;
    while at < segment.end {
        let next = element(source, at, segment.end).await?;
        at = next.end;
        if next.id != TRACKS {
            continue;
        }
        let mut sound = false;
        for track in list(source, &next).await? {
            for part in list(source, &track).await? {
                if part.id == TRACK_KIND && part.end > part.body {
                    match source.byte(part.end - 1).await? {
                        1 => return Ok(false),
                        2 => sound = true,
                        _ => {}
                    }
                }
            }
        }
        return Ok(sound);
    }
    Ok(false)
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let mut edits = Edits::default();
    let size = source.size;
    let header = element(source, 0, size).await?;
    let segment = element(source, header.end, size).await?;
    if segment.id != SEGMENT {
        return Err(Why::Damaged);
    }
    let (mut at, mut shown) = (segment.body, false);
    while at < segment.end {
        let next = element(source, at, segment.end).await?;
        at = next.end;
        match next.id {
            SEEK_HEAD | CUES | CHAPTERS => {}
            INFO => info(source, &next, &mut edits).await?,
            TRACKS => {
                shown = true;
                tracks(source, &next, &mut edits).await?;
            }
            CLUSTER if next.open => at = cluster(source, next.body, segment.end).await?,
            CLUSTER => {}
            _ => hide(source, &next, &mut edits).await?,
        }
    }
    if shown {
        edits.pieces(segment.end)
    } else {
        Err(Why::Damaged)
    }
}
