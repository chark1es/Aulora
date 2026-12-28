//! Any body of a Word document takes a structural edit or refuses it, and what
//! is written always passes the editor's own check: an edit that would damage a
//! document must be refused for a reason, not for having done it.
#![no_main]

mod package;

use aulora_documents::{
    Block, Document, Edit, Format, Limits, ListItem, ListKind, TextChange, TextFormat, WordEdit,
};
use libfuzzer_sys::fuzz_target;
use package::{OPEN, judge, package};

fn wrapped(body: &str) -> Vec<u8> {
    let document = format!(
        "<w:document xmlns:w=\"{OPEN}/wordprocessingml/2006/main\" \
         xmlns:mc=\"{OPEN}/markup-compatibility/2006\"><w:body>{body}</w:body></w:document>"
    );
    package(
        &[("d.xml", "wordprocessingml.document.main")],
        &[("d.xml", &document)],
    )
}

fn edit(kind: u8, at: usize, index: usize, seen: String, rows: usize) -> Edit {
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
    Edit::WordStructure(match kind % 12 {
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
        8 => WordEdit::InsertColumn {
            table: 0,
            seen: at,
            column: 0,
        },
        9 => WordEdit::RemoveColumn {
            table: 0,
            seen: at,
            column: 0,
        },
        10 => WordEdit::Link {
            paragraph,
            start: at.min(length),
            end: length.min(at + 3),
            seen,
            target: if rows.is_multiple_of(2) {
                "https://example.org/?a&b".into()
            } else {
                String::new()
            },
        },
        _ => {
            let start = at.min(length);
            let change = TextChange {
                seen,
                start,
                end: length.min(start + 1),
                text: " a & b".into(),
            };
            return Edit::Word { paragraph, change };
        }
    })
}

fuzz_target!(|data: &[u8]| {
    let [kind, at, index, body @ ..] = data else {
        return;
    };
    let Ok(body) = std::str::from_utf8(body) else {
        return;
    };
    let bytes = wrapped(body);
    let Ok(document) = Document::open(Format::Docx, &bytes, Limits::default()) else {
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
    judge(Format::Docx, &bytes, edit);
});
