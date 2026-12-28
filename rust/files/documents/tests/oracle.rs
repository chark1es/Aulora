//! Writes the M0d edits to `AULORA_DOCUMENTS_OUT` for the independent checks.
//! See `oracle/`.

mod common;
mod fixtures;

use aulora_documents::{
    Align, Applied, CellContent, CellFormat, Edit, Format, Geometry, Horizontal, Line, ListItem,
    ListKind, Paint, SheetEdit, SlideEdit, TextFormat, WordEdit, blank,
};
use common::*;
use fixtures::{cases, deck, memo, part, show, stale, unzip, workbook, zip};
use serde_json::{Value, json};
use std::path::PathBuf;

fn put(
    root: &std::path::Path,
    name: &str,
    kind: &str,
    before: &[u8],
    done: &Applied,
    mut said: Value,
) {
    said["added"] = done.added.clone().into();
    let case = cases::Case {
        kind,
        before,
        after: &done.bytes,
        changed: &done.changed,
        removed: &done.removed,
        said,
    };
    cases::write(root, name, &case);
}

/// The budget with `B7` set and the old result left in place, which LibreOffice
/// must show as 50 until it recalculates. Without this a reading of 60 could
/// come from a load that recalculated by itself.
fn control(before: &[u8]) -> Applied {
    let sheet = "xl/worksheets/sheet1.xml";
    let edited = part(before, sheet).replace("<v>10</v>", "<v>12</v>");
    let mut parts = unzip(before);
    parts.iter_mut().find(|p| p.0 == sheet).unwrap().1 = edited.into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    Applied {
        bytes: zip(&parts),
        changed: vec![sheet.into()],
        removed: Vec::new(),
        added: Vec::new(),
        stale_caches: Vec::new(),
    }
}

#[test]
#[ignore = "writes to AULORA_DOCUMENTS_OUT"]
fn write_cases() {
    let root = std::env::var("AULORA_DOCUMENTS_OUT").expect("AULORA_DOCUMENTS_OUT");
    let root = PathBuf::from(root);
    spreadsheets(&root);
    stale_controls(&root);
    smoke(&root);
    blanks(&root);
    structure(&root);
    slides(&root);
    forms(&root);
}

fn spreadsheets(root: &std::path::Path) {
    let budget = workbook::budget();
    let edit = set(&budget, "Costs", "B7", CellContent::Number(12.0));
    let done = apply(Format::Xlsx, &budget, &[edit]).unwrap();
    let probe = json!({"sheet": "Summary", "cell": "B2", "value": 60.0});
    let said =
        json!({"probe": probe, "expect": {"sheet": "Costs", "cell": "B7", "value": {"n": 12.0}}});
    put(root, "budget", "xlsx", &budget, &done, said);

    let stale = json!({"sheet": "Summary", "cell": "B2", "value": 60.0, "stored": 50.0});
    let said = json!({"probe": stale, "stale": false,
        "expect": {"sheet": "Costs", "cell": "B7", "value": {"n": 12.0}}});
    put(
        root,
        "budget-control",
        "xlsx",
        &budget,
        &control(&budget),
        said,
    );
}

fn stale_controls(root: &std::path::Path) {
    for control in stale::controls() {
        let done = Applied {
            bytes: control.after,
            changed: vec!["xl/worksheets/sheet1.xml".into()],
            removed: Vec::new(),
            added: Vec::new(),
            stale_caches: Vec::new(),
        };
        let said = json!({"reported": [["Data", control.stale]],
            "expect": {"sheet": "Data", "cell": "A1", "value": {"n": control.input}}});
        put(root, control.name, "xlsx", &control.before, &done, said);
    }
}

/// One paragraph and one title.
fn smoke(root: &std::path::Path) {
    let memo = memo::memo();
    let edit = word(&memo, memo::PLAN, "three new", "four synthetic");
    let done = apply(Format::Docx, &memo, &[edit]).unwrap();
    put(
        root,
        "memo",
        "docx",
        &memo,
        &done,
        json!({"expect": {"text": "four synthetic"}}),
    );

    let deck = deck::deck();
    let change = change("Ridgeline review", 10, 16, "outlook");
    let edit = Edit::Slide {
        slide: 0,
        shape: 0,
        paragraph: 0,
        change,
    };
    let done = apply(Format::Pptx, &deck, &[edit]).unwrap();
    put(
        root,
        "deck",
        "pptx",
        &deck,
        &done,
        json!({"expect": {"text": "Ridgeline outlook"}}),
    );
}

/// New files with a first word or number in them, which LibreOffice has to open.
fn blanks(root: &std::path::Path) {
    let title = Edit::Slide {
        slide: 0,
        shape: 0,
        paragraph: 0,
        change: change("", 0, 0, "Ridgeline"),
    };
    let line = Edit::Word {
        paragraph: 0,
        change: change("", 0, 0, "Ridgeline"),
    };
    let new = |format| blank(format).unwrap();
    let cell = set(
        &new(Format::Xlsx),
        "Sheet1",
        "B2",
        CellContent::Number(12.0),
    );
    let text = json!({"text": "Ridgeline", "part": "word/document.xml",
        "paragraphs": ["Ridgeline"], "looks": [{"paragraph": "Ridgeline"}]});
    let looks = json!({"text": "Ridgeline",
        "looks": [{"slides": 1}, {"slide": 0, "text": "Ridgeline"}]});
    let value = json!({"sheet": "Sheet1", "cell": "B2", "value": {"n": 12.0}});
    let cases = [
        ("blank-word", Format::Docx, line, text),
        ("blank-slides", Format::Pptx, title, looks),
        ("blank-cells", Format::Xlsx, cell, value),
    ];
    for (name, format, edit, expect) in cases {
        let before = new(format);
        let done = apply(format, &before, &[edit]).unwrap();
        let said = json!({ "expect": expect });
        put(root, name, format.as_str(), &before, &done, said);
    }
}

/// Structural edits of one document, each made on what the last one left. What
/// LibreOffice must then show is written down here, not taken from the editor.
fn structure(root: &std::path::Path) {
    let part = "word/document.xml";
    let look = TextFormat {
        bold: Some(true),
        italic: Some(true),
        underline: Some(true),
        size: Some(40),
        color: Some("C00000".into()),
        font: Some("Liberation Serif".into()),
        ..TextFormat::default()
    };
    let title = "Ridgeline quarterly plan";
    let list = |kind| Some(ListItem { kind, level: 0 });
    let paragraph = |paragraph, seen: &str, align, list| WordEdit::FormatParagraph {
        paragraph,
        seen: seen.into(),
        style: None,
        align,
        list,
        no_list: false,
    };
    let steps = [
        (
            "format",
            WordEdit::FormatText {
                paragraph: 0,
                seen: title.into(),
                start: 10,
                end: 19,
                format: look,
                clear: false,
            },
            vec![title],
            json!([{"text": "quarterly", "bold": true, "italic": true, "underline": true,
                    "size": 20, "color": 0xC00000, "font": "Liberation Serif"},
                   {"text": "Ridgeline ", "bold": false, "italic": false}]),
        ),
        (
            "split",
            WordEdit::SplitParagraph {
                paragraph: 0,
                seen: title.into(),
                at: 14,
            },
            vec!["Ridgeline quar", "terly plan"],
            json!([{"text": "quar", "bold": true}, {"text": "terly", "bold": true},
                   {"text": " plan", "bold": false}]),
        ),
        (
            "center",
            paragraph(0, "Ridgeline quar", Some(Align::Center), None),
            vec!["Ridgeline quar", "terly plan"],
            json!([{"paragraph": "Ridgeline quar", "align": "CENTER"}]),
        ),
        (
            "number",
            paragraph(0, "Ridgeline quar", None, list(ListKind::Number)),
            vec!["Ridgeline quar", "terly plan"],
            json!([{"paragraph": "Ridgeline quar", "label": "1."}]),
        ),
        (
            "number-on",
            paragraph(1, "terly plan", None, list(ListKind::Number)),
            vec!["Ridgeline quar", "terly plan"],
            json!([{"paragraph": "terly plan", "label": "2."}]),
        ),
        (
            "bullet",
            paragraph(1, "terly plan", None, list(ListKind::Bullet)),
            vec!["Ridgeline quar", "terly plan"],
            json!([{"paragraph": "terly plan", "bullet": "\u{2022}"}]),
        ),
        (
            "table",
            WordEdit::InsertTable {
                paragraph: 1,
                seen: "terly plan".into(),
                rows: 2,
                columns: 3,
            },
            vec!["Ridgeline quar", "terly plan", "", "", "", "", "", ""],
            json!([{"table": 0, "rows": 2, "columns": 3}]),
        ),
        (
            "row",
            WordEdit::InsertRow {
                table: 0,
                seen: 2,
                row: 1,
            },
            vec![
                "Ridgeline quar",
                "terly plan",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
            ],
            json!([{"table": 0, "rows": 3, "columns": 3}]),
        ),
        (
            "column",
            WordEdit::RemoveColumn {
                table: 0,
                seen: 3,
                column: 0,
            },
            vec!["Ridgeline quar", "terly plan", "", "", "", "", "", ""],
            json!([{"table": 0, "rows": 3, "columns": 2}]),
        ),
    ];
    // The rest of the memo, which every step leaves as it is.
    let rest = [
        "We will open three new sites this year.",
        "Sites",
        "North site",
        "",
        "",
    ];
    let mut bytes = memo::memo();
    for (name, edit, starts, looks) in steps {
        let done = apply(Format::Docx, &bytes, &[Edit::WordStructure(edit)]).unwrap();
        let starts = starts.into_iter();
        let paragraphs: Vec<&str> = starts.chain(rest).collect();
        let expect = json!({"part": part, "paragraphs": paragraphs, "looks": looks,
            "text": "North site"});
        let name = format!("word-{name}");
        put(
            root,
            &name,
            "docx",
            &bytes,
            &done,
            json!({ "expect": expect }),
        );
        bytes = done.bytes;
    }
}

/// Structural edits of one presentation, each made on what the last one left,
/// with what LibreOffice must show written down here.
fn slides(root: &std::path::Path) {
    let red = || Paint::Solid {
        color: "CC0000".into(),
    };
    let was = Geometry {
        x: 500_000,
        y: 3_000_000,
        width: 2_000_000,
        height: 1_000_000,
        ..Geometry::default()
    };
    let to = Geometry {
        x: 900_000,
        y: 3_600_000,
        width: 1_800_000,
        height: 720_000,
        ..Geometry::default()
    };
    let steps = [
        (
            "place",
            SlideEdit::PlaceShape {
                slide: 0,
                shape: 10,
                seen: Some(was),
                geometry: to,
            },
            json!([{"titles": ["Ridgeline review", "Second", "Third"]},
                   {"slides": 3},
                   {"slide": 0, "shape": "Box", "box": [2500, 10000, 5000, 2000]}]),
        ),
        (
            "style",
            SlideEdit::StyleShape {
                slide: 0,
                shape: 10,
                fill: Some(red()),
                line: Some(Line {
                    paint: Some(red()),
                    width: Some(36_000),
                }),
            },
            json!([{"titles": ["Ridgeline review", "Second", "Third"]},
                   {"slide": 0, "shape": "Box", "fill": 0xCC0000, "line": [0xCC0000, 100]}]),
        ),
        (
            "format",
            SlideEdit::FormatText {
                slide: 0,
                text: 0,
                paragraph: 0,
                seen: "Ridgeline review".into(),
                start: 0,
                end: 9,
                format: TextFormat {
                    italic: Some(true),
                    size: Some(50),
                    ..TextFormat::default()
                },
                clear: false,
            },
            json!([{"titles": ["Ridgeline review", "Second", "Third"]},
                   {"slide": 0, "text": "Ridgeline", "italic": true, "size": 25},
                   {"slide": 0, "text": "review", "italic": false}]),
        ),
        (
            "copy",
            SlideEdit::DuplicateSlide { seen: 3, slide: 0 },
            json!([{"titles": ["Ridgeline review", "Ridgeline review", "Second", "Third"]},
                   {"slides": 4}, {"slide": 1, "text": "Ridgeline", "italic": true},
                   {"slide": 2, "text": "Second"},
                   {"slide": 1, "notes": "Say this."}]),
        ),
        (
            "move",
            SlideEdit::MoveSlide {
                seen: 4,
                from: 3,
                to: 0,
            },
            json!([{"titles": ["Third", "Ridgeline review", "Ridgeline review", "Second"]},
                   {"slides": 4}, {"slide": 0, "text": "Third"},
                   {"slide": 1, "text": "Ridgeline"}]),
        ),
        (
            "add",
            SlideEdit::AddSlide {
                seen: 4,
                at: 1,
                layout: 1,
            },
            json!([{"titles": ["Third", null, "Ridgeline review", "Ridgeline review", "Second"]},
                   {"slides": 5}, {"slide": 2, "text": "Ridgeline"},
                   {"slide": 0, "text": "Third"}]),
        ),
        (
            "remove",
            SlideEdit::RemoveSlide { seen: 5, slide: 2 },
            json!([{"titles": ["Third", null, "Ridgeline review", "Second"]},
                   {"slides": 4}, {"slide": 2, "text": "Ridgeline"},
                   {"slide": 3, "text": "Second"}]),
        ),
    ];
    let mut bytes = show::show();
    for (name, edit, looks) in steps {
        let done = apply(Format::Pptx, &bytes, &[Edit::SlideStructure(edit)]).unwrap();
        // Each step says what it changed in `looks`. The table's text is what
        // none of them may lose.
        let expect = json!({"looks": looks, "text": "North"});
        let name = format!("deck-{name}");
        put(
            root,
            &name,
            "pptx",
            &bytes,
            &done,
            json!({ "expect": expect }),
        );
        bytes = done.bytes;
    }
}

/// Edits of a workbook's form, each made on what the last one left. LibreOffice
/// works every formula out again: a stored result that was kept must be right.
fn forms(root: &std::path::Path) {
    let costs = || "Costs".to_owned();
    let steps = [
        (
            "rows",
            SheetEdit::InsertRows {
                sheet: costs(),
                rows: "3:4".into(),
            },
            json!([{"sheet": "Costs", "cell": "B5", "value": 200},
                   {"sheet": "Summary", "cell": "B2", "value": 50},
                   {"sheet": "Summary", "cell": "B3", "value": 600}]),
        ),
        (
            "format",
            SheetEdit::FormatCells {
                sheet: costs(),
                range: "B5:B6".into(),
                format: CellFormat {
                    number: Some("0.00".into()),
                    bold: Some(true),
                    fill: Some("FFEE00".into()),
                    align: Some(Horizontal::Center),
                    ..CellFormat::default()
                },
            },
            json!([{"sheet": "Costs", "cell": "B5", "shown": "200.00", "bold": true,
                    "fill": 0xFFEE00, "align": "CENTER"},
                   {"sheet": "Costs", "cell": "B2", "shown": "100", "bold": false}]),
        ),
        (
            "columns",
            SheetEdit::InsertColumns {
                sheet: costs(),
                columns: "A".into(),
            },
            json!([{"sheet": "Costs", "cell": "C5", "value": 200},
                   {"sheet": "Summary", "cell": "B3", "value": 600}]),
        ),
        (
            "rename",
            SheetEdit::RenameSheet {
                sheet: costs(),
                name: "Year's costs".into(),
            },
            json!([{"sheet": "Year's costs", "cell": "C5", "value": 200},
                   {"sheet": "Summary", "cell": "B2", "value": 50}]),
        ),
        (
            "remove",
            SheetEdit::RemoveRows {
                sheet: "Year's costs".into(),
                rows: "5".into(),
            },
            json!([{"sheet": "Summary", "cell": "B3", "value": 400},
                   {"sheet": "Summary", "cell": "B2", "value": 50}]),
        ),
        (
            "add",
            SheetEdit::AddSheet {
                name: "New".into(),
                at: 0,
            },
            json!([{"sheets": ["New", "Year's costs", "Summary"]},
                   {"sheet": "Summary", "cell": "B2", "value": 50}]),
        ),
        (
            "move",
            SheetEdit::MoveSheet {
                sheet: "Summary".into(),
                to: 0,
            },
            json!([{"sheets": ["Summary", "New", "Year's costs"]},
                   {"sheet": "Summary", "cell": "B2", "value": 50}]),
        ),
    ];
    let mut bytes = workbook::budget();
    for (name, edit, looks) in steps {
        let done = apply(Format::Xlsx, &bytes, &[Edit::SheetStructure(edit)]).unwrap();
        let name = format!("form-{name}");
        let said = json!({"expect": {"looks": looks}});
        put(root, &name, "xlsx", &bytes, &done, said);
        bytes = done.bytes;
    }
}
