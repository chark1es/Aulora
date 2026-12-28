//! Rules that hold for every format: what a package keeps, signatures, limits.

mod common;
mod fixtures;

use aulora_documents::{CellContent, Document, Edit, Format, Limits};
use common::*;
use fixtures::{memo, relationships, unzip, workbook, zip};
use std::io::Write;
use zip::{ZipWriter, write::SimpleFileOptions};

/// Everything the directory and local header say of an entry, and its bytes.
fn entries(bytes: &[u8]) -> Vec<(String, Vec<u8>, String)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).unwrap();
        let start = entry.header_start() as usize;
        let end = (entry.data_start().unwrap() + entry.compressed_size()) as usize;
        let name = entry.name().unwrap().into_owned();
        let extra = entry.extra_data().map(|e| e.to_vec());
        let said = format!(
            "{:?} {:?} {:?} {extra:?} {:?}",
            entry.compression(),
            entry.last_modified(),
            entry.unix_mode(),
            entry.comment()
        );
        found.push((name, bytes[start..end].to_vec(), said));
    }
    found
}

/// The budget written again with a stream's data descriptors, a ZIP64 entry,
/// timestamps, an extra field, a comment and a part nothing refers to.
fn awkward(stream: bool) -> Vec<u8> {
    let mut parts = unzip(&workbook::budget());
    parts.push(("custom/unknown.bin".into(), vec![7; 300]));
    let time = zip::DateTime::from_date_and_time(1999, 3, 4, 5, 6, 8).unwrap();
    let options = SimpleFileOptions::default()
        .last_modified_time(time)
        .unix_permissions(0o640);
    let write = |writer: &mut dyn FnMut(&str, &[u8], SimpleFileOptions)| {
        for (name, content) in &parts {
            let wide = name.ends_with("sheet1.xml") || name.ends_with("styles.xml");
            writer(name, content, options.large_file(wide));
        }
    };
    let mut bytes = if stream {
        let mut zip = ZipWriter::new_stream(Vec::new());
        write(&mut |name, content, options| {
            zip.start_file(name, options).unwrap();
            zip.write_all(content).unwrap();
        });
        zip.finish().unwrap().into_inner()
    } else {
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.set_comment("synthetic comment").unwrap();
        write(&mut |name, content, options| {
            zip.start_file(name, options).unwrap();
            zip.write_all(content).unwrap();
        });
        zip.finish().unwrap().into_inner()
    };
    bytes.push(b'\n');
    bytes
}

#[test]
fn untouched_entries_keep_every_byte_and_attribute() {
    for stream in [false, true] {
        let before = awkward(stream);
        let edit = set(&before, "Costs", "B7", CellContent::Number(12.0));
        let done = apply(Format::Xlsx, &before, &[edit]).unwrap();
        let (old, new) = (entries(&before), entries(&done.bytes));
        assert_eq!(old.len(), new.len());
        for (was, is) in old.iter().zip(&new) {
            assert_eq!(was.0, is.0);
            let edited = done.changed.contains(&was.0);
            assert_eq!(was.1 == is.1, !edited, "{} stream {stream}", was.0);
            // An edited entry keeps what is not about its content.
            assert_eq!(was.2.split("Some(").next(), is.2.split("Some(").next());
            if !edited {
                assert_eq!(was.2, is.2);
            }
        }
        assert!(
            done.bytes
                .ends_with(if stream { b"\n" } else { b"comment\n" })
        );
        assert_eq!(
            content(&done.bytes, "Costs", "B7"),
            CellContent::Number(12.0)
        );
    }
}

#[test]
fn an_edit_that_changes_nothing_returns_the_original_bytes() {
    let budget = awkward(true);
    let same = [
        set(&budget, "Costs", "B7", CellContent::Number(10.0)),
        set(&budget, "Summary", "B2", formula("=Costs!B7*5")),
        set(&budget, "Costs", "Z99", CellContent::Empty),
    ];
    for edits in [&same[..], &[]] {
        let done = apply(Format::Xlsx, &budget, edits).unwrap();
        assert_eq!(done.bytes, budget);
        assert!(done.changed.is_empty() && done.removed.is_empty());
    }
}

#[test]
fn signed_packages_are_refused() {
    let plain = memo::memo();
    let signed = |extra: (&str, &[u8]), root: Option<String>| {
        let mut parts = unzip(&plain);
        if let Some(root) = root {
            parts.iter_mut().find(|p| p.0 == "_rels/.rels").unwrap().1 = root.into_bytes();
        }
        let mut parts: Vec<(&str, &[u8])> =
            parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        parts.push(extra);
        zip(&parts)
    };
    let origin = relationships(&[("rId1", "officeDocument", "word/document.xml")]).replace(
        "</Relationships>",
        "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin\" \
         Target=\"_xmlsignatures/origin.sigs\"/></Relationships>",
    );
    for bytes in [
        signed(("_xmlsignatures/origin.sigs", b""), None),
        signed(("other.bin", b""), Some(origin)),
    ] {
        let edit = word(&bytes, memo::TITLE, "plan", "goal");
        let why = apply(Format::Docx, &bytes, &[edit]).unwrap_err().0;
        assert_eq!(why, "the file is digitally signed");
        assert_eq!(apply(Format::Docx, &bytes, &[]).unwrap().bytes, bytes);
    }
}

fn limited(bytes: &[u8], limits: Limits) -> &'static str {
    let opened = Document::open(Format::Docx, bytes, limits);
    opened.and_then(|d| d.outline()).unwrap_err().0
}

#[test]
fn each_limit_bounds_what_is_read() {
    let bytes = memo::memo();
    let with = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        limited(&bytes, limits)
    };
    assert_eq!(with(|l| l.input = 100), "the file is too large to edit");
    assert_eq!(
        with(|l| l.part = 100),
        "a part of the file is too large to edit"
    );
    assert_eq!(
        with(|l| l.total = 100),
        "a part of the file is too large to edit"
    );
    assert_eq!(
        with(|l| l.depth = 3),
        "a part of the file is nested too deeply"
    );
    assert_eq!(
        with(|l| l.nodes = 10),
        "the file has too many elements to edit"
    );
    let one = Edit::Word {
        paragraph: 0,
        change: change("", 0, 0, ""),
    };
    let limits = Limits {
        edits: 0,
        ..Limits::default()
    };
    let document = Document::open(Format::Docx, &bytes, limits).unwrap();
    assert_eq!(
        document.apply(&[one]).unwrap_err().0,
        "too many edits at once"
    );
}

/// Offsets of the directory record and local header of the main part.
fn headers(bytes: &[u8]) -> (usize, usize) {
    let name = b"word/document.xml";
    let found: Vec<usize> = bytes
        .windows(name.len())
        .enumerate()
        .filter(|(_, w)| *w == name)
        .map(|(at, _)| at)
        .collect();
    // The name also appears inside stored XML only when stored, never deflated.
    (found[found.len() - 1] - 46, found[0] - 30)
}

#[test]
fn a_part_must_be_what_the_directory_says() {
    let plain = memo::memo();
    let (central, local) = headers(&plain);
    let damaged = "a part of the file is damaged";
    // The declared size and checksum, stated alike in both headers.
    for (in_central, in_local) in [(24, 22), (16, 14)] {
        let mut bytes = plain.clone();
        bytes[central + in_central] ^= 1;
        bytes[local + in_local] ^= 1;
        assert_eq!(limited(&bytes, Limits::default()), damaged);
    }
    let mut bytes = plain.clone();
    bytes[local + 14] ^= 1;
    assert_eq!(limited(&bytes, Limits::default()), damaged);
}

#[test]
fn a_bomb_is_stopped_by_what_it_inflates_to() {
    let body = memo::paragraph(&memo::run(&" ".repeat(3 * 1024 * 1024)));
    let mut bytes = memo::with(&body, "");
    let (central, local) = headers(&bytes);
    // Both headers now claim a small part.
    bytes[central + 24..central + 28].copy_from_slice(&100u32.to_le_bytes());
    bytes[local + 22..local + 26].copy_from_slice(&100u32.to_le_bytes());
    let limits = Limits {
        part: 1024 * 1024,
        ..Limits::default()
    };
    assert_eq!(
        limited(&bytes, limits),
        "a part of the file is too large to edit"
    );
}

#[test]
fn xml_that_could_be_read_two_ways_is_refused() {
    let bad = "a part of the file isn't well-formed XML";
    let w = memo::W;
    let root =
        |inner: &str| format!("<w:document xmlns:w=\"{w}\"><w:body>{inner}</w:body></w:document>");
    let many: String = (0..2000).map(|n| format!(" a{n}=\"\"")).collect();
    for (document, why) in [
        (
            format!("<!DOCTYPE x>{}", root("")),
            "a part of the file holds a DTD",
        ),
        (root("<w:p>"), bad),
        (root("<q:p/>"), bad),
        (root("<w:p a=\"1\" a=\"2\"/>"), bad),
        (root("<w:p a=1/>"), bad),
        // Names that XML doesn't allow.
        (root("<w:+p/>"), bad),
        (root("<w:s\u{7f}./>"), bad),
        (root("<w:1/>"), bad),
        (root("<w:/>"), bad),
        (root("<w:a:p/>"), bad),
        (root("<w:p +a=\"1\"/>"), bad),
        (root("<w:p a=\"<\"/>"), bad),
        (root("&unknown;"), bad),
        (root("&#0;"), bad),
        (root("\u{1}"), bad),
        (root(&format!("<w:p{many}/>")), bad),
        (root("") + "<w:document xmlns:w=\"x\"/>", bad),
        (
            format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?>{}", root("")),
            "a part of the file isn't UTF-8",
        ),
    ] {
        let mut parts = unzip(&memo::memo());
        parts
            .iter_mut()
            .find(|p| p.0 == "word/document.xml")
            .unwrap()
            .1 = document.into_bytes();
        let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        assert_eq!(limited(&zip(&parts), Limits::default()), why);
    }
}

/// The smallest value of a limit at which one edit of a new document works.
fn smallest(bytes: &[u8], edit: &Edit, limits: impl Fn(u64) -> Limits) -> u64 {
    let works = |value| {
        let document = Document::open(Format::Docx, bytes, limits(value));
        document
            .and_then(|d| d.apply(std::slice::from_ref(edit)))
            .is_ok()
    };
    let (mut low, mut high) = (0, 1 << 20);
    while low + 1 < high {
        let middle = (low + high) / 2;
        if works(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

#[test]
fn each_call_on_a_document_has_the_limits_to_itself() {
    let bytes = memo::memo();
    let edit = word(&bytes, memo::TITLE, "plan", "goal");
    let nodes = |value: u64| Limits {
        nodes: value as usize,
        ..Limits::default()
    };
    let total = |value| Limits {
        total: value,
        ..Limits::default()
    };
    let needed = [
        nodes(smallest(&bytes, &edit, nodes)),
        total(smallest(&bytes, &edit, total)),
    ];
    for limits in needed {
        let document = Document::open(Format::Docx, &bytes, limits).unwrap();
        for _ in 0..3 {
            document.outline().unwrap();
            document.apply(std::slice::from_ref(&edit)).unwrap();
        }
    }
}

/// `bytes` with `extra` put in front of the second entry, offsets moved along.
fn with_gap(bytes: &[u8], extra: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let at = archive.by_index_raw(1).unwrap().header_start() as usize;
    let mut made = [&bytes[..at], extra, &bytes[at..]].concat();
    let end = made.len() - 22;
    let add = |made: &mut Vec<u8>, field: usize| {
        let value = u32::from_le_bytes(made[field..field + 4].try_into().unwrap());
        if value as usize >= at {
            let moved = value + extra.len() as u32;
            made[field..field + 4].copy_from_slice(&moved.to_le_bytes());
        }
    };
    add(&mut made, end + 16);
    let mut record = u32::from_le_bytes(made[end + 16..end + 20].try_into().unwrap()) as usize;
    while made[record..].starts_with(b"PK\x01\x02") {
        add(&mut made, record + 42);
        let length = |i: usize| usize::from(u16::from_le_bytes([made[i], made[i + 1]]));
        record += 46 + length(record + 28) + length(record + 30) + length(record + 32);
    }
    made
}

/// An entry the directory doesn't list would survive an edit unseen.
#[test]
fn a_hidden_local_header_between_entries_refuses_an_edit() {
    let plain = memo::memo();
    let hidden = with_gap(&plain, b"PK\x03\x04 a second document");
    let edit = word(&hidden, memo::TITLE, "plan", "goal");
    let why = apply(Format::Docx, &hidden, std::slice::from_ref(&edit))
        .unwrap_err()
        .0;
    assert_eq!(
        why,
        "the package holds bytes that could be read as another entry"
    );
    assert_eq!(apply(Format::Docx, &hidden, &[]).unwrap().bytes, hidden);
    // Other bytes there are carried along.
    let padded = with_gap(&plain, b"padding");
    apply(Format::Docx, &padded, &[edit]).unwrap();
}
