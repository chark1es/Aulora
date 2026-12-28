//! The acceptance corpus: edits of whole files, each with the pages it may
//! change. Every other page must look as it did, to the pixel.

use crate::common::*;
use crate::fixtures::{letter, show, unzip, workbook, zip};
use aulora_documents::{
    Align, CellContent, CellFormat, Edit, Format, Geometry, ListItem, ListKind, SheetEdit,
    SlideEdit, TextFormat, WordEdit,
};
use serde_json::json;
use std::collections::BTreeMap;

struct Case {
    name: &'static str,
    format: Format,
    before: Vec<u8>,
    edit: Edit,
    /// Pages that must look different, from zero.
    changed: Vec<usize>,
    /// For each page after the edit, the one before it that it must look like.
    like: Vec<Option<usize>>,
}

/// One edit that leaves the number of pages alone.
fn on(
    name: &'static str,
    format: Format,
    before: &[u8],
    edit: Edit,
    page: usize,
    of: usize,
) -> Case {
    let like = (0..of).map(|p| (p != page).then_some(p)).collect();
    Case {
        name,
        format,
        before: before.to_vec(),
        edit,
        changed: vec![page],
        like,
    }
}

fn letters() -> Vec<Case> {
    let before = letter::letter();
    let format = Format::Docx;
    let all = paragraphs(&before);
    let at = |text: &str| all.iter().position(|p| p.text == text).expect(text);
    let (first, last) = (at(letter::FIRST), at(letter::LAST));
    let structure = |edit| Edit::WordStructure(edit);
    let bold = TextFormat {
        bold: Some(true),
        color: Some("C00000".into()),
        ..TextFormat::default()
    };
    vec![
        on(
            "letter-text",
            format,
            &before,
            word(&before, first, "spring", "autumn"),
            0,
            3,
        ),
        on(
            "letter-cell",
            format,
            &before,
            word(&before, at("Inner two"), "two", "2"),
            1,
            3,
        ),
        on(
            "letter-format",
            format,
            &before,
            structure(WordEdit::FormatText {
                paragraph: last,
                seen: letter::LAST.into(),
                start: 4,
                end: 9,
                format: bold,
                clear: false,
            }),
            2,
            3,
        ),
        on(
            "letter-list",
            format,
            &before,
            structure(WordEdit::FormatParagraph {
                paragraph: last,
                seen: letter::LAST.into(),
                style: None,
                align: Some(Align::Right),
                list: Some(ListItem {
                    kind: ListKind::Number,
                    level: 0,
                }),
                no_list: false,
            }),
            2,
            3,
        ),
        on(
            "letter-row",
            format,
            &before,
            structure(WordEdit::InsertRow {
                table: 0,
                seen: 2,
                row: 1,
            }),
            1,
            3,
        ),
        on(
            "letter-table",
            format,
            &before,
            structure(WordEdit::InsertTable {
                paragraph: last,
                seen: letter::LAST.into(),
                rows: 2,
                columns: 2,
            }),
            2,
            3,
        ),
    ]
}

fn shows() -> Vec<Case> {
    let before = show::show();
    let format = Format::Pptx;
    let structure = |edit| Edit::SlideStructure(edit);
    let place = |x, y| Geometry {
        x,
        y,
        width: 2_000_000,
        height: 1_000_000,
        ..Geometry::default()
    };
    let title = Edit::Slide {
        slide: 1,
        shape: 0,
        paragraph: 0,
        change: change("Second", 0, 6, "Another"),
    };
    let moved = |name, edit, like: [Option<usize>; 3]| Case {
        name,
        format,
        before: before.clone(),
        edit: structure(edit),
        changed: Vec::new(),
        like: like.to_vec(),
    };
    let mut cases = vec![
        on("show-text", format, &before, title, 1, 3),
        on(
            "show-place",
            format,
            &before,
            structure(SlideEdit::PlaceShape {
                slide: 0,
                shape: 10,
                seen: Some(place(500_000, 3_000_000)),
                geometry: place(3_000_000, 3_100_000),
            }),
            0,
            3,
        ),
        moved(
            "show-move",
            SlideEdit::MoveSlide {
                seen: 3,
                from: 0,
                to: 2,
            },
            [Some(1), Some(2), Some(0)],
        ),
    ];
    let mut copied = moved(
        "show-copy",
        SlideEdit::DuplicateSlide { seen: 3, slide: 0 },
        [Some(0), Some(0), Some(1)],
    );
    copied.like.push(Some(2));
    cases.push(copied);
    let mut removed = moved(
        "show-remove",
        SlideEdit::RemoveSlide { seen: 3, slide: 1 },
        [Some(0), Some(2), None],
    );
    removed.like.pop();
    cases.push(removed);
    cases
}

/// The budget set to print across the page, so that the chart isn't cut in two.
fn budget() -> Vec<u8> {
    let mut parts = unzip(&workbook::budget());
    let sheet = parts.iter_mut().find(|p| p.0.ends_with("sheet1.xml"));
    let sheet = &mut sheet.unwrap().1;
    let text = String::from_utf8(std::mem::take(sheet)).unwrap();
    let wide = "<pageSetup orientation=\"landscape\"/><drawing";
    *sheet = text.replace("<drawing", wide).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

fn books() -> Vec<Case> {
    let before = budget();
    let format = Format::Xlsx;
    let mut value = on(
        "book-value",
        format,
        &before,
        set(&before, "Costs", "B7", CellContent::Number(12.0)),
        0,
        2,
    );
    // The other sheet reads the cell, and shows another total.
    value.changed.push(1);
    value.like[1] = None;
    let look = CellFormat {
        fill: Some("FFEE00".into()),
        bold: Some(true),
        ..CellFormat::default()
    };
    let look = Edit::SheetStructure(SheetEdit::FormatCells {
        sheet: "Summary".into(),
        range: "A1:B1".into(),
        format: look,
    });
    let rows = Edit::SheetStructure(SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: "5".into(),
    });
    // Nothing the summary shows is another number.
    vec![
        value,
        on("book-format", format, &before, look, 1, 2),
        on("book-rows", format, &before, rows, 0, 2),
    ]
}

/// Entries whose bytes must be the same in both files: all but the declared.
fn untouched(before: &[u8], after: &[u8], changed: &[String]) {
    let after: BTreeMap<String, Vec<u8>> = unzip(after).into_iter().collect();
    for (name, content) in unzip(before) {
        if !changed.contains(&name) {
            assert_eq!(after.get(&name), Some(&content), "{name}");
        }
    }
}

fn cases() -> Vec<Case> {
    [letters(), shows(), books()]
        .into_iter()
        .flatten()
        .collect()
}

#[test]
fn the_corpus_is_kept_by_no_edit_and_changed_only_where_it_says() {
    for case in cases() {
        let same = apply(case.format, &case.before, &[]).unwrap();
        assert!(same.bytes == case.before, "{}", case.name);
        let done = apply(case.format, &case.before, &[case.edit]).unwrap();
        let touched = [done.changed, done.removed].concat();
        untouched(&case.before, &done.bytes, &touched);
    }
}

#[test]
#[ignore = "writes to AULORA_PAGES_OUT"]
fn write_the_corpus() {
    let root = std::env::var("AULORA_PAGES_OUT").expect("AULORA_PAGES_OUT");
    for case in cases() {
        let folder = std::path::PathBuf::from(&root).join(case.name);
        std::fs::create_dir_all(&folder).unwrap();
        let done = apply(case.format, &case.before, &[case.edit]).unwrap();
        let kind = case.format.as_str();
        std::fs::write(folder.join(format!("before.{kind}")), &case.before).unwrap();
        std::fs::write(folder.join(format!("after.{kind}")), &done.bytes).unwrap();
        let said = json!({"kind": kind, "changed": case.changed, "like": case.like});
        std::fs::write(folder.join("pages.json"), said.to_string()).unwrap();
    }
}
