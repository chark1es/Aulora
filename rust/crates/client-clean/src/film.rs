//! MP4, MOV, M4V and 3GP. A place can be in the notes of the film or of a track, and in a
//! track of its own that says for each moment where the camera was.
use crate::{
    Why,
    boxes::{Part, blank, list, unname, within},
    edits::Edits,
    source::{Source, be32, be64},
};
use std::ops::Range;

/// Tracks of pictures, of sound, and of words for people. Any other kind holds data of the
/// camera, such as its place and movement.
const FOR_PEOPLE: [&[u8; 4]; 11] = [
    b"vide", b"soun", b"auxv", b"pict", b"hint", b"text", b"sbtl", b"subt", b"clcp", b"tmcd",
    b"subp",
];
/// Notes that a player needs: how loud a track is, and how to stream it.
const NEEDED_NOTES: [&[u8; 4]; 3] = [b"ludt", b"hnti", b"hinf"];
/// How much of a track with words is looked at.
const WORDS: u64 = 4096;

fn find<'a>(parts: &'a [Part], name: &[u8; 4]) -> Option<&'a Part> {
    parts.iter().find(|part| &part.kind == name)
}

/// When something was made and changed. Zero stands for unknown.
async fn undate(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    let from = part.body + 4;
    let to = from
        + if source.byte(part.body).await? == 0 {
            8
        } else {
            16
        };
    if to > part.end {
        return Err(Why::Damaged);
    }
    edits.zeros(from..to)
}

async fn notes(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    let mut own = Edits::default();
    let inside = match list(source, part.body..part.end, &mut own).await {
        Ok(inside) => inside,
        Err(Why::Unread) => return Err(Why::Unread),
        Err(_) => Vec::new(),
    };
    let needed = |note: &Part| NEEDED_NOTES.contains(&&note.kind);
    if !inside.iter().any(needed) {
        return blank(part, edits);
    }
    let mut at = part.body;
    for note in &inside {
        at = note.end;
        if !needed(note) {
            blank(note, edits)?;
        }
    }
    edits.zeros(at..part.end)
}

pub async fn movie(
    source: &mut Source,
    movie: &Part,
    data: &[Range<u64>],
    fragments: bool,
    edits: &mut Edits,
) -> Result<(), Why> {
    for part in list(source, movie.body..movie.end, edits).await? {
        match &part.kind {
            b"mvhd" => undate(source, &part, edits).await?,
            b"trak" => track(source, &part, data, fragments, edits).await?,
            b"udta" => notes(source, &part, edits).await?,
            b"mvex" | b"iods" | b"pssh" | b"ctab" | b"clip" => {}
            // Packed, or a film that is somewhere else.
            b"cmov" | b"rmra" => return Err(Why::Unsupported),
            _ => blank(&part, edits)?,
        }
    }
    Ok(())
}

pub async fn fragment(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    for part in list(source, part.body..part.end, edits).await? {
        match &part.kind {
            b"mfhd" | b"pssh" => {}
            b"traf" => {
                for part in list(source, part.body..part.end, edits).await? {
                    if matches!(&part.kind, b"udta" | b"meta" | b"free" | b"skip") {
                        blank(&part, edits)?;
                    }
                }
            }
            _ => blank(&part, edits)?,
        }
    }
    Ok(())
}

async fn track(
    source: &mut Source,
    track: &Part,
    data: &[Range<u64>],
    fragments: bool,
    edits: &mut Edits,
) -> Result<(), Why> {
    // If the track goes as a whole, so does what is changed inside of it.
    let mut own = Edits::default();
    let parts = list(source, track.body..track.end, &mut own).await?;
    let media = find(&parts, b"mdia").ok_or(Why::Damaged)?;
    let media = list(source, media.body..media.end, &mut own).await?;
    let handler = find(&media, b"hdlr").ok_or(Why::Damaged)?;
    let kind: [u8; 4] = source.array(handler.body + 8).await?;
    let info = match find(&media, b"minf") {
        Some(info) => list(source, info.body..info.end, &mut own).await?,
        None => Vec::new(),
    };
    let tables = match find(&info, b"stbl") {
        Some(tables) => list(source, tables.body..tables.end, &mut own).await?,
        None => Vec::new(),
    };
    let words = matches!(&kind, b"text" | b"sbtl" | b"subt");
    let mut private = !FOR_PEOPLE.contains(&&kind);
    if words && !fragments {
        private = names_places(source, &tables, data).await?;
    }
    if private {
        if fragments {
            // Where its data is stands all over the file.
            return Err(Why::Unsupported);
        }
        for range in samples(source, &tables, data).await? {
            edits.zeros(range)?;
        }
        return blank(track, edits);
    }

    for part in &parts {
        match &part.kind {
            b"tkhd" => undate(source, part, &mut own).await?,
            b"udta" => notes(source, part, &mut own).await?,
            b"mdia" | b"tref" | b"trgr" | b"edts" | b"tapt" | b"load" | b"matt" | b"clip"
            | b"txas" | b"imap" => {}
            _ => blank(part, &mut own)?,
        }
    }
    for part in &media {
        match &part.kind {
            b"mdhd" => undate(source, part, &mut own).await?,
            b"hdlr" => unname(part, &mut own)?,
            b"minf" | b"elng" => {}
            _ => blank(part, &mut own)?,
        }
    }
    for part in info.iter().chain(&tables) {
        match &part.kind {
            b"hdlr" => unname(part, &mut own)?,
            b"dinf" => origin(source, part, &mut own).await?,
            b"stsd" if &kind == b"vide" => encoder(source, part, &mut own).await?,
            b"udta" | b"meta" | b"uuid" | b"free" | b"skip" => blank(part, &mut own)?,
            _ => {}
        }
    }
    edits.append(own)
}

/// Where the data of a track is. It has to be this file, and the name of the folder in
/// which the film once was doesn't matter to anyone.
async fn origin(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    for table in list(source, part.body..part.end, edits).await? {
        if &table.kind != b"dref" {
            continue;
        }
        for place in list(source, table.body + 8..table.end, edits).await? {
            if place.end - place.body < 4 {
                return Err(Why::Damaged);
            }
            let here = source.byte(place.body + 3).await? & 1 == 1;
            if !here && place.end - place.body > 4 {
                return Err(Why::Unsupported);
            }
            edits.zeros(place.body + 4..place.end)?;
        }
    }
    Ok(())
}

/// The name of the program that made the pictures. Some cameras write their own there.
async fn encoder(source: &mut Source, part: &Part, edits: &mut Edits) -> Result<(), Why> {
    for entry in list(source, part.body + 8..part.end, edits).await? {
        if entry.end - entry.start >= 86 {
            edits.zeros(entry.start + 50..entry.start + 82)?;
        }
    }
    Ok(())
}

/// Some drones write their place under the picture, as if it were subtitles.
async fn names_places(
    source: &mut Source,
    tables: &[Part],
    data: &[Range<u64>],
) -> Result<bool, Why> {
    let samples = samples(source, tables, data).await?;
    let mut left = WORDS;
    for range in samples {
        let length = (range.end - range.start).min(left);
        let text = source.read(range.start, length).await?.to_ascii_lowercase();
        let has = |word: &[u8]| text.windows(word.len()).any(|part| part == word);
        // Not the bare word: people talk about it in films too.
        if has(b"gps(") || has(b"gps (") || has(b"gps:") || has(b"latitude") {
            return Ok(true);
        }
        left -= length;
        if left == 0 {
            break;
        }
    }
    Ok(false)
}

async fn table(
    source: &mut Source,
    tables: &[Part],
    name: &[u8; 4],
) -> Result<Option<Vec<u8>>, Why> {
    match find(tables, name) {
        Some(part) => Ok(Some(source.load(part.body..part.end).await?)),
        None => Ok(None),
    }
}

/// Where in the file the data of a track is, one range for each of its chunks.
async fn samples(
    source: &mut Source,
    tables: &[Part],
    data: &[Range<u64>],
) -> Result<Vec<Range<u64>>, Why> {
    let sizes = table(source, tables, b"stsz").await?;
    let runs = table(source, tables, b"stsc").await?;
    let (Some(sizes), Some(runs)) = (sizes, runs) else {
        return Err(Why::Unsupported);
    };
    let short = table(source, tables, b"stco").await?;
    let long = table(source, tables, b"co64").await?;
    let (places, wide) = match (short, long) {
        (Some(places), None) => (places, false),
        (None, Some(places)) => (places, true),
        _ => return Err(Why::Unsupported),
    };
    let same = be32(&sizes, 4)?;
    let mut left = be32(&sizes, 8)?;
    let mut size = 12;
    let count = be32(&places, 4)? as usize;
    let mut run = 0;
    let runs_count = be32(&runs, 4)? as usize;
    let mut all = Vec::new();
    for chunk in 0..count {
        if left == 0 {
            break;
        }
        let first = |run: usize| be32(&runs, 8 + run * 12);
        while run + 1 < runs_count && first(run + 1)? as usize <= chunk + 1 {
            run += 1;
        }
        if run >= runs_count || first(run)? as usize > chunk + 1 {
            return Err(Why::Damaged);
        }
        let here = be32(&runs, 8 + run * 12 + 4)?.min(left);
        left -= here;
        let mut length = u64::from(same) * u64::from(here);
        if same == 0 {
            for _ in 0..here {
                length += u64::from(be32(&sizes, size)?);
                size += 4;
            }
        }
        let start = if wide {
            be64(&places, 8 + chunk * 8)?
        } else {
            u64::from(be32(&places, 8 + chunk * 4)?)
        };
        let end = start.checked_add(length).ok_or(Why::Damaged)?;
        if length == 0 {
            continue;
        }
        // What lies elsewhere isn't data, and must not be written over.
        if !within(data, start, end) {
            return Err(Why::Damaged);
        }
        all.push(start..end);
    }
    if left == 0 {
        Ok(all)
    } else {
        Err(Why::Damaged)
    }
}
