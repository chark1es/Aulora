//! What formulas give before a save: the right result, or that it can't be told.

mod common;
mod fixtures;

use aulora_documents::{Calculated, CellContent, Document, Format, Limits, Outcome, Scope};
use common::*;
use fixtures::results::{DIFFERENT, RESULTS, book, wired};
use fixtures::workbook;

fn calculate(bytes: &[u8], scope: Scope) -> Vec<Calculated> {
    open(Format::Xlsx, bytes).calculate(scope).unwrap()
}

fn outcome(bytes: &[u8], cell: &str) -> Outcome {
    let all = calculate(bytes, Scope::Missing).into_iter();
    let mut found = all.filter(|c| c.cell == cell);
    found.next().unwrap_or_else(|| panic!("{cell}")).outcome
}

/// Whether an outcome is what the table says.
fn is(found: &Outcome, wanted: &str) -> bool {
    let Outcome::Value(value) = found else {
        return wanted == "~";
    };
    match value {
        CellContent::Number(number) => wanted
            .parse::<f64>()
            .is_ok_and(|w| (w - number).abs() <= w.abs() * 1e-12),
        CellContent::Text(text) => *wanted == format!("\"{text}\""),
        CellContent::Bool(on) => wanted == if *on { "TRUE" } else { "FALSE" },
        CellContent::Error(name) => wanted == name,
        _ => false,
    }
}

#[test]
fn each_formula_gives_what_it_should() {
    let found = calculate(&book(), Scope::Missing);
    assert_eq!(found.len(), RESULTS.len());
    let wrong: Vec<String> = found
        .iter()
        .zip(RESULTS)
        .filter(|(found, (_, wanted))| !is(&found.outcome, wanted))
        .map(|(found, (formula, wanted))| format!("{formula}: {:?}, not {wanted}", found.outcome))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A rule noted where it plays no part would excuse a wrong result.
#[test]
fn a_rule_is_noted_only_where_it_decides_the_result() {
    let found = calculate(&book(), Scope::Missing);
    let mut met = 0;
    for (cell, (formula, _)) in found.iter().zip(RESULTS) {
        let known = DIFFERENT.iter().find(|d| d.0 == *formula);
        let rules: Vec<&str> = known.map(|d| d.2).into_iter().collect();
        assert_eq!(cell.differs, rules, "{formula}");
        met += rules.len();
    }
    assert_eq!(met, DIFFERENT.len());
}

/// A result that rests on such a cell rests on its rules too.
#[test]
fn rules_follow_the_cells_that_are_read() {
    let formulas = [
        ("A1", "TRUE&amp;\"a\""),
        ("B1", "A1&amp;\"b\""),
        ("C1", "1+1"),
    ];
    let cells = formulas.map(|(at, f)| format!("<c r=\"{at}\"><f>{f}</f></c>"));
    let row = format!("<row r=\"1\">{}</row>", cells.concat());
    let bytes = workbook::Book::new(vec![("Data", workbook::sheet("", &row, ""))]).build();
    let found = calculate(&bytes, Scope::Missing);
    assert_eq!(
        found[1].outcome,
        Outcome::Value(CellContent::Text("TRUEab".into()))
    );
    assert_eq!(found[0].differs.len(), 1);
    assert_eq!(found[1].differs, found[0].differs);
    assert!(found[2].differs.is_empty());
}

#[test]
fn an_edited_workbook_shows_its_new_results() {
    let before = workbook::budget();
    assert!(calculate(&before, Scope::Missing).is_empty());
    let edit = set(&before, "Costs", "B7", CellContent::Number(12.0));
    let after = apply(Format::Xlsx, &before, &[edit]).unwrap().bytes;
    let found = calculate(&after, Scope::Missing);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].sheet.as_str(), found[0].cell.as_str()),
        ("Summary", "B2")
    );
    assert_eq!(found[0].outcome, Outcome::Value(CellContent::Number(60.0)));
    // All of them, the stored ones too.
    let all = calculate(&after, Scope::All);
    let value = |n| Outcome::Value(CellContent::Number(n));
    let outcomes: Vec<Outcome> = all.into_iter().map(|c| c.outcome).collect();
    assert_eq!(outcomes, [value(60.0), value(600.0)]);
}

#[test]
fn names_tables_and_circles() {
    let bytes = wired();
    let number = |n| Outcome::Value(CellContent::Number(n));
    // Neither the header nor the totals row is a table's data.
    assert_eq!(outcome(&bytes, "D1"), number(5.0));
    assert_eq!(outcome(&bytes, "B4"), number(5.0));
    // The name's cell is worked out first.
    assert_eq!(outcome(&bytes, "D3"), number(10.0));
    let circle = Outcome::Unknown("the formulas refer to each other in a circle");
    assert_eq!(outcome(&bytes, "D4"), circle);
    assert_eq!(outcome(&bytes, "D5"), circle);
    let missing = Outcome::Value(CellContent::Error("#NAME?".into()));
    assert_eq!(outcome(&bytes, "F5"), missing);
    assert!(matches!(outcome(&bytes, "C2"), Outcome::Unknown(_)));
}

#[test]
fn dates_from_1904_are_not_told() {
    let cell = |workbook: &str| {
        let row = "<row r=\"1\"><c r=\"A1\"><f>YEAR(1000)</f></c></row>";
        let mut book = workbook::Book::new(vec![("Data", workbook::sheet("", row, ""))]);
        book.workbook = workbook.into();
        outcome(&book.build(), "A1")
    };
    assert_eq!(cell(""), Outcome::Value(CellContent::Number(1902.0)));
    assert_eq!(
        cell("<workbookPr date1904=\"1\"/>"),
        Outcome::Unknown("the workbook counts dates from 1904")
    );
}

/// Each cell adds one to the one above: far deeper than calls could nest.
#[test]
fn a_long_chain_is_followed_and_too_much_work_is_given_up() {
    let mut rows = workbook::row(1, &[workbook::number("A1", 1.0)]);
    for at in 2..=50_000 {
        rows += &format!(
            "<row r=\"{at}\"><c r=\"A{at}\"><f>A{}+1</f></c></row>",
            at - 1
        );
    }
    let bytes = workbook::Book::new(vec![("Data", workbook::sheet("", &rows, ""))]).build();
    let found = calculate(&bytes, Scope::Missing);
    let last = &found[found.len() - 1];
    assert_eq!(last.outcome, Outcome::Value(CellContent::Number(50_000.0)));
    let limits = Limits {
        steps: 1_000,
        ..Limits::default()
    };
    let document = Document::open(Format::Xlsx, &bytes, limits).unwrap();
    let found = document.calculate(Scope::Missing).unwrap();
    let last = &found[found.len() - 1];
    assert_eq!(last.outcome, Outcome::Unknown("it takes too much work"));
}

#[test]
fn deep_and_broken_formulas_do_not_panic() {
    let nested = format!("{}1{}", "IF(TRUE,".repeat(120), ")".repeat(120));
    let signs = "-".repeat(4_000) + "1";
    let sums = ["A1"; 2_000].join("+");
    let open = "(".repeat(4_000);
    let made = [&nested, &signs, &sums, &open].map(String::as_str);
    let broken = ["SUM(", "{}", "#REF!+1", "A1:B2:C3", "IF()"];
    for formula in made.into_iter().chain(broken) {
        let row = format!("<row r=\"1\"><c r=\"B1\"><f>{formula}</f></c></row>");
        let bytes = workbook::Book::new(vec![("Data", workbook::sheet("", &row, ""))]).build();
        assert_eq!(calculate(&bytes, Scope::Missing).len(), 1, "{formula}");
    }
    let refused = open_document_calculate();
    assert_eq!(refused, "not a workbook");
}

fn open_document_calculate() -> &'static str {
    let memo = fixtures::memo::memo();
    let found = open(Format::Docx, &memo).calculate(Scope::All);
    found.unwrap_err().0
}
