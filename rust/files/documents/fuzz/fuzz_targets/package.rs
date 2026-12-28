//! Packages around parts the fuzzer writes, and what must become of an edit.

use aulora_documents::{Edit, Format, Limits, Session};
use std::io::Write;

pub const OPEN: &str = "http://schemas.openxmlformats.org";
/// Stands between the parts of one input. XML has no way to write it.
#[allow(dead_code)]
pub const BETWEEN: char = '\u{1e}';

/// A relationships part: each one's ID, kind and target.
pub fn links(all: &[(&str, &str, &str)]) -> String {
    let each = all.iter().map(|(id, kind, target)| {
        format!(
            "<Relationship Id=\"{id}\" Type=\"{OPEN}/officeDocument/2006/relationships/{kind}\" \
             Target=\"{target}\"/>"
        )
    });
    format!(
        "<Relationships xmlns=\"{OPEN}/package/2006/relationships\">{}</Relationships>",
        each.collect::<String>()
    )
}

/// `kinds` ends the content type of each part after the common beginning. The
/// first is the main part.
pub fn package(kinds: &[(&str, &str)], parts: &[(&str, &str)]) -> Vec<u8> {
    let overrides = kinds.iter().map(|(name, kind)| {
        format!(
            "<Override PartName=\"/{name}\" ContentType=\"application/\
             vnd.openxmlformats-officedocument.{kind}+xml\"/>"
        )
    });
    let types = format!(
        "<Types xmlns=\"{OPEN}/package/2006/content-types\"><Default Extension=\"rels\" \
         ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>{}</Types>",
        overrides.collect::<String>()
    );
    let root = links(&[("rId1", "officeDocument", kinds[0].0)]);
    let own = [
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", root.as_str()),
    ];
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // Not compressed, which would take longer than what is tested.
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, text) in own.iter().chain(parts) {
        writer.start_file(*name, options).unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The edit is made and can be undone to the very bytes there were, or it is
/// refused for what is wrong with the file or the edit. The file has been read
/// already, so a result that can't be read, or reads as something else, is the
/// editor's own doing.
pub fn judge(format: Format, bytes: &[u8], edit: Edit) {
    let session = Session::open(format, bytes.to_vec(), Limits::default());
    let Ok(mut session) = session else { return };
    match session.apply(1, &[edit]) {
        Ok(_) => {
            session.undo();
            assert!(session.bytes() == bytes, "undoing gave another file");
        }
        Err(why) => {
            assert_ne!(why.0, "the edited file failed its check");
            assert_ne!(why.0, "a part of the file isn't well-formed XML");
        }
    }
}
