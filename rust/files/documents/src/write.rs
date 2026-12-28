//! Rewrites a package around the parts that changed. Every other entry's local
//! record, data and directory record are copied as they were; only offsets and
//! the end records' counts move.

use crate::{
    Refusal,
    package::{Archive, Entry},
};
use flate2::{Compression, Crc, write::DeflateEncoder};
use std::{collections::HashMap, io::Write, ops::Range};

const DAMAGED: Refusal = Refusal("damaged package");
const TOO_LARGE: Refusal = Refusal("the file would grow past what this editor writes");
const DESCRIPTOR: u16 = 8;

/// What becomes of an entry, keyed by its place in the directory.
pub(crate) enum Change {
    Replace(Vec<u8>),
    Remove,
}

pub(crate) type Changes = HashMap<usize, Change>;

/// The new values of an edited entry's size fields.
struct Sizes {
    crc: u32,
    packed: u32,
    unpacked: u32,
}

fn get16(bytes: &[u8], at: usize) -> Result<u16, Refusal> {
    let found = bytes.get(at..at + 2).ok_or(DAMAGED)?;
    Ok(u16::from_le_bytes([found[0], found[1]]))
}

fn get32(bytes: &[u8], at: usize) -> Result<u32, Refusal> {
    let found = bytes.get(at..at + 4).ok_or(DAMAGED)?;
    Ok(u32::from_le_bytes([found[0], found[1], found[2], found[3]]))
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) -> Result<(), Refusal> {
    let to = bytes.get_mut(at..at + value.len()).ok_or(DAMAGED)?;
    to.copy_from_slice(value);
    Ok(())
}

fn narrow(value: usize) -> Result<u32, Refusal> {
    let value = u32::try_from(value).map_err(|_| TOO_LARGE)?;
    if value == u32::MAX {
        return Err(TOO_LARGE);
    }
    Ok(value)
}

/// The extra fields without the ZIP64 one, which an edited entry doesn't need.
fn without_zip64(extra: &[u8]) -> Result<Vec<u8>, Refusal> {
    let (mut kept, mut at) = (Vec::new(), 0);
    while at < extra.len() {
        let end = at + 4 + usize::from(get16(extra, at + 2)?);
        let field = extra.get(at..end).ok_or(DAMAGED)?;
        if get16(extra, at)? != 1 {
            kept.extend_from_slice(field);
        }
        at = end;
    }
    Ok(kept)
}

/// A header with `name` at `fixed`, its extra field stripped of ZIP64.
fn header(record: &[u8], fixed: usize, lengths: usize) -> Result<Vec<u8>, Refusal> {
    let name = usize::from(get16(record, lengths)?);
    let extra = usize::from(get16(record, lengths + 2)?);
    let start = fixed + name;
    let kept = without_zip64(record.get(start..start + extra).ok_or(DAMAGED)?)?;
    let mut made = record.get(..start).ok_or(DAMAGED)?.to_vec();
    let length = u16::try_from(kept.len()).map_err(|_| DAMAGED)?;
    put(&mut made, lengths + 2, &length.to_le_bytes())?;
    made.extend(kept);
    made.extend_from_slice(&record[start + extra..]);
    Ok(made)
}

/// Write the new sizes at `flags`: the flags, and the checksum and sizes from
/// `crc` on. The descriptor flag goes, since the header now has the sizes.
fn state(header: &mut [u8], flags: usize, crc: usize, sizes: &Sizes) -> Result<(), Refusal> {
    let kept = get16(header, flags)? & !DESCRIPTOR;
    put(header, flags, &kept.to_le_bytes())?;
    put(header, crc, &sizes.crc.to_le_bytes())?;
    put(header, crc + 4, &sizes.packed.to_le_bytes())?;
    put(header, crc + 8, &sizes.unpacked.to_le_bytes())
}

/// How long the data descriptor after an entry is. It must say what the
/// directory says, or the bytes aren't one.
fn descriptor(after: &[u8], entry: &Entry) -> Result<usize, Refusal> {
    if !entry.described {
        return Ok(0);
    }
    let signed = usize::from(after.starts_with(b"PK\x07\x08")) * 4;
    let packed = (entry.data.len() as u64).to_le_bytes();
    let unpacked = entry.unpacked.to_le_bytes();
    let crc = (entry.crc as u32).to_le_bytes();
    for width in [4, 8] {
        let body = [&crc[..], &packed[..width], &unpacked[..width]].concat();
        if after.get(signed..signed + body.len()) == Some(&body[..]) {
            return Ok(signed + body.len());
        }
    }
    Err(DAMAGED)
}

fn pack(entry: &Entry, content: &[u8]) -> Result<(Vec<u8>, Sizes), Refusal> {
    let packed = if entry.deflated {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(content).map_err(|_| DAMAGED)?;
        encoder.finish().map_err(|_| DAMAGED)?
    } else {
        content.to_vec()
    };
    let mut crc = Crc::new();
    crc.update(content);
    let sizes = Sizes {
        crc: crc.sum(),
        packed: narrow(packed.len())?,
        unpacked: narrow(content.len())?,
    };
    Ok((packed, sizes))
}

/// Move a directory record to a new offset, wherever it keeps the old one.
pub(crate) fn moved(record: &mut [u8], offset: u32) -> Result<(), Refusal> {
    if get32(record, 42)? != u32::MAX {
        return put(record, 42, &offset.to_le_bytes());
    }
    // In the ZIP64 field, after whichever sizes are saturated too.
    let skip = [24, 20]
        .iter()
        .filter(|&&at| get32(record, at) == Ok(u32::MAX));
    let skip = skip.count() * 8;
    let mut at = 46 + usize::from(get16(record, 28)?);
    let end = at + usize::from(get16(record, 30)?);
    while at < end {
        if get16(record, at)? == 1 {
            return put(record, at + 4 + skip, &u64::from(offset).to_le_bytes());
        }
        at += 4 + usize::from(get16(record, at + 2)?);
    }
    Err(DAMAGED)
}

/// The local records, in the order they stand, and where each now starts.
struct Bodies {
    out: Vec<u8>,
    offsets: Vec<usize>,
    sizes: HashMap<usize, Sizes>,
}

fn bodies(bytes: &[u8], archive: &Archive, changes: &Changes) -> Result<Bodies, Refusal> {
    let entries = &archive.entries;
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_unstable_by_key(|&i| entries[i].local.start);
    let mut made = Bodies {
        out: Vec::with_capacity(bytes.len()),
        offsets: vec![0; entries.len()],
        sizes: HashMap::new(),
    };
    for (nth, &i) in order.iter().enumerate() {
        let next = order.get(nth + 1).map(|&j| entries[j].local.start);
        let span = entries[i].local.start..next.unwrap_or(archive.directory.start);
        made.offsets[i] = made.out.len();
        hidden(&bytes[entries[i].local.end..span.end], &entries[i])?;
        match changes.get(&i) {
            None => made.out.extend_from_slice(&bytes[span]),
            Some(change) => body(&mut made, bytes, &entries[i], (i, span), change)?,
        }
    }
    Ok(made)
}

/// A local header between two entries is an entry the directory doesn't list,
/// which a reader walking the headers would show and an edit would carry on.
fn hidden(after: &[u8], entry: &Entry) -> Result<(), Refusal> {
    let rest = &after[descriptor(after, entry).unwrap_or(0)..];
    if rest.windows(4).any(|w| w == b"PK\x03\x04") {
        let why = "the package holds bytes that could be read as another entry";
        return Err(Refusal(why));
    }
    Ok(())
}

/// Replace or drop one entry, keeping whatever stood between it and the next.
fn body(
    made: &mut Bodies,
    bytes: &[u8],
    entry: &Entry,
    (i, span): (usize, Range<usize>),
    change: &Change,
) -> Result<(), Refusal> {
    let after = &bytes[entry.local.end..span.end];
    let rest = &after[descriptor(after, entry)?..];
    if let Change::Replace(content) = change {
        let (packed, sizes) = pack(entry, content)?;
        let record = &bytes[entry.local.start..entry.local.end - entry.data.len()];
        let mut local = header(record, 30, 26)?;
        state(&mut local, 6, 14, &sizes)?;
        made.out.extend(local);
        made.out.extend(packed);
        made.sizes.insert(i, sizes);
    }
    made.out.extend_from_slice(rest);
    Ok(())
}

fn record(bytes: &[u8], entry: &Entry, made: &Bodies, i: usize) -> Result<Vec<u8>, Refusal> {
    let original = &bytes[entry.central.clone()];
    let offset = narrow(made.offsets[i])?;
    let Some(sizes) = made.sizes.get(&i) else {
        let mut record = original.to_vec();
        moved(&mut record, offset)?;
        return Ok(record);
    };
    let mut record = header(original, 46, 28)?;
    state(&mut record, 8, 16, sizes)?;
    put(&mut record, 42, &offset.to_le_bytes())?;
    Ok(record)
}

/// Where the directory now is and what it holds.
struct Directory {
    entries: u64,
    size: u64,
    offset: u64,
}

/// Rewrite a field of the end records unless it defers to the ZIP64 one.
fn restate(tail: &mut [u8], at: usize, width: usize, value: u64) -> Result<(), Refusal> {
    let field = tail.get(at..at + width).ok_or(DAMAGED)?;
    if width < 8 && field.iter().all(|b| *b == 0xff) {
        return Ok(());
    }
    if width < 8 && value >= (1 << (width * 8)) - 1 {
        return Err(TOO_LARGE);
    }
    put(tail, at, &value.to_le_bytes()[..width])
}

/// The end records, with their comment and any blank tail.
fn ends(bytes: &[u8], archive: &Archive, now: &Directory) -> Result<Vec<u8>, Refusal> {
    let mut tail = bytes[archive.directory.end..].to_vec();
    let mut end = 0;
    if tail.starts_with(b"PK\x06\x06") {
        let length = usize::try_from(get32(&tail, 4)?).map_err(|_| DAMAGED)?;
        let locator = length + 12;
        end = locator + 20;
        for (at, value) in [
            (24, now.entries),
            (32, now.entries),
            (40, now.size),
            (48, now.offset),
        ] {
            restate(&mut tail, at, 8, value)?;
        }
        restate(&mut tail, locator + 8, 8, now.offset + now.size)?;
    }
    for (at, width, value) in [(8, 2, now.entries), (10, 2, now.entries)] {
        restate(&mut tail, end + at, width, value)?;
    }
    restate(&mut tail, end + 12, 4, now.size)?;
    restate(&mut tail, end + 16, 4, now.offset)?;
    Ok(tail)
}

/// A new entry: its local header with the data, and its directory record. It
/// has the earliest time there is, as Office gives every entry.
pub(crate) fn new_entry(
    name: &str,
    content: &[u8],
    offset: usize,
) -> Result<(Vec<u8>, Vec<u8>), Refusal> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(content).map_err(|_| DAMAGED)?;
    let packed = encoder.finish().map_err(|_| DAMAGED)?;
    let mut crc = Crc::new();
    crc.update(content);
    let length = u16::try_from(name.len()).map_err(|_| TOO_LARGE)?;
    // Version 2.0, no flags, deflated, 1 January 1980.
    let mut shared = vec![20, 0, 0, 0, 8, 0, 0, 0, 0x21, 0];
    shared.extend(crc.sum().to_le_bytes());
    shared.extend(narrow(packed.len())?.to_le_bytes());
    shared.extend(narrow(content.len())?.to_le_bytes());
    shared.extend(length.to_le_bytes());
    shared.extend([0, 0]);
    let local = [&b"PK\x03\x04"[..], &shared, name.as_bytes(), &packed].concat();
    // No comment, disk or attributes.
    let offset = narrow(offset)?.to_le_bytes();
    let record = [
        &b"PK\x01\x02\x14\0"[..],
        &shared,
        &[0; 10],
        &offset,
        name.as_bytes(),
    ];
    Ok((local, record.concat()))
}

/// `added` are new entries, which go after all the others.
pub(crate) fn rewrite(
    bytes: &[u8],
    archive: &Archive,
    changes: &Changes,
    added: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, Refusal> {
    let mut made = bodies(bytes, archive, changes)?;
    let mut records = Vec::new();
    for (name, content) in added {
        if !name.is_ascii() {
            return Err(DAMAGED);
        }
        let (local, record) = new_entry(name, content, made.out.len())?;
        made.out.extend(local);
        records.extend(record);
    }
    let offset = made.out.len();
    let mut directory = Vec::new();
    let mut count = 0;
    for (i, entry) in archive.entries.iter().enumerate() {
        if matches!(changes.get(&i), Some(Change::Remove)) {
            continue;
        }
        directory.extend(record(bytes, entry, &made, i)?);
        count += 1;
    }
    directory.extend(records);
    count += added.len() as u64;
    let now = Directory {
        entries: count,
        size: directory.len() as u64,
        offset: offset as u64,
    };
    let tail = ends(bytes, archive, &now)?;
    Ok([made.out, directory, tail].concat())
}
