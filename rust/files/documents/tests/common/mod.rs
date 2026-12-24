//! Shorthands for the editor's tests.
#![allow(dead_code)]

use aulora_documents::{
    Applied, CellContent, CellEdit, Document, Edit, Format, Limits, Outline, Paragraph, Refusal,
    Sheet, TextChange,
};

pub fn open(format: Format, bytes: &[u8]) -> Document<'_> {
    Document::open(format, bytes, Limits::default()).unwrap()
}

pub fn apply(format: Format, bytes: &[u8], edits: &[Edit]) -> Result<Applied, Refusal> {
    open(format, bytes).apply(edits)
}

pub fn paragraphs(bytes: &[u8]) -> Vec<Paragraph> {
    let Outline::Word(found) = open(Format::Docx, bytes).outline().unwrap() else {
        panic!("not a document");
    };
    found
}

pub fn sheets(bytes: &[u8]) -> Vec<Sheet> {
    let Outline::Sheets(found) = open(Format::Xlsx, bytes).outline().unwrap() else {
        panic!("not a workbook");
    };
    found
}

pub fn change(seen: &str, start: usize, end: usize, text: &str) -> TextChange {
    TextChange {
        seen: seen.into(),
        start,
        end,
        text: text.into(),
    }
}

/// Replace the first `from` in a paragraph of a document.
pub fn word(bytes: &[u8], paragraph: usize, from: &str, to: &str) -> Edit {
    let seen = paragraphs(bytes)[paragraph].text.clone();
    let at = seen.find(from).expect("text to replace");
    let start = seen[..at].chars().count();
    let change = change(&seen, start, start + from.chars().count(), to);
    Edit::Word { paragraph, change }
}

pub fn content(bytes: &[u8], sheet: &str, cell: &str) -> CellContent {
    let sheets = sheets(bytes);
    let sheet = sheets.iter().find(|s| s.name == sheet).expect("sheet");
    let found = sheet.cells.iter().find(|c| c.address == cell);
    found.map_or(CellContent::Empty, |c| c.content.clone())
}

/// Set a cell, having seen what it holds.
pub fn set(bytes: &[u8], sheet: &str, cell: &str, to: CellContent) -> Edit {
    Edit::Cell(CellEdit {
        sheet: sheet.into(),
        cell: cell.into(),
        seen: content(bytes, sheet, cell),
        content: to,
    })
}

pub fn formula(text: &str) -> CellContent {
    CellContent::Formula(text.into())
}

pub fn text(text: &str) -> CellContent {
    CellContent::Text(text.into())
}

/// The addresses, as `Sheet!A1`, of formula cells with no stored result.
pub fn uncached(bytes: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for sheet in sheets(bytes) {
        for cell in sheet.cells {
            let formula = matches!(
                cell.content,
                CellContent::Formula(_) | CellContent::Unreadable
            );
            if formula && cell.cached.is_none() {
                found.push(format!("{}!{}", sheet.name, cell.address));
            }
        }
    }
    found
}
