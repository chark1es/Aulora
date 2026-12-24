//! Which stored results an edit of `Data!A1` drops, and which it leaves.

mod common;
mod fixtures;

use aulora_documents::{CellContent, Document, Format, Limits};
use common::*;
use fixtures::workbook::{self, Book, formula as cell, number, row, sheet, text as words};

/// A table over `Data!C1:D3`.
fn sales() -> String {
    format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"Sales\" displayName=\"Sales\" ref=\"C1:D3\">\
         <tableColumns count=\"2\"><tableColumn id=\"1\" name=\"Qty\"/><tableColumn id=\"2\" name=\"Price\"/>\
         </tableColumns></table>",
        workbook::S
    )
}

/// `Data!A1` and these formulas in column A of `Calc`, from row 1, each with a
/// stored result. `Data` also holds the table.
fn calc(formulas: &[&str], names: &str) -> Vec<u8> {
    let data = [
        row(
            1,
            &[
                number("A1", 1.0),
                number("B1", 1.0),
                words("C1", "Qty"),
                words("D1", "Price"),
            ],
        ),
        row(2, &[number("C2", 2.0), number("D2", 3.0)]),
        row(5, &[number("A5", 1.0)]),
    ]
    .concat();
    let rows: String = formulas
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let at = i as u32 + 1;
            let f = f
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            row(at, &[cell(&format!("A{at}"), &f, 7.0)])
        })
        .collect();
    let mut book = Book::new(vec![
        ("Data", sheet("", &data, "")),
        ("Calc", sheet("", &rows, "")),
        ("Other Sheet", sheet("", &row(1, &[number("A1", 5.0)]), "")),
    ]);
    book.workbook = format!("<definedNames>{names}</definedNames>");
    book.parts.extend([
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            fixtures::relationships(&[("rId1", "table", "../tables/table1.xml")]),
        ),
        ("xl/tables/table1.xml", sales()),
    ]);
    book.types.push((
        "xl/tables/table1.xml",
        format!("{}.spreadsheetml.table+xml", fixtures::MAIN),
    ));
    book.build()
}

/// Which of the formulas lose their result when `Data!{cell}` changes.
fn dropped(bytes: &[u8], cell: &str) -> Vec<usize> {
    let edit = set(bytes, "Data", cell, CellContent::Number(99.0));
    let done = apply(Format::Xlsx, bytes, &[edit]).unwrap();
    let found = uncached(&done.bytes);
    let rows = found.iter().filter_map(|a| a.strip_prefix("Calc!A"));
    rows.map(|r| r.parse().unwrap()).collect()
}

/// Each case is a formula and whether changing `Data!A1` can change it.
fn judge(cases: &[(&str, bool)], names: &str) {
    let formulas: Vec<&str> = cases.iter().map(|c| c.0).collect();
    let found = dropped(&calc(&formulas, names), "A1");
    let wrong: Vec<String> = cases
        .iter()
        .enumerate()
        .filter(|(i, c)| found.contains(&(i + 1)) != c.1)
        .map(|(_, c)| format!("{} should{} be dropped", c.0, if c.1 { "" } else { " not" }))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn references_reach_across_sheets_ranges_and_whole_lines() {
    judge(
        &[
            ("Data!A1", true),
            ("data!$A$1+1", true),
            ("'Data'!A1", true),
            ("Data!B1", false),
            ("SUM(Data!A1:B9)", true),
            ("SUM(Data!B2:D9)", false),
            ("SUM(Data!A:A)", true),
            ("SUM(Data!B:D)", false),
            ("SUM(Data!1:1)", true),
            ("SUM(Data!2:9)", false),
            ("SUM(Data:Calc!B9)", false),
            // The span takes in `Calc!A1`, which itself depends.
            ("SUM(Data:Calc!A1)", true),
            ("SUM('Other Sheet'!A1,1)", false),
            ("A1+1", true),
            ("A2+1", true),
            ("SUM(B1:B9)*LOG10(100)", false),
            ("IF(TRUE,\"Data!A1\",2)", false),
            ("SUM(Data!B1 Data!A1:C3)", true),
            ("1+2", false),
        ],
        "",
    );
}

#[test]
fn a_span_of_sheets_includes_those_between() {
    judge(
        &[
            ("SUM(Data:Calc!A1)", true),
            ("SUM('Calc:Other Sheet'!A2)", false),
        ],
        "",
    );
}

#[test]
fn names_and_tables_are_followed() {
    let names = "<definedName name=\"Rate\">Data!$A$1</definedName>\
        <definedName name=\"Twice\">Rate*2</definedName>\
        <definedName name=\"Away\">Data!$B$1</definedName>\
        <definedName name=\"Moving\">Data!A1</definedName>\
        <definedName name=\"Loop\">Loop+1</definedName>\
        <definedName name=\"Grown\">OFFSET(Data!$B$1,0,0)</definedName>\
        <definedName name=\"Mine\" localSheetId=\"1\">Data!$A$1</definedName>\
        <definedName name=\"Mine\">Data!$B$1</definedName>";
    judge(
        &[
            ("Rate", true),
            ("Twice+1", true),
            ("Away", false),
            ("Moving", true),
            ("Loop", true),
            ("Grown", true),
            ("Mine", true),
            ("Missing+1", true),
        ],
        names,
    );
    let formulas = [
        "SUM(Sales[Qty])",
        "SUM(Sales[[#Headers],[Price]])",
        "SUM(Sales[#All])",
        "Sales",
    ];
    let bytes = calc(&formulas, "");
    assert_eq!(dropped(&bytes, "C2"), [1, 3, 4]);
    assert_eq!(dropped(&bytes, "D2"), [2, 3, 4]);
    assert_eq!(dropped(&bytes, "A1"), [] as [usize; 0]);
}

#[test]
fn what_cannot_be_known_is_taken_to_depend() {
    judge(
        &[
            ("INDIRECT(\"B1\")", true),
            ("OFFSET(Data!B1,0,0)", true),
            ("NOW()", true),
            ("RAND()*0", true),
            ("MYADDIN(1)", true),
            ("_xll.THING(1)", true),
            ("[1]Sheet1!A1", true),
            ("'[1]Sheet 1'!A1", true),
            ("Nowhere!A1", true),
            ("SUM(Data!B1:INDEX(Data!B1:B9,2))", true),
            ("SUM(Data!B1#)", true),
            ("GETPIVOTDATA(\"x\",Data!B1)", true),
            ("cmd|' /c calc'!A1", true),
            // A reference to an unknown formula's cell follows it.
            ("A1*1", true),
            ("SUM(Data!B1:B9)", false),
        ],
        "",
    );
}

#[test]
fn sumif_reads_its_third_argument_at_the_size_of_its_first() {
    let bytes = calc(&["SUMIF(Data!B1:B9,\">0\",Data!A1)", "SUM(Data!A1)"], "");
    assert_eq!(dropped(&bytes, "A5"), [1]);
    let bytes = calc(
        &["LOOKUP(1,Data!B1:B9,Data!A1)", "AVERAGEIF(Data!B1:B9,1)"],
        "",
    );
    assert_eq!(dropped(&bytes, "A5"), [1]);
}

#[test]
fn shared_formulas_are_read_as_each_cell_means_them() {
    let shared = |at: &str, text: &str| format!("<c r=\"{at}\">{text}<v>1</v></c>");
    let rows = [
        row(
            1,
            &[
                number("A1", 1.0),
                shared("B1", "<f t=\"shared\" ref=\"B1:B3\" si=\"0\">A1*$A$5</f>"),
            ],
        ),
        row(
            2,
            &[
                number("A2", 2.0),
                shared("B2", "<f t=\"shared\" si=\"0\"/>"),
            ],
        ),
        row(
            3,
            &[
                number("A3", 3.0),
                shared("B3", "<f t=\"shared\" si=\"0\"/>"),
            ],
        ),
    ]
    .concat();
    let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    assert_eq!(content(&bytes, "Data", "B3"), formula("A3*$A$5"));
    let edit = set(&bytes, "Data", "A2", CellContent::Number(9.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(uncached(&done.bytes), ["Data!B2"]);
    // A child can be replaced; the master can't.
    let edit = set(&bytes, "Data", "B2", CellContent::Number(1.0));
    apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    let edit = set(&bytes, "Data", "B1", CellContent::Number(1.0));
    let why = apply(Format::Xlsx, &bytes, &[edit]).unwrap_err().0;
    assert_eq!(why, "other cells share this cell's formula");
}

#[test]
fn array_results_go_together_and_so_do_their_readers() {
    let rows = [
        row(
            1,
            &[
                number("A1", 1.0),
                "<c r=\"B1\"><f t=\"array\" ref=\"B1:B2\">A1:A2*2</f><v>2</v></c>".into(),
            ],
        ),
        row(2, &[number("A2", 2.0), number("B2", 4.0)]),
        row(3, &[formula_cell("A3", "B2+1"), formula_cell("B3", "A9")]),
    ]
    .concat();
    let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    let edit = set(&bytes, "Data", "A2", CellContent::Number(9.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    let cells = &sheets(&done.bytes)[0].cells;
    let cached = |at: &str| {
        cells
            .iter()
            .find(|c| c.address == at)
            .unwrap()
            .cached
            .clone()
    };
    assert_eq!(cached("B1"), None);
    assert!(
        !cells.iter().any(|c| c.address == "B2"),
        "the spilled result stayed"
    );
    assert_eq!(cached("A3"), None);
    assert_eq!(cached("B3"), Some(CellContent::Number(1.0)));
    for at in ["B1", "B2"] {
        let edit = set(&bytes, "Data", at, CellContent::Number(0.0));
        let why = apply(Format::Xlsx, &bytes, &[edit]).unwrap_err().0;
        assert_eq!(
            why,
            "the cell is part of an array, data table or spilled formula"
        );
    }
}

fn formula_cell(at: &str, text: &str) -> String {
    cell(at, text, 1.0)
}

/// A long chain of formulas, each also reading the whole column above it.
#[test]
fn a_long_chain_is_followed_without_quadratic_work() {
    let count = 20_000;
    let mut rows = row(1, &[number("A1", 1.0)]);
    for at in 2..=count {
        let text = format!("A{}+SUM($A$1:A{})", at - 1, at - 1);
        rows += &row(at, &[cell(&format!("A{at}"), &text, 1.0)]);
    }
    let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    let started = std::time::Instant::now();
    let edit = set(&bytes, "Data", "A1", CellContent::Number(2.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(uncached(&done.bytes).len(), count as usize - 1);
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// Past the budget of references, formulas are taken to depend rather than not.
#[test]
fn running_out_of_reference_budget_drops_more_never_less() {
    let bytes = calc(&["SUM(Data!B1)", "SUM(Data!B2)", "SUM(Data!B3)"], "");
    let limits = Limits {
        references: 1,
        ..Limits::default()
    };
    let document = Document::open(Format::Xlsx, &bytes, limits).unwrap();
    let edit = set(&bytes, "Data", "A1", CellContent::Number(9.0));
    let done = document.apply(&[edit]).unwrap();
    assert_eq!(uncached(&done.bytes), ["Calc!A2", "Calc!A3"]);
}

/// Cells an array can change that the sheet doesn't list: past a spill that
/// may grow, or missing from an array's range.
#[test]
fn readers_of_cells_an_array_may_fill_are_taken_to_depend() {
    let array = |at: &str, attributes: &str, range: &str| {
        format!("<c r=\"{at}\"{attributes}><f t=\"array\" ref=\"{range}\">A1:A2</f><v>1</v></c>")
    };
    for (first, reads, dropped) in [
        (array("B1", " cm=\"1\"", "B1:B2"), "B9", true),
        (array("B1", "", "B1:B2"), "B9", false),
        (array("B1", "", "B1:B2"), "B2", true),
    ] {
        let rows = [
            row(1, &[number("A1", 1.0), first, cell("D1", reads, 1.0)]),
            row(3, &[number("A3", 1.0)]),
        ]
        .concat();
        let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
        let edit = set(&bytes, "Data", "A3", CellContent::Number(9.0));
        let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
        let found = uncached(&done.bytes).contains(&"Data!D1".to_owned());
        assert_eq!(found, dropped, "{reads}");
    }
}

/// LOOKUP reads its result at the size of what it searches, in either
/// direction, however small the result is written.
#[test]
fn lookup_reads_its_result_at_the_size_of_what_it_searches() {
    let down = calc(&["LOOKUP(Data!D1,Data!A1:A6,Data!B1)"], "");
    assert_eq!(dropped(&down, "B3"), [1]);
    assert_eq!(dropped(&down, "B9"), [] as [usize; 0]);
    let across = calc(&["LOOKUP(1,Data!A1:F1,Data!H4)"], "");
    for at in ["M4", "H9"] {
        assert_eq!(dropped(&across, at), [1], "{at}");
    }
    assert_eq!(dropped(&across, "N4"), [] as [usize; 0]);
}

#[test]
fn a_formula_element_with_no_text_is_not_known() {
    for empty in ["<f></f>", "<f/>", "<f> </f>"] {
        let cells = row(
            1,
            &[
                format!("<c r=\"B1\">{empty}<v>7</v></c>"),
                number("C1", 1.0),
            ],
        );
        let bytes = Book::new(vec![("Data", sheet("", &cells, ""))]).build();
        let edit = set(&bytes, "Data", "C1", CellContent::Number(2.0));
        let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
        assert_eq!(uncached(&done.bytes), ["Data!B1"], "{empty}");
    }
}

/// A spill that is blocked stores `#SPILL!`; clearing what blocks it changes
/// that though the formula reads nothing on this sheet.
#[test]
fn a_blocked_spill_loses_its_result() {
    let spill =
        "<c r=\"A1\" t=\"e\" cm=\"1\"><f t=\"array\" ref=\"A1\">Data!A1:A3</f><v>#SPILL!</v></c>";
    let blocked = [
        row(1, &[spill.into()]),
        row(2, &[words("A2", "in the way")]),
    ]
    .concat();
    let data: String = (1..=3)
        .map(|n| row(n, &[number(&format!("A{n}"), 1.0)]))
        .collect();
    let bytes = Book::new(vec![
        ("Data", sheet("", &data, "")),
        ("Calc", sheet("", &blocked, "")),
    ])
    .build();
    let edit = set(&bytes, "Calc", "A2", CellContent::Empty);
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(uncached(&done.bytes), ["Calc!A1"]);
}
