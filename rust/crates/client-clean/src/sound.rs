//! MP3, WAV, FLAC and Ogg. What a piece is called and who plays it is there for people, so
//! only a place goes, and only out of a field that is certainly one. Nothing is moved.
use crate::{
    Why,
    edits::{Edits, Piece},
    source::Source,
};
use std::ops::Range;

/// What the name of such a field has in it.
const PLACES: [&[u8]; 6] = [
    b"gps",
    b"latitude",
    b"longitude",
    b"iso6709",
    b"geolocation",
    b"geo_location",
];
/// Of an Ogg file, until its notes are over. They can have a picture in them.
const MOST_PAGES: usize = 100_000;
const MOST_NOTES: usize = 16 * 1024 * 1024;
/// A packet in an Ogg file lies there in pieces of this length. Only the last is shorter.
const LACE: usize = 255;

pub fn is_tagged(start: &[u8]) -> bool {
    let wave = matches!(start.get(..4), Some(b"RIFF" | b"RF64"))
        && matches!(start.get(8..12), Some(b"WAVE"));
    wave || matches!(start.get(..4), Some(b"fLaC" | b"OggS")) || start.starts_with(b"ID3")
}

fn names_place(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    let has = |word: &[u8]| name.windows(word.len()).any(|part| part == word);
    name == b"location" || name.starts_with(b"location_") || PLACES.iter().any(|word| has(word))
}

fn spaces(range: Range<u64>, edits: &mut Edits) -> Result<(), Why> {
    let length = (range.end - range.start) as usize;
    edits.write(range.start, &vec![b' '; length])
}

/// The notes of an MP3, which can lie in a WAV too.
async fn id3(source: &mut Source, start: u64, limit: u64, edits: &mut Edits) -> Result<(), Why> {
    let [b'I', b'D', b'3', version, _, flags, size @ ..] = source.array::<10>(start).await? else {
        return Ok(());
    };
    let short = |bytes: [u8; 4]| {
        let bits = bytes.iter().map(|byte| u64::from(byte & 0x7f));
        bits.fold(0_u64, |all, seven| (all << 7) | seven)
    };
    let newest = version == 4;
    // Old notes in which bytes were added all over. Nobody writes those any more.
    if !newest && (version != 3 || flags & 0x80 != 0) {
        return Ok(());
    }
    let end = start + 10 + short(size);
    if end > limit {
        return Err(Why::Damaged);
    }
    let long = |bytes: [u8; 4]| u64::from(u32::from_be_bytes(bytes));
    let mut at = start + 10;
    if flags & 0x40 != 0 {
        let size = source.array(at).await?;
        at += if newest { short(size) } else { 4 + long(size) };
    }
    while at + 10 <= end {
        let head: [u8; 10] = source.array(at).await?;
        if head[0] == 0 {
            break;
        }
        let size = [head[4], head[5], head[6], head[7]];
        let length = if newest { short(size) } else { long(size) };
        let (body, next) = (at + 10, at + 10 + length);
        if next > end {
            return Err(Why::Damaged);
        }
        // A field that a program has named itself, and that isn't packed.
        if head.starts_with(b"TXXX") && head[9] == 0 {
            let text = source.read(body, length.min(256)).await?;
            if let Some(value) = described(text) {
                edits.zeros(body + value..next)?;
            }
        }
        at = next;
    }
    Ok(())
}

/// Where the value of such a field begins, if its name is that of a place.
fn described(text: &[u8]) -> Option<u64> {
    let (coding, text) = text.split_first()?;
    let width = if matches!(coding, 1 | 2) { 2 } else { 1 };
    let mut letters = text.chunks_exact(width);
    let length = letters.position(|letter| letter.iter().all(|byte| *byte == 0))? * width;
    let name = text[..length].iter().copied();
    let name: Vec<u8> = name.filter(|b| b.is_ascii() && *b != 0).collect();
    names_place(&name).then_some((1 + length + width) as u64)
}

/// In the notes that FLAC and Ogg share: where the value of each field with a place is.
fn comments(text: &[u8]) -> Result<Vec<Range<usize>>, Why> {
    let number = |at: usize| -> Result<usize, Why> {
        let four = text.get(at..at.saturating_add(4)).ok_or(Why::Damaged)?;
        Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
    };
    // First comes the name of a program.
    let mut at = number(0)?.saturating_add(4);
    let count = number(at)?;
    at += 4;
    let mut all = Vec::new();
    for _ in 0..count {
        let end = at.saturating_add(4).saturating_add(number(at)?);
        let field = text.get(at + 4..end).ok_or(Why::Damaged)?;
        if let Some(name) = field.iter().position(|byte| *byte == b'=')
            && names_place(&field[..name])
        {
            all.push(at + 4 + name + 1..end);
        }
        at = end;
    }
    Ok(all)
}

async fn flac(source: &mut Source, edits: &mut Edits) -> Result<(), Why> {
    let mut at = 4;
    loop {
        let [kind, size @ ..] = source.array::<4>(at).await?;
        let body = at + 4;
        let end = body + u64::from(u32::from_be_bytes([0, size[0], size[1], size[2]]));
        if end > source.size {
            return Err(Why::Damaged);
        }
        if kind & 0x7f == 4 {
            let text = source.load(body..end).await?;
            for value in comments(&text)? {
                spaces(body + value.start as u64..body + value.end as u64, edits)?;
            }
        }
        if kind & 0x80 != 0 {
            return Ok(());
        }
        at = end;
    }
}

async fn wave(source: &mut Source, edits: &mut Edits) -> Result<(), Why> {
    let mut at = 12;
    while at + 8 <= source.size {
        let name: [u8; 4] = source.array(at).await?;
        let length = u64::from(u32::from_le_bytes(source.array(at + 4).await?));
        let (body, end) = (at + 8, at + 8 + length);
        if end > source.size {
            break;
        }
        match &name {
            // What recorders for films write.
            b"iXML" => {
                let text = source.load(body..end).await?;
                for value in elements(&text) {
                    spaces(body + value.start as u64..body + value.end as u64, edits)?;
                }
            }
            b"id3 " | b"ID3 " if length >= 10 => id3(source, body, end, edits).await?,
            _ => {}
        }
        at = end + length % 2;
    }
    Ok(())
}

/// Where the text of each XML element with a place is.
fn elements(text: &[u8]) -> Vec<Range<usize>> {
    let find = |byte: u8, from: usize| {
        let place = text[from..].iter().position(|one| *one == byte);
        place.map(|place| from + place)
    };
    let (mut all, mut at) = (Vec::new(), 0);
    while let Some(open) = find(b'<', at)
        && let Some(close) = find(b'>', open)
    {
        at = find(b'<', close).unwrap_or(text.len());
        if names_place(&text[open + 1..close]) {
            all.push(close + 1..at);
        }
    }
    all
}

/// Each page of an Ogg file has one, over itself without these four bytes.
fn checksum(page: &[u8]) -> u32 {
    let mut sum = 0_u32;
    for byte in page {
        sum ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            sum = (sum << 1) ^ (0x04c1_1db7 & (sum >> 31).wrapping_neg());
        }
    }
    sum
}

/// The notes are the second packet of the first stream.
async fn ogg(source: &mut Source, edits: &mut Edits) -> Result<(), Why> {
    let (mut notes, mut laces) = (Vec::new(), Vec::new());
    let (mut pages, mut stream, mut packets) = (Vec::new(), None, 0);
    let mut at = 0;
    while packets < 2 {
        let head: [u8; 27] = source.array(at).await?;
        if !head.starts_with(b"OggS") {
            return Err(Why::Damaged);
        }
        let mut from = at + 27 + u64::from(head[26]);
        let sizes = source.read(at + 27, u64::from(head[26])).await?.to_vec();
        let end = from + sizes.iter().map(|size| u64::from(*size)).sum::<u64>();
        if end > source.size {
            return Err(Why::Damaged);
        }
        let name = [head[14], head[15], head[16], head[17]];
        if *stream.get_or_insert(name) == name {
            if pages.len() >= MOST_PAGES || notes.len() >= MOST_NOTES {
                return Err(Why::TooLarge);
            }
            pages.push(at..end);
            for size in sizes {
                if packets == 1 {
                    laces.push(from);
                    notes.extend_from_slice(source.read(from, u64::from(size)).await?);
                }
                from += u64::from(size);
                packets += usize::from(usize::from(size) < LACE);
            }
        }
        at = end;
    }
    let start = if notes.starts_with(b"\x03vorbis") || notes.starts_with(b"\x81theora") {
        7
    } else if notes.starts_with(b"OpusTags") {
        8
    } else {
        return Ok(());
    };
    let mut hidden: Vec<Range<u64>> = Vec::new();
    for value in comments(&notes[start..])? {
        let (mut from, to) = (start + value.start, start + value.end);
        while from < to {
            let next = to.min((from / LACE + 1) * LACE);
            let place = laces[from / LACE] + (from % LACE) as u64;
            hidden.push(place..place + (next - from) as u64);
            from = next;
        }
    }
    for page in pages {
        let first = hidden.partition_point(|part| part.start < page.start);
        let inside = hidden[first..].iter();
        let inside = inside.take_while(|part| part.start < page.end);
        let inside: Vec<_> = inside.cloned().collect();
        if inside.is_empty() {
            continue;
        }
        let mut bytes = source.load(page.clone()).await?;
        bytes[22..26].fill(0);
        for part in inside {
            let from = (part.start - page.start) as usize;
            let to = (part.end - page.start) as usize;
            bytes[from..to].fill(b' ');
            spaces(part, edits)?;
        }
        edits.write(page.start + 22, &checksum(&bytes).to_le_bytes())?;
    }
    Ok(())
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let mut edits = Edits::default();
    let size = source.size;
    let start: [u8; 4] = source.array(0).await?;
    match &start {
        b"fLaC" => flac(source, &mut edits).await?,
        b"OggS" => ogg(source, &mut edits).await?,
        b"RIFF" | b"RF64" => wave(source, &mut edits).await?,
        _ => id3(source, 0, size, &mut edits).await?,
    }
    // Nothing but places is ever taken out here.
    source.tells.place = true;
    edits.pieces(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_that_of_every_ogg() {
        assert_eq!(checksum(b"123456789"), 0x89a1_897f);
    }

    #[test]
    fn only_a_place_is_taken_for_one() {
        for name in [
            &b"LOCATION"[..],
            b"Location_GPS",
            b"com.apple.quicktime.location.ISO6709",
            b"GPSLatitude",
        ] {
            assert!(names_place(name));
        }
        for name in [&b"TITLE"[..], b"ALLOCATION", b"RELEASECOUNTRY", b""] {
            assert!(!names_place(name));
        }
    }
}
