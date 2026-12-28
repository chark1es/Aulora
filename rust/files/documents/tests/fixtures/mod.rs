//! Synthetic Office packages, built in code. Nothing here comes from a real
//! file. `aulora-files` builds its saves from these too.
#![allow(dead_code)]

pub mod cases;
pub mod deck;
pub mod grammar;
pub mod letter;
pub mod memo;
pub mod results;
pub mod shared;
pub mod show;
pub mod stale;
pub mod workbook;

use std::io::Write;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";
pub const LINK: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const MAIN: &str = "application/vnd.openxmlformats-officedocument";

pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        // Media is stored, as Office stores it, so both methods are covered.
        let method = if name.contains("/media/") {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The parts of a package by name, inflated by the `zip` crate.
pub fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut content).unwrap();
        let name = entry.name().unwrap().into_owned();
        found.push((name, content));
    }
    found
}

pub fn part(bytes: &[u8], name: &str) -> String {
    let found = unzip(bytes).into_iter().find(|p| p.0 == name);
    String::from_utf8(found.unwrap_or_else(|| panic!("{name}")).1).unwrap()
}

/// The names of the parts whose content differs or that only one side has.
pub fn differing(before: &[u8], after: &[u8]) -> Vec<String> {
    let (before, after) = (unzip(before), unzip(after));
    let other = |list: &[(String, Vec<u8>)], name: &str| {
        list.iter().find(|p| p.0 == name).map(|p| p.1.clone())
    };
    let changed = before
        .iter()
        .filter(|p| other(&after, &p.0).as_ref() != Some(&p.1));
    let added = after.iter().filter(|p| other(&before, &p.0).is_none());
    changed.chain(added).map(|p| p.0.clone()).collect()
}

/// A package: its content types, root relationship and parts.
pub fn package(
    main: &str,
    kind: &str,
    overrides: &[(&str, &str)],
    parts: &[(&str, String)],
) -> Vec<u8> {
    let own = format!("{MAIN}.{kind}.main+xml");
    let mut types = format!(
        "{DECLARATION}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Default Extension=\"png\" ContentType=\"image/png\"/>\
         <Override PartName=\"/{main}\" ContentType=\"{own}\"/>"
    );
    for (name, content) in overrides {
        types += &format!("<Override PartName=\"/{name}\" ContentType=\"{content}\"/>");
    }
    types += "</Types>";
    let root = relationships(&[("rId1", "officeDocument", main)]);
    let mut entries = vec![
        ("[Content_Types].xml", types.into_bytes()),
        ("_rels/.rels", root.into_bytes()),
    ];
    entries.extend(parts.iter().map(|(n, x)| (*n, x.clone().into_bytes())));
    let entries: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    zip(&entries)
}

/// A relationships part; each entry is an ID, a type's last word and a target.
pub fn relationships(entries: &[(&str, &str, &str)]) -> String {
    let mut made = format!(
        "{DECLARATION}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
    );
    for (id, kind, target) in entries {
        let kind = format!("{LINK}/{kind}");
        made += &format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/>");
    }
    made + "</Relationships>"
}

/// Bytes that stand for an image: not text, and the same every run.
pub fn picture() -> String {
    "PNG synthetic ".repeat(64)
}
