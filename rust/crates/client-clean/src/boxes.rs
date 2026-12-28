//! What HEIC, AVIF, MP4 and MOV have in common: boxes with a length and a name, some of
//! them with boxes inside.
//!
//! Their tables say where in the file the pictures and sounds are. So nothing is ever
//! moved: a private box becomes a `free` one of the same length, and full of zeros.
use crate::{
    Kind, Why,
    edits::{Edits, Piece},
    film, heif,
    source::Source,
};
use std::ops::Range;

/// A film of ten hours in pieces of a second has fewer.
const MOST_BOXES: usize = 200_000;

#[derive(Clone, Debug)]
pub struct Part {
    pub kind: [u8; 4],
    pub start: u64,
    /// Behind its length and name.
    pub body: u64,
    pub end: u64,
}

pub async fn recognise(source: &mut Source, start: &[u8]) -> Result<Option<Kind>, Why> {
    const PICTURES: [&[u8; 4]; 11] = [
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"mif2", b"msf1", b"avif",
        b"avis",
    ];
    const SOUNDS: [&[u8; 4]; 5] = [b"M4A ", b"M4B ", b"M4P ", b"F4A ", b"F4B "];
    const FIRST: [&[u8]; 6] = [b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot"];
    if start.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
        || start.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n")
    {
        return Ok(Some(Kind::Rare));
    }
    let Some(kind) = start.get(4..8) else {
        return Ok(None);
    };
    if kind != b"ftyp" {
        // Films of old cameras begin without a word about themselves.
        let first = FIRST.contains(&kind) && part(source, 0, source.size).await.is_ok();
        return Ok(first.then_some(Kind::Film));
    }
    let length = u64::from(u32::from_be_bytes(source.array(0).await?));
    let brands = length.min(source.size).min(1024);
    let brands = source.read(0, brands).await?;
    let Some(main) = brands.get(8..12) else {
        // Nobody writes it like this, and a player may still show it.
        return Ok(Some(Kind::Film));
    };
    if main == b"crx " {
        return Ok(Some(Kind::Raw));
    }
    if SOUNDS.iter().any(|sound| main == *sound) {
        return Ok(Some(Kind::Sound));
    }
    let (others, _) = brands.get(16..).unwrap_or_default().as_chunks::<4>();
    let picture = PICTURES
        .iter()
        .any(|name| main == *name || others.contains(*name));
    Ok(Some(if picture { Kind::Heif } else { Kind::Film }))
}

/// The box that begins at `at`, inside of what ends at `limit`. `None` if there is only a
/// rest that is too short for one.
pub async fn part(source: &mut Source, at: u64, limit: u64) -> Result<Option<Part>, Why> {
    if limit.saturating_sub(at) < 8 {
        return Ok(None);
    }
    let length = u64::from(u32::from_be_bytes(source.array(at).await?));
    let kind = source.array(at + 4).await?;
    let (body, end) = match length {
        0 => (at + 8, limit),
        1 => {
            let length = u64::from_be_bytes(source.array(at + 8).await?);
            (at + 16, at.checked_add(length).ok_or(Why::Damaged)?)
        }
        _ => (at + 8, at + length),
    };
    if end < body || end > limit {
        return Err(Why::Damaged);
    }
    Ok(Some(Part {
        kind,
        start: at,
        body,
        end,
    }))
}

/// Every box in this range. What is left behind the last one belongs to nothing.
pub async fn list(
    source: &mut Source,
    range: Range<u64>,
    edits: &mut Edits,
) -> Result<Vec<Part>, Why> {
    let (mut all, mut at) = (Vec::new(), range.start);
    while let Some(next) = part(source, at, range.end).await? {
        // Inside of a box no length means that the list ends here.
        if source.array::<4>(at).await? == [0; 4] {
            break;
        }
        if all.len() >= MOST_BOXES {
            return Err(Why::TooLarge);
        }
        at = next.end;
        all.push(next);
    }
    edits.zeros(at..range.end)?;
    Ok(all)
}

/// Whether one of these ranges, which stand in the order of the file, has all of this.
pub fn within(all: &[Range<u64>], start: u64, end: u64) -> bool {
    let place = all.partition_point(|one| one.end <= start);
    all.get(place)
        .is_some_and(|one| one.start <= start && end <= one.end)
}

/// Makes it blank, and looks at what it told.
pub async fn hide(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    // With its name, because that can already say what is in it.
    if !source.is_blank(part.body, part.end - part.body).await? {
        source.listen(part.start..part.end).await?;
    }
    blank(part, edits)
}

pub fn blank(part: &Part, edits: &mut Edits) -> Result<(), Why> {
    edits.write(part.start + 4, b"free")?;
    edits.zeros(part.body..part.end)
}

/// The name that a program gave to the kind of a track. Cameras write their own there.
pub fn unname(handler: &Part, edits: &mut Edits) -> Result<(), Why> {
    edits.zeros(handler.body + 24..handler.end)
}

/// The boxes of the file itself, and where they end.
async fn outermost(source: &mut Source) -> Result<(Vec<Part>, u64), Why> {
    let (mut all, mut at): (Vec<Part>, u64) = (Vec::new(), 0);
    while at < source.size {
        match part(source, at, source.size).await {
            Ok(Some(next)) => {
                if all.len() >= MOST_BOXES {
                    return Err(Why::TooLarge);
                }
                at = next.end;
                all.push(next);
            }
            Err(why) if why != Why::Damaged => return Err(why),
            // Some phones write notes of their own behind the last box. They go, unless it
            // is the film itself that was cut off.
            _ => {
                let known = |part: &Part| matches!(&part.kind, b"moov" | b"meta");
                let film = source.size - at >= 8
                    && matches!(
                        &source.array::<4>(at + 4).await?,
                        b"mdat" | b"moov" | b"moof"
                    );
                if film || !all.iter().any(known) {
                    return Err(Why::Damaged);
                }
                break;
            }
        }
    }
    Ok((all, at))
}

/// Whether this is a voice or a piece of music, although its name says that it is a film.
pub async fn is_sound(source: &mut Source) -> Result<bool, Why> {
    let (mut at, size) = (0, source.size);
    for _ in 0..MOST_BOXES {
        let Some(next) = part(source, at, size).await? else {
            break;
        };
        if &next.kind == b"moov" {
            return film::is_sound(source, &next).await;
        }
        at = next.end;
    }
    Ok(false)
}

pub async fn pieces(source: &mut Source, sound: bool) -> Result<Vec<Piece>, Why> {
    let mut edits = Edits::default();
    let (parts, end) = outermost(source).await?;
    let data: Vec<Range<u64>> = parts
        .iter()
        .filter(|part| &part.kind == b"mdat")
        .map(|part| part.body..part.end)
        .collect();
    let film = parts.iter().any(|part| &part.kind == b"moov");
    let fragments = parts.iter().any(|part| &part.kind == b"moof");
    let mut shown = film;
    for part in &parts {
        let picture = &part.kind == b"meta" && heif::is_picture(source, part).await?;
        match &part.kind {
            b"ftyp" | b"styp" | b"pdin" | b"sidx" | b"ssix" | b"mdat" | b"mfra" | b"wide" => {}
            b"moov" => {
                let about = film::About {
                    data: &data,
                    fragments,
                    sound,
                };
                film::movie(source, part, &about, &mut edits).await?;
            }
            b"moof" => film::fragment(source, part, &mut edits).await?,
            b"meta" if picture => {
                shown = true;
                heif::items(source, part, &data, film, &mut edits).await?;
            }
            // Media data that is found in another way.
            b"imda" => return Err(Why::Unsupported),
            _ => hide(source, part, &mut edits).await?,
        }
    }
    if !shown {
        return Err(Why::Damaged);
    }
    if end < source.size {
        // Some phones write there when it was, and with what.
        source.tells.camera = true;
        source.listen(end..source.size).await?;
    }
    edits.pieces(end)
}
