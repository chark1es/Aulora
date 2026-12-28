//! Random formulas against the editor's checker. The ones it accepts are
//! written for LibreOffice's parser to read: see `oracle/grammar.py`.

mod common;
mod fixtures;
#[path = "fixtures/values.rs"]
mod values;

use aulora_documents::{Document, Format, Limits};
use common::*;
use fixtures::grammar::{broken, valid};
use fixtures::workbook::{Book, number, row, sheet};
use rand::{SeedableRng, rngs::StdRng};
use std::collections::BTreeSet;

/// Broken formulas that LibreOffice must call syntax errors.
const CONTROLS: [&str; 6] = ["SUM(1+,2)", "IF(A1*,4,5)", "1+", "*1", "SUM(1+)", "A1+*2"];

fn data() -> Vec<u8> {
    let rows = row(1, &[number("A1", 1.0)]);
    Book::new(vec![("Data", sheet("", &rows, ""))]).build()
}

/// The formulas the editor accepts: every valid one, and some broken ones that
/// happen still to be formulas.
fn accepted() -> Vec<String> {
    let bytes = data();
    let document = Document::open(Format::Xlsx, &bytes, Limits::default()).unwrap();
    let takes = |text: &str| {
        let edit = set(&bytes, "Data", "B1", formula(text));
        document.apply(&[edit]).is_ok()
    };
    let mut random = StdRng::seed_from_u64(7);
    let mut found = BTreeSet::new();
    let mut refused = Vec::new();
    for _ in 0..1500 {
        let tokens = valid(&mut random);
        let text = tokens.concat();
        if takes(&text) {
            found.insert(text);
        } else {
            refused.push(text);
        }
        for _ in 0..3 {
            let text = broken(&mut random, &tokens).concat();
            // A formula starting `=` would have it taken off.
            if !text.starts_with('=') && takes(&text) {
                found.insert(text);
            }
        }
    }
    assert_eq!(refused, Vec::<String>::new(), "valid formulas were refused");
    found.into_iter().collect()
}

#[test]
fn every_formula_built_from_the_grammar_is_accepted() {
    assert!(accepted().len() > 1500);
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[test]
#[ignore = "writes to AULORA_DOCUMENTS_OUT"]
fn write_grammar_case() {
    let root = std::env::var("AULORA_DOCUMENTS_OUT").expect("AULORA_DOCUMENTS_OUT");
    let folder = std::path::PathBuf::from(root).join("grammar");
    std::fs::create_dir_all(&folder).unwrap();
    let found = accepted();
    let cell = |at: String, text: &str| format!("<c r=\"{at}\"><f>{}</f></c>", escaped(text));
    let rows: String = (1..=found.len().max(CONTROLS.len()))
        .map(|n| {
            let mut cells = vec![number(&format!("A{n}"), n as f64)];
            cells.extend(found.get(n - 1).map(|f| cell(format!("C{n}"), f)));
            cells.extend(CONTROLS.get(n - 1).map(|f| cell(format!("E{n}"), f)));
            row(n as u32, &cells)
        })
        .collect();
    let book = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    std::fs::write(folder.join("grammar.xlsx"), book).unwrap();
    let case = serde_json::json!({"kind": "grammar", "file": "grammar.xlsx",
        "accepted": found.len(), "controls": CONTROLS.len()});
    std::fs::write(folder.join("parse.json"), case.to_string()).unwrap();
}
