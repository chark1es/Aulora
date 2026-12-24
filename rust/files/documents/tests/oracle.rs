//! Writes the M0d edits to `AULORA_DOCUMENTS_OUT` for the independent checks.
//! See `oracle/`.

mod common;
mod fixtures;

use aulora_documents::{Applied, CellContent, Edit, Format};
use common::*;
use fixtures::{cases, deck, memo, part, stale, unzip, workbook, zip};
use serde_json::{Value, json};
use std::path::PathBuf;

fn put(root: &std::path::Path, name: &str, kind: &str, before: &[u8], done: &Applied, said: Value) {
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
