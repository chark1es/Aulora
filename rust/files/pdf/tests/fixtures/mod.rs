//! Synthetic PDFs: a file of numbered objects written with a table, with a
//! stream and object streams, or as a hybrid of the two.
#![allow(dead_code)]

pub mod cases;
pub mod document;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A cross-reference table.
    Table,
    /// A cross-reference stream, with what can be in an object stream in one.
    Stream,
    /// As writers hide objects from old readers: a table that lists the packed
    /// ones as free, then an empty section naming a stream that places them.
    Hybrid,
}

/// The most objects one object stream is given.
const HELD: usize = 200;

pub const FORMS: [Form; 3] = [Form::Table, Form::Stream, Form::Hybrid];

#[derive(Clone)]
pub struct Object {
    pub generation: u16,
    pub body: String,
    pub stream: Option<Vec<u8>>,
}

#[derive(Clone)]
pub struct File {
    pub objects: BTreeMap<u32, Object>,
    pub trailer: String,
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let level = flate2::Compression::default();
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

impl File {
    pub fn new() -> Self {
        Self {
            objects: BTreeMap::new(),
            trailer: "/Root 1 0 R".into(),
        }
    }

    pub fn set(&mut self, number: u32, body: impl Into<String>) {
        let object = Object {
            generation: 0,
            body: body.into(),
            stream: None,
        };
        self.objects.insert(number, object);
    }

    /// `entries` are the dictionary's, without `/Length`.
    pub fn stream(&mut self, number: u32, entries: &str, data: &[u8]) {
        let body = format!("<< {entries} /Length {} >>", data.len());
        self.set(number, body);
        self.objects.get_mut(&number).unwrap().stream = Some(data.to_vec());
    }

    pub fn body(&self, number: u32) -> &str {
        &self.objects[&number].body
    }

    /// Adds entries before the dictionary's end.
    pub fn add(&mut self, number: u32, entries: &str) {
        let body = &mut self.objects.get_mut(&number).unwrap().body;
        let end = body.rfind(">>").expect("a dictionary");
        body.insert_str(end, &format!(" {entries} "));
    }

    fn highest(&self) -> u32 {
        *self.objects.keys().next_back().unwrap()
    }

    pub fn build(&self, form: Form) -> Vec<u8> {
        let packs = |o: &Object| form != Form::Table && o.stream.is_none() && o.generation == 0;
        let packed: BTreeSet<u32> = self
            .objects
            .iter()
            .filter(|(_, o)| packs(o))
            .map(|(&n, _)| n)
            .collect();
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        // Number to (type, second field, third field).
        let mut entries: BTreeMap<u32, (u8, usize, u16)> = BTreeMap::new();
        for (&number, object) in &self.objects {
            if !packed.contains(&number) {
                entries.insert(number, (1, out.len(), object.generation));
                write_object(&mut out, number, object);
            }
        }
        let mut next = self.highest() + 1;
        for held in packed.iter().copied().collect::<Vec<_>>().chunks(HELD) {
            entries.insert(next, (1, out.len(), 0));
            write_object(&mut out, next, &self.object_stream(held));
            for (index, &number) in held.iter().enumerate() {
                entries.insert(number, (2, next as usize, index as u16));
            }
            next += 1;
        }
        match form {
            Form::Table => self.table(&mut out, &entries, next, ""),
            Form::Stream => self.xref_stream(&mut out, entries, next, true),
            Form::Hybrid => {
                let hidden = entries.iter().filter(|(_, e)| e.0 == 2);
                let hidden: BTreeMap<_, _> = hidden.map(|(&n, &e)| (n, e)).collect();
                entries.retain(|_, e| e.0 == 1);
                let table = out.len();
                self.table(&mut out, &entries, next + 1, "");
                let at = out.len();
                xref_body(&mut out, next, &hidden, next + 1, "");
                let last = out.len();
                let trailer = format!(
                    "xref\n0 0\ntrailer\n<< /Size {} {} /Prev {table} /XRefStm {at} >>\n",
                    next + 1,
                    self.trailer
                );
                out.extend(trailer.bytes());
                out.extend(format!("startxref\n{last}\n%%EOF\n").bytes());
            }
        }
        out
    }

    fn object_stream(&self, packed: &[u32]) -> Object {
        let (mut head, mut body) = (String::new(), String::new());
        for number in packed {
            head += &format!("{number} {} ", body.len());
            body += self.body(*number);
            body += "\n";
        }
        let data = deflate(format!("{head}{body}").as_bytes());
        let dict = format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>",
            packed.len(),
            head.len(),
            data.len()
        );
        Object {
            generation: 0,
            body: dict,
            stream: Some(data),
        }
    }

    /// Entry 0 heads the free list, which runs through the numbers not used.
    fn table(
        &self,
        out: &mut Vec<u8>,
        entries: &BTreeMap<u32, (u8, usize, u16)>,
        size: u32,
        extra: &str,
    ) {
        let at = out.len();
        out.extend(format!("xref\n0 {size}\n").bytes());
        let free: Vec<u32> = (0..size).filter(|n| !entries.contains_key(n)).collect();
        for number in 0..size {
            let line = match entries.get(&number) {
                Some(&(_, offset, generation)) => format!("{offset:010} {generation:05} n \n"),
                None => {
                    let next = free.iter().find(|&&f| f > number).copied().unwrap_or(0);
                    let generation = if number == 0 { 65535 } else { 0 };
                    format!("{next:010} {generation:05} f \n")
                }
            };
            out.extend(line.bytes());
        }
        let trailer = format!("trailer\n<< /Size {size} {} {extra} >>\n", self.trailer);
        out.extend(trailer.bytes());
        out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    }

    fn xref_stream(
        &self,
        out: &mut Vec<u8>,
        mut entries: BTreeMap<u32, (u8, usize, u16)>,
        number: u32,
        last: bool,
    ) {
        let at = out.len();
        entries.insert(number, (1, at, 0));
        xref_body(out, number, &entries, number + 1, &self.trailer);
        if last {
            out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
        }
    }
}

fn write_object(out: &mut Vec<u8>, number: u32, object: &Object) {
    let head = format!("{number} {} obj\n{}", object.generation, object.body);
    out.extend(head.bytes());
    if let Some(data) = &object.stream {
        out.extend_from_slice(b"\nstream\n");
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream");
    }
    out.extend_from_slice(b"\nendobj\n");
}

/// A cross-reference stream object, predicted as writers usually do.
fn xref_body(
    out: &mut Vec<u8>,
    number: u32,
    entries: &BTreeMap<u32, (u8, usize, u16)>,
    size: u32,
    extra: &str,
) {
    let mut index = String::new();
    let mut rows = Vec::new();
    let mut previous = [0u8; 7];
    for (&n, &(kind, second, third)) in entries {
        index += &format!("{n} 1 ");
        let mut row = [0u8; 7];
        row[0] = kind;
        row[1..5].copy_from_slice(&(second as u32).to_be_bytes());
        row[5..].copy_from_slice(&third.to_be_bytes());
        rows.push(2);
        rows.extend(row.iter().zip(previous).map(|(a, b)| a.wrapping_sub(b)));
        previous = row;
    }
    let data = deflate(&rows);
    let head = format!(
        "{number} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Index [{index}] {extra} \
         /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 7 >> /Length {} >>\nstream\n",
        data.len()
    );
    out.extend(head.bytes());
    out.extend(data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
}

/// The smallest file whose cross-reference stream is flushed and not closed.
pub fn flushed() -> Vec<u8> {
    let mut file = document::file(&[document::Sheet::default()]);
    let whole = file.build(Form::Table);
    // Everything before the table.
    let table = whole.windows(7).position(|w| w == b"\nxref\n0").unwrap();
    let mut out = whole[..=table].to_vec();
    let mut rows = vec![0u8; 7];
    let numbers: Vec<u32> = file.objects.keys().copied().collect();
    let size = numbers.last().unwrap() + 2;
    for number in 1..size - 1 {
        let header = format!("\n{number} 0 obj\n");
        let found = out
            .windows(header.len())
            .position(|w| w == header.as_bytes());
        match found {
            Some(at) => {
                rows.push(1);
                rows.extend((at as u32 + 1).to_be_bytes());
                rows.extend([0, 0]);
            }
            None => rows.extend([0; 7]),
        }
    }
    let at = out.len();
    let own = size - 1;
    rows.push(1);
    rows.extend((at as u32).to_be_bytes());
    rows.extend([0, 0]);
    let mut encoder = flate2::Compress::new(flate2::Compression::default(), true);
    let mut data = Vec::with_capacity(rows.len() + 64);
    encoder
        .compress_vec(&rows, &mut data, flate2::FlushCompress::Sync)
        .unwrap();
    assert!(data.ends_with(&[0, 0, 0xff, 0xff]));
    file.objects.clear();
    let head = format!(
        "{own} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Filter /FlateDecode /Length {} >>\nstream\n",
        data.len()
    );
    out.extend(head.bytes());
    out.extend(data);
    out.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
    out
}

/// Where the last `startxref` says the newest section is.
pub fn newest(bytes: &[u8]) -> usize {
    let at = bytes.windows(9).rposition(|w| w == b"startxref").unwrap();
    let rest = bytes[at + 9..].split(|b| !b.is_ascii_digit());
    let digits = rest.into_iter().find(|d| !d.is_empty()).unwrap();
    std::str::from_utf8(digits).unwrap().parse().unwrap()
}

/// An update of its own: `objects` written and listed, and `entries` listed as
/// given, each a number and its line.
pub fn amend(base: &[u8], objects: &[(u32, u16, &str)], entries: &[(u32, &str)]) -> Vec<u8> {
    let mut out = base.to_vec();
    let mut table = String::from("xref\n");
    for &(number, generation, body) in objects {
        table += &format!("{number} 1\n{:010} {generation:05} n \n", out.len());
        out.extend(format!("{number} {generation} obj\n{body}\nendobj\n").bytes());
    }
    for (number, line) in entries {
        table += &format!("{number} 1\n{line}\n");
    }
    let at = out.len();
    out.extend(table.bytes());
    let previous = newest(base);
    let trailer = format!("trailer\n<< /Size 60 /Root 1 0 R /Prev {previous} >>\n");
    out.extend(trailer.bytes());
    out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    out
}

/// A stream section over `base` that says each number of `held` is in a stream.
pub fn packing(base: &[u8], number: u32, held: &[(u32, u32, u16)]) -> Vec<u8> {
    let mut out = base.to_vec();
    let at = out.len();
    let previous = newest(base);
    let mut index = String::new();
    let mut rows = Vec::new();
    for &(object, stream, place) in held {
        index += &format!("{object} 1 ");
        rows.push(2u8);
        rows.extend(stream.to_be_bytes());
        rows.extend(place.to_be_bytes());
    }
    let head = format!(
        "{number} 0 obj\n<< /Type /XRef /Size {} /W [1 4 2] /Index [{index}] /Root 1 0 R \
         /Prev {previous} /Length {} >>\nstream\n",
        number + 1,
        rows.len()
    );
    out.extend(head.bytes());
    out.extend(rows);
    out.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
    out
}

/// `count` object streams that each list `entries` objects in their header,
/// of which the cross-reference places one.
pub fn long_headers(count: u32, entries: usize) -> Vec<u8> {
    let mut made = document::file(&[document::Sheet::default()]);
    let mut held = Vec::new();
    for i in 0..count {
        let head = format!("{} 0 {}", 30 + i, "99 0 ".repeat(entries - 1));
        let data = deflate(format!("{head}null").as_bytes());
        let entries = format!(
            "/Type /ObjStm /N {entries} /First {} /Filter /FlateDecode",
            head.len()
        );
        made.stream(10 + i, &entries, &data);
        held.push((30 + i, 10 + i, 0));
    }
    packing(&made.build(Form::Table), 60, &held)
}

/// The table's entries without the blank that makes each 20 bytes, which
/// PDFium can't use: it finds the objects by scanning instead.
pub fn shortened(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, &byte) in bytes.iter().enumerate() {
        let entry_end = byte == b' '
            && bytes.get(i + 1) == Some(&b'\n')
            && matches!(bytes.get(i.wrapping_sub(1)), Some(b'n' | b'f'));
        if !entry_end {
            out.push(byte);
        }
    }
    let at = out.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
    let tail = out.windows(10).rposition(|w| w == b"startxref\n").unwrap();
    out.truncate(tail);
    out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    out
}
