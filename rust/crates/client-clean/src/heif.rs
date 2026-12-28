//! HEIC and AVIF: a list of items, and a table that says where the data of each is. The
//! orientation is a property of the picture, so it stays without any notes.
use crate::{
    Why,
    boxes::{Part, hide, list, unname, within},
    edits::Edits,
    exif,
    gain::Gain,
    source::{Source, be16, be32, be64},
};
use std::ops::Range;

/// Pictures, and how one is put together from others. Every other item goes.
const PICTURES: [&[u8; 4]; 13] = [
    b"hvc1", b"hev1", b"lhv1", b"hvt1", b"av01", b"avc1", b"vvc1", b"j2k1", b"unci", b"grid",
    b"iden", b"iovl", b"tmap",
];
/// Names, words and times that a picture can have.
const PRIVATE: [&[u8; 4]; 5] = [b"udes", b"altt", b"crtt", b"mdft", b"uuid"];
/// Parts of items. The largest photos of phones have some hundred.
const MOST_PARTS: usize = 10_000;
/// Longer notes become zeros, without a look inside.
const MOST_NOTES: u64 = 1024 * 1024;
const NO_WORDS: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Picture,
    Exif,
    Words,
    Other,
}

struct Item {
    id: u32,
    role: Role,
}

/// Whether this box describes a picture, and isn't only the notes of a film.
pub async fn is_picture(source: &mut Source, meta: &Part) -> Result<bool, Why> {
    if meta.end - meta.body < 24 {
        return Ok(false);
    }
    let start: [u8; 24] = source.array(meta.body).await?;
    // The first box in it says so.
    Ok(&start[8..12] == b"hdlr" && &start[20..24] == b"pict")
}

pub async fn items(
    source: &mut Source,
    meta: &Part,
    data: &[Range<u64>],
    film: bool,
    edits: &mut Edits,
) -> Result<(), Why> {
    let (mut infos, mut places, mut own) = (None, None, None);
    for part in list(source, meta.body + 4..meta.end, edits).await? {
        match &part.kind {
            b"hdlr" => unname(&part, edits)?,
            b"pitm" | b"iref" | b"dinf" | b"grpl" | b"ipro" => {}
            b"iprp" => properties(source, &part, edits).await?,
            b"iinf" => infos = Some(part),
            b"iloc" => places = Some(part),
            b"idat" => own = Some(part.body..part.end),
            _ => hide(source, &part, edits).await?,
        }
    }
    let (Some(infos), Some(places)) = (infos, places) else {
        return Err(Why::Damaged);
    };
    let items = roles(source, &infos, edits).await?;
    let table = source.load(places.body..places.end).await?;
    let mut hidden: Vec<(Role, Vec<Range<u64>>)> = Vec::new();
    let mut kept = Vec::new();
    for (id, ranges) in locate(&table, data, own.as_ref())? {
        let role = items.iter().find(|item| item.id == id);
        match role.map_or(Role::Other, |item| item.role) {
            Role::Picture => kept.extend(ranges.into_iter().flatten()),
            // In another item, so nobody knows yet where.
            _ if ranges.iter().any(Option::is_none) => return Err(Why::Unsupported),
            role => hidden.push((role, ranges.into_iter().flatten().collect())),
        }
    }
    if kept.is_empty() {
        return Err(Why::Damaged);
    }

    for (role, ranges) in &hidden {
        told(source, *role, ranges).await?;
    }
    // Notes that say nothing are better than zeros: some programs complain about those.
    for (role, ranges) in &hidden {
        let [range] = &ranges[..] else {
            continue;
        };
        let apart = |other: &Range<u64>| range.end <= other.start || other.end <= range.start;
        if range.end - range.start > MOST_NOTES || !kept.iter().all(apart) {
            continue;
        }
        if let Some(text) = said_anew(source, *role, range).await? {
            edits.write(range.start, &text)?;
            kept.push(range.clone());
        }
    }
    kept.sort_by_key(|range| (range.start, range.end));
    if film {
        for range in hidden.iter().flat_map(|(_, ranges)| ranges) {
            zero_between(range, &kept, edits)?;
        }
    } else {
        // Whatever no picture is drawn from goes, also what an earlier program forgot.
        for range in data.iter().chain(&own) {
            zero_between(range, &kept, edits)?;
        }
    }
    Ok(())
}

/// Looks at an item that goes.
async fn told(source: &mut Source, role: Role, ranges: &[Range<u64>]) -> Result<(), Why> {
    for range in ranges {
        if source
            .is_blank(range.start, range.end - range.start)
            .await?
        {
            continue;
        }
        if role != Role::Exif {
            source.listen(range.clone()).await?;
            continue;
        }
        if range.end - range.start > MOST_NOTES || ranges.len() > 1 {
            source.tells.unsure();
            continue;
        }
        let bytes = source.load(range.clone()).await?;
        // First they say how much is before them.
        let start = be32(&bytes, 0).map_or(usize::MAX, |start| start as usize);
        let notes = bytes.get(start.saturating_add(4)..);
        source.tells.exif(notes.unwrap_or_default());
    }
    Ok(())
}

/// Makes zeros of a range, except where one of `kept` is.
fn zero_between(range: &Range<u64>, kept: &[Range<u64>], edits: &mut Edits) -> Result<(), Why> {
    let mut at = range.start;
    for keep in kept {
        if keep.start >= range.end {
            break;
        }
        if keep.end <= at {
            continue;
        }
        edits.zeros(at..keep.start)?;
        at = keep.end;
    }
    edits.zeros(at..range.end)
}

/// New notes of the same length.
async fn said_anew(
    source: &mut Source,
    role: Role,
    range: &Range<u64>,
) -> Result<Option<Vec<u8>>, Why> {
    let length = (range.end - range.start) as usize;
    let (mut text, filler) = match role {
        Role::Exif => {
            let mut notes = vec![0_u8; 4];
            notes.extend(exif::EMPTY);
            (notes, 0)
        }
        Role::Words => {
            let gain = Gain::read(&source.load(range.clone()).await?);
            let words = gain.write(None);
            let fits = !gain.is_empty() && words.len() <= length;
            (if fits { words } else { NO_WORDS.to_vec() }, b' ')
        }
        Role::Picture | Role::Other => return Ok(None),
    };
    if text.len() > length {
        return Ok(None);
    }
    text.resize(length, filler);
    Ok(Some(text))
}

async fn properties(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    for list_of in list(source, part.body..part.end, edits).await? {
        if &list_of.kind != b"ipco" {
            continue;
        }
        // Pictures name them by their number, so none may go away.
        for property in list(source, list_of.body..list_of.end, edits).await? {
            if PRIVATE.contains(&&property.kind) {
                // A name, a description or a time.
                source.tells.camera = true;
                hide(source, &property, edits).await?;
            }
        }
    }
    Ok(())
}

/// What each item is.
async fn roles(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<Vec<Item>, Why> {
    let short = source.byte(part.body).await? == 0;
    let first = part.body + if short { 6 } else { 8 };
    let mut all = Vec::new();
    for entry in list(source, first..part.end, edits).await? {
        if &entry.kind != b"infe" {
            hide(source, &entry, edits).await?;
            continue;
        }
        if all.len() >= MOST_PARTS {
            return Err(Why::TooLarge);
        }
        let bytes = source.read(entry.body, entry.end - entry.body).await?;
        let (id, kind) = match bytes.first() {
            Some(2) => (u32::from(be16(bytes, 4)?), 8),
            Some(3) => (be32(bytes, 4)?, 10),
            _ => return Err(Why::Unsupported),
        };
        let name = kind + 4;
        let role = match bytes.get(kind..name).ok_or(Why::Damaged)? {
            // It can have notes of its own inside.
            b"jpeg" => return Err(Why::Unsupported),
            b"Exif" => Role::Exif,
            b"mime" => {
                // They have no name, and then comes what they are written in.
                let words =
                    bytes.get(name) == Some(&0) && bytes.windows(7).any(|part| part == b"rdf+xml");
                if words { Role::Words } else { Role::Other }
            }
            other if PICTURES.iter().any(|name| other == *name) => Role::Picture,
            _ => Role::Other,
        };
        if role != Role::Words {
            edits.zeros(entry.body + name as u64..entry.end)?;
        }
        all.push(Item { id, role });
    }
    Ok(all)
}

/// Reads numbers of the lengths that a table gives.
struct Numbers<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Numbers<'_> {
    fn next(&mut self, length: u8) -> Result<u64, Why> {
        let number = match length {
            0 => 0,
            2 => u64::from(be16(self.bytes, self.at)?),
            4 => u64::from(be32(self.bytes, self.at)?),
            8 => be64(self.bytes, self.at)?,
            _ => return Err(Why::Damaged),
        };
        self.at += usize::from(length);
        Ok(number)
    }
}

type Located = (u32, Vec<Option<Range<u64>>>);

/// Where the parts of each item are. `None` for one that is inside of another item.
fn locate(
    table: &[u8],
    data: &[Range<u64>],
    own: Option<&Range<u64>>,
) -> Result<Vec<Located>, Why> {
    let version = *table.first().ok_or(Why::Damaged)?;
    let lengths = be16(table, 4)?;
    let length = |shift: u16| ((lengths >> shift) & 15) as u8;
    let id_length = if version < 2 { 2 } else { 4 };
    let mut numbers = Numbers {
        bytes: table,
        at: 6,
    };
    if version > 2 {
        return Err(Why::Unsupported);
    }
    let count = numbers.next(id_length)?;
    let (mut all, mut parts) = (Vec::new(), 0);
    for _ in 0..count {
        let id = numbers.next(id_length)? as u32;
        let method = if version > 0 {
            numbers.next(2)? & 15
        } else {
            0
        };
        if numbers.next(2)? != 0 {
            // In another file.
            return Err(Why::Unsupported);
        }
        let base = numbers.next(length(4))?;
        let extents = numbers.next(2)?;
        let mut ranges = Vec::new();
        for _ in 0..extents {
            parts += 1;
            if parts > MOST_PARTS {
                return Err(Why::TooLarge);
            }
            if version > 0 {
                numbers.next(length(0))?;
            }
            let offset = numbers.next(length(12))?;
            let size = numbers.next(length(8))?;
            if size == 0 {
                // All of the file, or nothing.
                return Err(Why::Unsupported);
            }
            let start = base.checked_add(offset).ok_or(Why::Damaged)?;
            let (start, inside) = match (method, own) {
                (0, _) => (start, data),
                (1, Some(own)) => {
                    let start = own.start.checked_add(start).ok_or(Why::Damaged)?;
                    (start, std::slice::from_ref(own))
                }
                (2, _) => {
                    ranges.push(None);
                    continue;
                }
                _ => return Err(Why::Damaged),
            };
            let end = start.checked_add(size).ok_or(Why::Damaged)?;
            if !within(inside, start, end) {
                return Err(Why::Damaged);
            }
            ranges.push(Some(start..end));
        }
        all.push((id, ranges));
        if all.len() > MOST_PARTS {
            return Err(Why::TooLarge);
        }
    }
    Ok(all)
}
