//! The one ZIP reader: a strict reading of a package's directory. It decides how
//! much there is from the end records before reading any entry.
//!
//! Where readers are known to differ, it refuses: a second end record after the
//! chosen one, anything but a short blank tail, a directory that does not stop
//! where the end records start, bytes in front of the first entry, duplicate
//! names, overlapping entries, and a local header whose name, method, or
//! (without a data descriptor) flags or sizes differ from the directory's. The
//! UTF-8 name flag of an ASCII name is the one difference let through.
//!
//! It does not compare checksums, timestamps, extra fields other than ZIP64, or
//! anything after a data descriptor, and it does not look between entries.

use std::{collections::HashSet, ops::Range};

const MAX_ENTRIES: u64 = 10_000;
/// 10,000 entries of generous name length.
const MAX_DIRECTORY: u64 = 4 * 1024 * 1024;
/// Some tools append a newline, so this much blank may follow the archive.
const MAX_TAIL: usize = 4096;
/// The declared total. Declarations can lie: see the README.
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;

const END: &[u8] = b"PK\x05\x06";
const END64: &[u8] = b"PK\x06\x06";
const LOCATOR: &[u8] = b"PK\x06\x07";
const DIRECTORY: &[u8] = b"PK\x01\x02";
const LOCAL: &[u8] = b"PK\x03\x04";
const DAMAGED: &str = "damaged package";

pub(crate) struct Entry<'a> {
    pub name: &'a [u8],
    pub deflated: bool,
    pub data: &'a [u8],
    /// As the directory declares them; nothing here reads the data.
    pub crc: u64,
    pub unpacked: u64,
    /// Whether either header says the sizes follow the data.
    pub described: bool,
    /// Where the local header starts and where the data ends.
    pub local: Range<usize>,
    /// The entry's record in the directory.
    pub central: Range<usize>,
}

pub(crate) struct Archive<'a> {
    pub entries: Vec<Entry<'a>>,
    /// The central directory. The end records follow it.
    pub directory: Range<usize>,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], &'static str> {
        let end = self.at.checked_add(length).ok_or(DAMAGED)?;
        let taken = self.bytes.get(self.at..end).ok_or(DAMAGED)?;
        self.at = end;
        Ok(taken)
    }

    fn number(&mut self, width: usize) -> Result<u64, &'static str> {
        let bytes = self.take(width)?;
        Ok(bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
    }

    fn u16(&mut self) -> Result<u64, &'static str> {
        self.number(2)
    }

    fn u32(&mut self) -> Result<u64, &'static str> {
        self.number(4)
    }

    fn signature(&mut self, expected: &[u8]) -> Result<(), &'static str> {
        if self.take(4)? == expected {
            Ok(())
        } else {
            Err(DAMAGED)
        }
    }
}

fn index(value: u64) -> Result<usize, &'static str> {
    usize::try_from(value).map_err(|_| DAMAGED)
}

/// Where the central directory is, as the end records declare it.
struct Directory {
    entries: u64,
    size: u64,
    offset: u64,
    /// Where the end records start, which is where the directory must stop.
    end: u64,
}

/// Whether the record at `at`, with its comment, ends the archive: nothing may
/// follow but a short run of NULs and ASCII whitespace.
fn ends_archive(bytes: &[u8], at: usize) -> bool {
    let comment = u16::from_le_bytes([bytes[at + 20], bytes[at + 21]]);
    let Some(tail) = bytes.get(at + 22 + usize::from(comment)..) else {
        return false;
    };
    tail.len() <= MAX_TAIL && tail.iter().all(|b| *b == 0 || b.is_ascii_whitespace())
}

/// The last end record that ends the archive. No other may start after it: a
/// reader that searches backwards for the signature would take that one.
fn end_record(bytes: &[u8]) -> Result<usize, &'static str> {
    let last = bytes.len().checked_sub(22).ok_or("not a ZIP package")?;
    let chosen = (last.saturating_sub(0xffff + MAX_TAIL)..=last)
        .rev()
        .find(|&at| bytes[at..].starts_with(END) && ends_archive(bytes, at))
        .ok_or("not a ZIP package")?;
    if bytes[chosen + 4..].windows(4).any(|w| w == END) {
        return Err("a second end record follows");
    }
    Ok(chosen)
}

fn directory(bytes: &[u8]) -> Result<Directory, &'static str> {
    let at = end_record(bytes)?;
    let mut record = Cursor::new(bytes, at + 4);
    let (disk, start) = (record.u16()?, record.u16()?);
    let (here, entries) = (record.u16()?, record.u16()?);
    let (size, offset) = (record.u32()?, record.u32()?);
    if disk != 0 || start != 0 || here != entries {
        return Err(DAMAGED);
    }
    let short = Directory {
        entries,
        size,
        offset,
        end: at as u64,
    };
    match at.checked_sub(20) {
        Some(locator) if bytes[locator..].starts_with(LOCATOR) => zip64(bytes, locator, &short),
        _ if entries == 0xffff || size == 0xffff_ffff || offset == 0xffff_ffff => Err(DAMAGED),
        _ => Ok(short),
    }
}

/// The ZIP64 end record, which must agree with every value the short one gives.
fn zip64(bytes: &[u8], locator: usize, short: &Directory) -> Result<Directory, &'static str> {
    let at = Cursor::new(bytes, locator + 8).number(8)?;
    let mut record = Cursor::new(bytes, index(at)?);
    record.signature(END64)?;
    let length = record.number(8)?;
    if at.checked_add(length).and_then(|n| n.checked_add(12)) != Some(locator as u64) {
        return Err(DAMAGED);
    }
    record.take(4)?;
    let (disk, start) = (record.u32()?, record.u32()?);
    let (here, entries) = (record.number(8)?, record.number(8)?);
    let (size, offset) = (record.number(8)?, record.number(8)?);
    let agrees = |short: u64, long: u64, full: u64| short == full || short == long;
    if disk != 0
        || start != 0
        || here != entries
        || !agrees(short.entries, entries, 0xffff)
        || !agrees(short.size, size, 0xffff_ffff)
        || !agrees(short.offset, offset, 0xffff_ffff)
    {
        return Err(DAMAGED);
    }
    Ok(Directory {
        entries,
        size,
        offset,
        end: at,
    })
}

/// The name is UTF-8. It says nothing about a name that is plain ASCII, and
/// some writers set it in one header only.
const UTF8_NAME: u64 = 0x800;
/// The sizes of the data follow it instead of preceding it.
const DESCRIPTOR: u64 = 8;

/// A central directory record.
struct Record<'a> {
    name: &'a [u8],
    flags: u64,
    deflated: bool,
    crc: u64,
    packed: u64,
    unpacked: u64,
    local: u64,
}

fn method(flags: u64, method: u64) -> Result<bool, &'static str> {
    // Traditional, strong and central-directory encryption.
    if flags & 0x2041 != 0 {
        return Err("encrypted entry");
    }
    match method {
        0 => Ok(false),
        8 => Ok(true),
        _ => Err("unsupported compression"),
    }
}

/// Replace the saturated values with those of the ZIP64 extra field, which
/// lists only them, in this order.
fn widen(extra: &[u8], record: &mut Record) -> Result<(), &'static str> {
    let mut fields = Cursor::new(extra, 0);
    let mut wide: Option<Cursor> = None;
    while fields.at < extra.len() {
        let (id, length) = (fields.u16()?, fields.u16()?);
        let body = fields.take(index(length)?)?;
        if id == 1 && wide.replace(Cursor::new(body, 0)).is_some() {
            return Err(DAMAGED);
        }
    }
    for value in [&mut record.unpacked, &mut record.packed, &mut record.local] {
        if *value == 0xffff_ffff {
            *value = wide.as_mut().ok_or(DAMAGED)?.number(8)?;
        }
    }
    Ok(())
}

fn record<'a>(cursor: &mut Cursor<'a>) -> Result<Record<'a>, &'static str> {
    cursor.signature(DIRECTORY)?;
    cursor.take(4)?;
    let (flags, compression) = (cursor.u16()?, cursor.u16()?);
    cursor.take(4)?;
    let crc = cursor.u32()?;
    let (packed, unpacked) = (cursor.u32()?, cursor.u32()?);
    let (name, extra, comment) = (cursor.u16()?, cursor.u16()?, cursor.u16()?);
    cursor.take(8)?;
    let local = cursor.u32()?;
    let mut record = Record {
        name: cursor.take(index(name)?)?,
        flags,
        deflated: method(flags, compression)?,
        crc,
        packed,
        unpacked,
        local,
    };
    widen(cursor.take(index(extra)?)?, &mut record)?;
    cursor.take(index(comment)?)?;
    Ok(record)
}

/// Without a data descriptor the two headers state the same things.
fn agrees(
    flags: u64,
    extra: &[u8],
    mut local: Record,
    central: &Record,
) -> Result<(), &'static str> {
    widen(extra, &mut local)?;
    let ignored = if central.name.is_ascii() {
        UTF8_NAME
    } else {
        0
    };
    if flags & !ignored != central.flags & !ignored
        || local.packed != central.packed
        || local.unpacked != central.unpacked
    {
        return Err("entry headers disagree");
    }
    Ok(())
}

/// An entry's data, the span it and its header occupy, and whether a
/// descriptor is used.
type Local<'a> = (&'a [u8], (u64, u64), bool);

/// The entry's data, after its local header agrees with the directory. Also
/// returns where they are.
fn local<'a>(bytes: &'a [u8], record: &Record, directory: u64) -> Result<Local<'a>, &'static str> {
    let mut header = Cursor::new(bytes, index(record.local)?);
    header.signature(LOCAL)?;
    header.take(2)?;
    let (flags, compression) = (header.u16()?, header.u16()?);
    if method(flags, compression)? != record.deflated {
        return Err(DAMAGED);
    }
    header.take(8)?;
    let (packed, unpacked) = (header.u32()?, header.u32()?);
    let (name, extra) = (header.u16()?, header.u16()?);
    if header.take(index(name)?)? != record.name {
        return Err("entry names disagree");
    }
    let extra = header.take(index(extra)?)?;
    let described = (flags | record.flags) & DESCRIPTOR != 0;
    if !described {
        let sizes = Record {
            packed,
            unpacked,
            local: 0,
            ..*record
        };
        agrees(flags, extra, sizes, record)?;
    }
    let data = header.take(index(record.packed)?)?;
    if header.at as u64 > directory {
        return Err(DAMAGED);
    }
    Ok((data, (record.local, header.at as u64), described))
}

fn bounded(bytes: &[u8]) -> Result<Directory, &'static str> {
    let at = directory(bytes)?;
    if at.entries > MAX_ENTRIES {
        return Err("too many entries");
    }
    if at.size > MAX_DIRECTORY {
        return Err("directory is too large");
    }
    if at.offset.checked_add(at.size) != Some(at.end) {
        return Err(DAMAGED);
    }
    Ok(at)
}

pub(crate) fn entries(bytes: &[u8]) -> Result<Vec<Entry<'_>>, &'static str> {
    archive(bytes).map(|archive| archive.entries)
}

pub(crate) fn archive(bytes: &[u8]) -> Result<Archive<'_>, &'static str> {
    let at = bounded(bytes)?;
    let mut cursor = Cursor::new(&bytes[..index(at.end)?], index(at.offset)?);
    let mut found = Vec::new();
    let (mut names, mut total) = (HashSet::new(), 0u64);
    for _ in 0..at.entries {
        let start = cursor.at;
        let record = record(&mut cursor)?;
        // Part names are equivalent regardless of ASCII case.
        if !names.insert(record.name.to_ascii_lowercase()) {
            return Err("duplicate entry name");
        }
        total = total.saturating_add(record.unpacked);
        let (data, span, described) = local(bytes, &record, at.offset)?;
        found.push(Entry {
            name: record.name,
            deflated: record.deflated,
            data,
            crc: record.crc,
            unpacked: record.unpacked,
            described,
            local: index(span.0)?..index(span.1)?,
            central: start..cursor.at,
        });
    }
    if cursor.at as u64 != at.end {
        return Err(DAMAGED);
    }
    if total > MAX_UNPACKED {
        return Err("package unpacks too large");
    }
    apart(&found)?;
    Ok(Archive {
        entries: found,
        directory: index(at.offset)?..index(at.end)?,
    })
}

fn apart(entries: &[Entry]) -> Result<(), &'static str> {
    let spans = entries.iter().map(|e| (e.local.start, e.local.end));
    let mut spans: Vec<(usize, usize)> = spans.collect();
    spans.sort_unstable();
    // Offsets moved to make room for a prefix would otherwise pass.
    if spans.first().is_some_and(|first| first.0 != 0) {
        return Err("data in front of the package");
    }
    if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return Err("overlapping entries");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn package() -> Vec<u8> {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in ["a.xml", "b/c.xml"] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"<synthetic/>").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// Written as a stream, the sizes follow the data in a descriptor.
    #[test]
    fn reads_a_streamed_package() {
        let mut writer = ZipWriter::new_stream(Vec::new());
        writer
            .start_file("a.xml", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"<synthetic/>").unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(bytes[6] & 8, 8, "no data descriptor");
        assert_eq!(entries(&bytes).unwrap().len(), 1);
    }

    #[test]
    fn damage_is_refused_without_panicking() {
        let whole = package();
        assert_eq!(entries(&whole).unwrap().len(), 2);
        for length in 0..whole.len() {
            assert!(entries(&whole[..length]).is_err(), "prefix {length}");
        }
        for tail in [&b"\n"[..], &[0; MAX_TAIL]] {
            assert_eq!(entries(&[&whole, tail].concat()).unwrap().len(), 2);
        }
        for at in 0..whole.len() {
            for bit in [1, 0x80, 0xff] {
                let mut damaged = whole.clone();
                damaged[at] ^= bit;
                let _ = entries(&damaged);
            }
        }
    }
}
