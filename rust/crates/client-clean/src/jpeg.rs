//! JPEG: a list of marked segments. Those that a picture is drawn from are kept, and
//! everything else goes, whatever it is called.
use crate::{
    Why,
    edits::{Piece, push},
    exif,
    gain::{self, Gain},
    source::Source,
};
use std::ops::Range;

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const PROFILE: &[u8] = b"ICC_PROFILE\0";
/// ISO 21496-1: a gain map in a few binary numbers.
const GAIN_NUMBERS: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";
/// Pictures behind the first one that are looked at, to find its gain map.
const MOST_BEHIND: usize = 8;

/// One picture, up to its own end.
#[derive(Default)]
struct Picture {
    jfif: Option<Vec<u8>>,
    way: Option<u8>,
    gain: Gain,
    /// Whether it has [`GAIN_NUMBERS`].
    numbers: bool,
    /// What it is drawn from, without the two bytes at its beginning.
    drawn: Vec<Piece>,
    end: u64,
}

/// The next marker, and the place behind it. Decoders jump over what isn't one, so that
/// goes too. `None` at the end of the file.
async fn marker(source: &mut Source, mut at: u64) -> Result<Option<(u8, u64)>, Why> {
    while at < source.size {
        let bytes = source.some(at).await?;
        let Some(skipped) = bytes.iter().position(|byte| *byte == 0xff) else {
            at += bytes.len() as u64;
            continue;
        };
        at += skipped as u64 + 1;
        if at >= source.size {
            break;
        }
        match source.byte(at).await? {
            // Any number of these can stand before a marker.
            0xff => {}
            0 => at += 1,
            code => return Ok(Some((code, at + 1))),
        }
    }
    Ok(None)
}

/// The end of the compressed data that begins here, without what fills up the space before
/// the next marker.
async fn compressed(source: &mut Source, mut at: u64) -> Result<u64, Why> {
    let mut filled = None;
    while at < source.size {
        let bytes = source.some(at).await?;
        let Some(before) = bytes.iter().position(|byte| *byte == 0xff) else {
            at += bytes.len() as u64;
            continue;
        };
        at += before as u64;
        let end = *filled.get_or_insert(at);
        if at + 1 >= source.size {
            return Ok(end);
        }
        match source.byte(at + 1).await? {
            0 | 0xd0..=0xd7 => {
                filled = None;
                at += 2;
            }
            0xff => at += 1,
            _ => return Ok(end),
        }
    }
    Ok(at)
}

/// Reads the picture that begins at `start`. One whose end is missing is still a picture:
/// browsers show it, and nothing unknown is in it.
async fn picture(source: &mut Source, start: u64) -> Result<Picture, Why> {
    let mut picture = Picture::default();
    let (mut framed, mut scanned) = (false, false);
    let mut at = start + 2;
    while let Some((code, body)) = marker(source, at).await? {
        match code {
            0xd9 => {
                push(&mut picture.drawn, Piece::Keep(body - 2..body));
                at = body;
                break;
            }
            // They belong into compressed data.
            0x01 | 0xd0..=0xd7 => {
                at = body;
                continue;
            }
            0x02..=0xbf | 0xc8 | 0xd8 => return Err(Why::Damaged),
            // JPEG-LS, whose compressed data ends in another way.
            0xf7 | 0xf8 => return Err(Why::Unsupported),
            _ => {}
        }
        let length = u16::from_be_bytes(source.array(body).await?);
        let end = body + u64::from(length);
        if length < 2 || end > source.size {
            // The rest of a picture that was cut off. What came before can be shown.
            if scanned && end > source.size {
                at = source.size;
                break;
            }
            return Err(Why::Damaged);
        }
        let whole = body - 2..end;
        at = end;
        match code {
            0xc0..=0xcf | 0xdb..=0xdf => {
                framed |= !matches!(code, 0xc4 | 0xcc | 0xdb..=0xdf);
                push(&mut picture.drawn, Piece::Keep(whole));
            }
            0xda => {
                scanned = true;
                at = compressed(source, end).await?;
                push(&mut picture.drawn, Piece::Keep(whole.start..at));
            }
            // What programs have added, and comments.
            0xe0..=0xef | 0xfe => note(source, &mut picture, code, whole).await?,
            _ => {}
        }
    }
    picture.end = at;
    if framed && scanned {
        Ok(picture)
    } else {
        Err(Why::Damaged)
    }
}

/// Takes what a picture needs out of a segment that a program has added.
async fn note(
    source: &mut Source,
    picture: &mut Picture,
    code: u8,
    whole: Range<u64>,
) -> Result<(), Why> {
    let mut tells = source.tells;
    let bytes = source.read(whole.start, whole.end - whole.start).await?;
    let body = &bytes[4..];
    match code {
        0xe1 if body.starts_with(EXIF) => tells.exif(body),
        0xe1 | 0xfe => tells.words(body),
        0xed => {
            tells.words(body);
            tells.agency(body);
        }
        // Frames of other programs, colours, and lists of the pictures behind this one.
        0xe0 | 0xe2 | 0xec | 0xee => {}
        // Some cameras have segments of their own. Others say there who made the picture.
        _ => {
            tells.words(body);
            tells.camera = true;
        }
    }
    let segment = |body: &[u8]| {
        let mut all = vec![0xff, code];
        all.extend((body.len() as u16 + 2).to_be_bytes());
        all.extend(body);
        all
    };
    match code {
        // How large a pixel is. The small picture that can follow goes.
        0xe0 if picture.jfif.is_none() && body.starts_with(b"JFIF\0") && body.len() >= 14 => {
            let mut short = body[..14].to_vec();
            short[12..].fill(0);
            picture.jfif = Some(segment(&short));
        }
        0xe1 if body.starts_with(EXIF) => {
            picture.way = picture.way.or_else(|| exif::turned(body));
        }
        0xe1 if body.starts_with(XMP) && picture.gain.is_empty() => {
            picture.gain = Gain::read(&body[XMP.len()..]);
        }
        0xe2 if body.starts_with(PROFILE) => push(&mut picture.drawn, Piece::Keep(whole)),
        0xe2 if body.starts_with(GAIN_NUMBERS) && body.len() <= 1024 => {
            picture.numbers = true;
            push(&mut picture.drawn, Piece::Keep(whole));
        }
        // Without it the colours can be taken for others.
        0xee if body.starts_with(b"Adobe") && body.len() >= 12 => {
            let kept = if body.len() == 12 {
                Piece::Keep(whole)
            } else {
                Piece::New(segment(&body[..12]))
            };
            push(&mut picture.drawn, kept);
        }
        _ => {}
    }
    source.tells = tells;
    Ok(())
}

/// The new beginning of a picture, up to the tables that name the one behind it.
fn beginning(picture: &Picture, map: Option<u64>) -> Vec<u8> {
    let mut all = vec![0xff, 0xd8];
    all.extend(picture.jfif.iter().flatten());
    if let Some(way) = picture.way {
        all.extend([0xff, 0xe1, 0, 34]);
        all.extend(EXIF);
        all.extend(exif::fresh(way));
    }
    if map.is_some() || !picture.gain.is_empty() {
        let text = picture.gain.write(map);
        all.extend([0xff, 0xe1]);
        // It is made of a few numbers, and always short.
        all.extend(((2 + XMP.len() + text.len()) as u16).to_be_bytes());
        all.extend(XMP);
        all.extend(text);
    }
    all
}

/// Looks for the gain map among the pictures behind the first one. Also returns where the
/// last one ends that could be read.
async fn behind(source: &mut Source, mut at: u64) -> Result<(Option<Picture>, u64), Why> {
    for _ in 0..MOST_BEHIND {
        // Some cameras fill up with zeros in between.
        while at < source.size {
            let some = source.some(at).await?;
            let blank = some.iter().take_while(|byte| **byte == 0).count();
            let length = some.len();
            at += blank as u64;
            if blank < length {
                break;
            }
        }
        if source.size.saturating_sub(at) < 3 || source.array::<3>(at).await? != [0xff, 0xd8, 0xff]
        {
            break;
        }
        match picture(source, at).await {
            Ok(found) if found.gain.is_map() || found.numbers => {
                let end = found.end;
                return Ok((Some(found), end));
            }
            Ok(found) => at = found.end,
            Err(Why::Unread) => return Err(Why::Unread),
            // It goes like everything else behind the picture.
            Err(_) => {
                source.tells.unsure();
                break;
            }
        }
    }
    Ok((None, at))
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let mut first = picture(source, 0).await?;
    let drawn = |picture: &Picture| picture.drawn.iter().map(Piece::size).sum::<u64>();
    let mut all = Vec::new();
    let (map, end) = behind(source, first.end).await?;
    let rest = source.size.saturating_sub(end);
    if !source.is_blank(end, rest).await? {
        // Phones put a film there, or notes of their own.
        source.tells.camera = true;
        source.listen(end..end + rest).await?;
    }
    let sized = map.map(|map| {
        let head = beginning(&map, None);
        let size = head.len() as u64 + drawn(&map);
        (map, head, size)
    });
    // One that is too large for the tables goes.
    if let Some((map, head, size)) = sized
        && let Ok(second_size) = u32::try_from(size)
    {
        let start = beginning(&first, Some(size));
        let tables = start.len() + gain::INDEX.start + 4;
        let index_size = 4 + gain::INDEX.end;
        let first_size = (start.len() + index_size) as u64 + drawn(&first);
        if let Ok(first_size) = u32::try_from(first_size) {
            push(&mut all, Piece::New(start));
            let mut index = vec![0xff, 0xe2, 0, gain::INDEX.end as u8 + 2];
            index.extend(gain::index(
                first_size,
                second_size,
                first_size - tables as u32,
            ));
            push(&mut all, Piece::New(index));
            all.append(&mut first.drawn);
            push(&mut all, Piece::New(head));
            all.extend(map.drawn);
            return Ok(all);
        }
    }
    // Without a map behind it these numbers belong to nothing.
    first.gain = Gain::default();
    push(&mut all, Piece::New(beginning(&first, None)));
    all.append(&mut first.drawn);
    Ok(all)
}
