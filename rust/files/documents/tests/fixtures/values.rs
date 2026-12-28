//! Writes workbooks of formulas with what the evaluator makes of each, for
//! LibreOffice to work out too: see `oracle/values.py`.

use crate::common::*;
use crate::fixtures::grammar::valid;
use crate::fixtures::results::{DIFFERENT, RESULTS, book};
use crate::fixtures::workbook::{Book, number, row, sheet, text};
use aulora_documents::{CellContent, Format, Outcome, Scope};
use rand::{SeedableRng, rngs::StdRng};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A result as `results.rs` writes it, for the oracle.
fn written(result: &str) -> Value {
    if let Some(text) = result.strip_prefix('"') {
        json!({ "s": text.trim_end_matches('"') })
    } else if result.starts_with('#') {
        json!({ "e": result })
    } else if let Ok(number) = result.parse::<f64>() {
        json!({ "n": number })
    } else {
        json!({ "b": result == "TRUE" })
    }
}

/// Where a result rests on a rule that LibreOffice doesn't follow, the oracle is
/// told what LibreOffice must show instead if that is written down, and
/// otherwise only how many such results there are.
fn put(name: &str, bytes: &[u8], sheet: &str, formulas: &[String]) {
    let root = std::env::var("AULORA_DOCUMENTS_OUT").expect("AULORA_DOCUMENTS_OUT");
    let folder = std::path::PathBuf::from(root).join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let found = open(Format::Xlsx, bytes).calculate(Scope::All).unwrap();
    assert_eq!(found.len(), formulas.len());
    let (mut values, mut untold) = (Vec::<Value>::new(), 0);
    let mut apart = BTreeMap::<&str, usize>::new();
    for (cell, formula) in found.iter().zip(formulas) {
        let said = match &cell.outcome {
            Outcome::Unknown(_) => {
                untold += 1;
                continue;
            }
            Outcome::Value(CellContent::Number(n)) => json!({ "n": n }),
            Outcome::Value(CellContent::Text(t)) => json!({ "s": t }),
            Outcome::Value(CellContent::Bool(b)) => json!({ "b": b }),
            Outcome::Value(CellContent::Error(e)) => json!({ "e": e }),
            other => panic!("{other:?}"),
        };
        let known = DIFFERENT.iter().find(|d| d.0 == formula);
        match (known, cell.differs.first()) {
            (Some((_, instead, _)), _) => {
                values.push(json!([cell.cell, formula, said, written(instead)]));
            }
            (None, Some(rule)) => *apart.entry(rule).or_default() += 1,
            (None, None) => values.push(json!([cell.cell, formula, said])),
        }
    }
    std::fs::write(folder.join("book.xlsx"), bytes).unwrap();
    let case = json!({"kind": "values", "file": "book.xlsx", "sheet": sheet,
        "values": values, "untold": untold, "apart": apart});
    std::fs::write(folder.join("parse.json"), case.to_string()).unwrap();
}

#[test]
#[ignore = "writes to AULORA_DOCUMENTS_OUT"]
fn write_the_table_of_results() {
    let formulas: Vec<String> = RESULTS.iter().map(|r| r.0.to_owned()).collect();
    put("values-table", &book(), "Results", &formulas);
}

/// Formulas nobody chose, over cells of each kind.
#[test]
#[ignore = "writes to AULORA_DOCUMENTS_OUT"]
fn write_random_formulas() {
    let mut random = StdRng::seed_from_u64(17);
    let formulas: Vec<String> = (0..3_000).map(|_| valid(&mut random).concat()).collect();
    let escaped = |f: &str| f.replace('&', "&amp;").replace('<', "&lt;");
    let data = [
        row(1, &[number("A1", 7.0)]),
        row(2, &[text("A2", "word"), number("B2", -2.5)]),
        row(3, &[number("A3", 0.5)]),
    ];
    let rows: String = (1u32..)
        .zip(&formulas)
        .map(|(at, f)| {
            format!(
                "<row r=\"{at}\"><c r=\"D{at}\"><f>{}</f></c></row>",
                escaped(f)
            )
        })
        .collect();
    let data = sheet("", &data.concat(), "");
    // The grammar's cells are this sheet's own, so the two share one.
    let own = merged(&data, &rows);
    let bytes = Book::new(vec![("Data", own)]).build();
    put("values-random", &bytes, "Data", &formulas);
}

/// Puts the formulas' cells at the end of the data's rows, and the other rows
/// after them.
fn merged(data: &str, rows: &str) -> String {
    let mut made = data.to_owned();
    let mut rest = String::new();
    for (at, line) in rows.split_inclusive("</row>").enumerate() {
        let cell = line
            .split_once('>')
            .and_then(|l| l.1.strip_suffix("</row>"))
            .unwrap();
        let open = format!("<row r=\"{}\">", at + 1);
        match made.find(&open) {
            Some(from) => {
                let end = from + made[from..].find("</row>").unwrap();
                made.insert_str(end, cell);
            }
            None => rest += line,
        }
    }
    made.replace("</sheetData>", &(rest + "</sheetData>"))
}
