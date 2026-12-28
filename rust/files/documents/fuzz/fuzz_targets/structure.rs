//! Any body of a Word document takes a structural edit or refuses it, and what
//! is written always passes the editor's own check: an edit that would damage a
//! document must be refused for a reason, not for having done it.
#![no_main]

use aulora_documents::{
    Block, Document, Edit, Format, Limits, ListItem, ListKind, TextFormat, WordEdit,
};
use libfuzzer_sys::fuzz_target;
use std::io::Write;

fn package(body: &str) -> Vec<u8> {
    let open = "http://schemas.openxmlformats.org";
    let types = format!(
        "<Types xmlns=\"{open}/package/2006/content-types\"><Default Extension=\"rels\" \
         ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Override PartName=\"/d.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.\
         wordprocessingml.document.main+xml\"/></Types>"
    );
    let root = format!(
        "<Relationships xmlns=\"{open}/package/2006/relationships\"><Relationship Id=\"a\" \
         Type=\"{open}/officeDocument/2006/relationships/officeDocument\" Target=\"d.xml\"/>\
         </Relationships>"
    );
    let document = format!(
        "<w:document xmlns:w=\"{open}/wordprocessingml/2006/main\" \
         xmlns:mc=\"{open}/markup-compatibility/2006\"><w:body>{body}</w:body></w:document>"
    );
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, text) in [
        ("[Content_Types].xml", &types),
        ("_rels/.rels", &root),
        ("d.xml", &document),
    ] {
        writer.start_file(name, options).unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn edit(kind: u8, at: usize, index: usize, seen: String, rows: usize) -> WordEdit {
    let paragraph = index;
    let format = TextFormat {
        bold: Some(true),
        ..TextFormat::default()
    };
    let list = ListItem {
        kind: ListKind::Number,
        level: 1,
    };
    let length = seen.chars().count();
    match kind % 9 {
        0 => WordEdit::FormatText {
            paragraph,
            start: at.min(length),
            end: length,
            seen,
            format,
            clear: at.is_multiple_of(2),
        },
        1 => WordEdit::FormatParagraph {
            paragraph,
            seen,
            style: None,
            align: None,
            list: Some(list),
            no_list: false,
        },
        2 => WordEdit::SplitParagraph {
            paragraph,
            seen,
            at: at.min(length),
        },
        3 => WordEdit::JoinParagraphs { paragraph, seen },
        4 => WordEdit::RemoveParagraph { paragraph, seen },
        5 => WordEdit::InsertTable {
            paragraph,
            seen,
            rows: 2,
            columns: 2,
        },
        6 => WordEdit::InsertRow {
            table: 0,
            seen: rows,
            row: at,
        },
        7 => WordEdit::RemoveRow {
            table: 0,
            seen: rows,
            row: at,
        },
        _ => WordEdit::InsertColumn {
            table: 0,
            seen: at,
            column: 0,
        },
    }
}

fuzz_target!(|data: &[u8]| {
    let [kind, at, index, body @ ..] = data else {
        return;
    };
    let Ok(body) = std::str::from_utf8(body) else {
        return;
    };
    let bytes = package(body);
    let limits = Limits::default();
    let Ok(document) = Document::open(Format::Docx, &bytes, limits) else {
        return;
    };
    let (Ok(model), Ok(outline)) = (document.word(), document.outline()) else {
        return;
    };
    let aulora_documents::Outline::Word(paragraphs) = outline else {
        return;
    };
    let index = usize::from(*index) % paragraphs.len().max(1);
    let seen = paragraphs.get(index).map(|p| p.text.clone());
    let rows = model.blocks.iter().find_map(|b| match b {
        Block::Table(table) => Some(table.rows.len()),
        _ => None,
    });
    let edit = edit(
        *kind,
        usize::from(*at) % 12,
        index,
        seen.unwrap_or_default(),
        rows.unwrap_or_default(),
    );
    if let Err(why) = document.apply(&[Edit::WordStructure(edit)]) {
        assert_ne!(why.0, "the edited file failed its check");
    }
});
