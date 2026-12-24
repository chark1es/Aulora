//! The incremental update: the file as it was, the new and replaced objects,
//! and a cross-reference of the same kind as the file's last.

use crate::Refusal;
use crate::lex::is_regular;
use crate::limits::TOO_MUCH;
use crate::objects::Reader;
use crate::value::ObjectId;
use crate::xref::numbered;
use std::fmt::Write;

/// Trailer keys that describe the section they stand in, not the file.
const OWN: [&[u8]; 12] = [
    b"Size",
    b"Prev",
    b"XRefStm",
    b"Type",
    b"W",
    b"Index",
    b"Filter",
    b"DecodeParms",
    b"Length",
    b"DL",
    b"F",
    b"FFilter",
];

pub(crate) struct Written {
    pub bytes: Vec<u8>,
    /// The cross-reference stream's own object, where there is one.
    pub xref_object: Option<ObjectId>,
}

/// An object and where it was put.
struct Placed {
    id: ObjectId,
    offset: usize,
}

pub(crate) fn append(
    reader: &Reader,
    mut objects: Vec<(ObjectId, Vec<u8>)>,
    size: u32,
) -> Result<Written, Refusal> {
    // Room for all of it at once, so that nothing is held twice as it grows.
    let added: usize = objects.iter().map(|(_, body)| body.len() + 64).sum();
    let trailer = reader.xref.trailer.span.len();
    let mut bytes = Vec::with_capacity(reader.data.len() + added + trailer + 4096);
    bytes.extend_from_slice(reader.data);
    if !matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.push(b'\n');
    }
    objects.sort_unstable_by_key(|(id, _)| *id);
    let mut placed = Vec::with_capacity(objects.len() + 1);
    for (id, body) in objects {
        placed.push(Placed {
            id,
            offset: bytes.len(),
        });
        let header = format!("{} {} obj\n", id.number, id.generation);
        bytes.extend_from_slice(header.as_bytes());
        bytes.extend_from_slice(&body);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let start = bytes.len();
    let xref_object = if reader.xref.stream {
        Some(stream(reader, &mut bytes, placed, size)?)
    } else {
        table(reader, &mut bytes, &placed, size)?;
        None
    };
    let end = format!("startxref\n{start}\n%%EOF\n");
    bytes.extend_from_slice(end.as_bytes());
    // A huge `/Size` or a reference far past every object would number the new
    // ones where readers don't look.
    let highest = xref_object.map_or(size.saturating_sub(1), |id| id.number);
    if !numbered(highest, bytes.len()) {
        return Err(Refusal("the file numbers its objects too far apart"));
    }
    Ok(Written { bytes, xref_object })
}

/// Runs of consecutive numbers, as both forms list them.
fn runs(placed: &[Placed]) -> impl Iterator<Item = &[Placed]> {
    placed.chunk_by(|a, b| a.id.number + 1 == b.id.number)
}

fn table(
    reader: &Reader,
    bytes: &mut Vec<u8>,
    placed: &[Placed],
    size: u32,
) -> Result<(), Refusal> {
    bytes.extend_from_slice(b"xref\n");
    for run in runs(placed) {
        let head = format!("{} {}\n", run[0].id.number, run.len());
        bytes.extend_from_slice(head.as_bytes());
        for entry in run {
            if entry.offset > 9_999_999_999 {
                return Err(TOO_MUCH);
            }
            let line = format!("{:010} {:05} n\r\n", entry.offset, entry.id.generation);
            bytes.extend_from_slice(line.as_bytes());
        }
    }
    bytes.extend_from_slice(b"trailer\n<<");
    trailer(reader, bytes, size);
    bytes.extend_from_slice(b" >>\n");
    Ok(())
}

/// A cross-reference stream, which lists itself. Returns its object.
fn stream(
    reader: &Reader,
    bytes: &mut Vec<u8>,
    mut placed: Vec<Placed>,
    size: u32,
) -> Result<ObjectId, Refusal> {
    let id = ObjectId {
        number: size,
        generation: 0,
    };
    placed.push(Placed {
        id,
        offset: bytes.len(),
    });
    let mut index = String::new();
    let mut data = Vec::with_capacity(placed.len() * 7);
    for run in runs(&placed) {
        let _ = write!(index, " {} {}", run[0].id.number, run.len());
        for entry in run {
            let offset = u32::try_from(entry.offset).map_err(|_| TOO_MUCH)?;
            data.push(1);
            data.extend_from_slice(&offset.to_be_bytes());
            data.extend_from_slice(&entry.id.generation.to_be_bytes());
        }
    }
    let head = format!(
        "{} 0 obj\n<< /Type /XRef /W [1 4 2] /Index [{}] /Length {}",
        id.number,
        index.trim_start(),
        data.len()
    );
    bytes.extend_from_slice(head.as_bytes());
    trailer(reader, bytes, size.checked_add(1).ok_or(TOO_MUCH)?);
    bytes.extend_from_slice(b" >>\nstream\n");
    bytes.extend_from_slice(&data);
    bytes.extend_from_slice(b"\nendstream\nendobj\n");
    Ok(id)
}

/// `/Size`, `/Prev` and the last trailer's other entries, values as written.
fn trailer(reader: &Reader, bytes: &mut Vec<u8>, size: u32) {
    let start = format!(" /Size {size} /Prev {}", reader.xref.start);
    bytes.extend_from_slice(start.as_bytes());
    for (key, item) in &reader.xref.trailer.entries {
        if OWN.contains(&key.as_slice()) || key == b"FDecodeParms" {
            continue;
        }
        bytes.extend_from_slice(b" /");
        for &byte in key {
            if is_regular(byte) && byte != b'#' && byte.is_ascii_graphic() {
                bytes.push(byte);
            } else {
                bytes.extend_from_slice(format!("#{byte:02X}").as_bytes());
            }
        }
        bytes.push(b' ');
        bytes.extend_from_slice(&reader.data[item.span.clone()]);
    }
}
