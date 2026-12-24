//! Results that must not survive an edit, and formulas that can't be read.

mod common;
mod fixtures;

use aulora_documents::{CellContent, CellEdit, Edit, Format};
use common::*;
use fixtures::workbook::{self, Book, formula as cell, number, row, sheet};

/// `Data` holds a table `T` over row 1 and 2 with these column names, and
/// `Calc!A1` holds `formula`. Whether changing `Data!{at}` drops its result.
fn table_drops(columns: &[&str], formula: &str, at: &str) -> bool {
    let listed: String = columns
        .iter()
        .enumerate()
        .map(|(i, name)| format!("<tableColumn id=\"{}\" name=\"{name}\"/>", i + 1))
        .collect();
    let last = char::from(b'A' + columns.len() as u8 - 1);
    let table = format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"T\" displayName=\"T\" ref=\"A1:{last}2\">\
         <tableColumns count=\"{}\">{listed}</tableColumns></table>",
        workbook::S,
        columns.len()
    );
    let mut book = Book::new(vec![
        ("Data", sheet("", &row(2, &[number("A2", 1.0)]), "")),
        ("Calc", sheet("", &row(1, &[cell("A1", formula, 1.0)]), "")),
    ]);
    book.parts.extend([
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            fixtures::relationships(&[("rId1", "table", "../tables/table1.xml")]),
        ),
        ("xl/tables/table1.xml", table),
    ]);
    let kind = format!("{}.spreadsheetml.table+xml", fixtures::MAIN);
    book.types.push(("xl/tables/table1.xml", kind));
    let bytes = book.build();
    let edit = set(&bytes, "Data", at, CellContent::Number(9.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    uncached(&done.bytes) == ["Calc!A1"]
}

#[test]
fn a_column_name_is_read_whole_and_a_doubtful_one_takes_the_table() {
    let odd: [(&[&str], &str, &str); 8] = [
        (&["Qty", "Price", "Qty,Price"], "SUM(T[[Qty,Price]])", "C2"),
        (&["Qty", "Price", "Qty:Price"], "SUM(T[[Qty:Price]])", "C2"),
        (&["A", " A"], "SUM(T[ A])", "B2"),
        (&["A", " A"], "SUM(T[[ A]])", "B2"),
        (&["Qty", "@Qty"], "SUM(T['@Qty])", "B2"),
        (&["Qty", "#Qty"], "SUM(T['#Qty])", "B2"),
        (&["Qty", "@Qty"], "SUM(T[['@Qty]])", "B2"),
        (&["a[1]", "b"], "SUM(T[a'[1']])", "A2"),
    ];
    let kept: Vec<&str> = odd
        .iter()
        .filter(|(columns, formula, at)| !table_drops(columns, formula, at))
        .map(|case| case.1)
        .collect();
    assert_eq!(kept, Vec::<&str>::new());
}

#[test]
fn an_unambiguous_column_still_narrows_the_table() {
    for formula in [
        "SUM(T[Qty])",
        "SUM(T[[Qty]])",
        "SUM(T[[#Headers],[Qty]])",
        "SUM(T[@Qty])",
        "SUM(T[@[Qty]])",
        "SUM(T[[#This Row], [qty]])",
    ] {
        let columns = ["Qty", "Price", "Tax"];
        assert!(!table_drops(&columns, formula, "B2"), "{formula}");
        assert!(table_drops(&columns, formula, "A2"), "{formula}");
    }
    let range = "SUM(T[[Qty]:[Price]])";
    assert!(table_drops(&["Qty", "Price", "Tax"], range, "B2"));
    assert!(!table_drops(&["Qty", "Price", "Tax"], range, "C2"));
}

fn array(at: &str, attributes: &str, range: &str, text: &str) -> String {
    format!("<c r=\"{at}\"{attributes}><f t=\"array\" ref=\"{range}\">{text}</f><v>1</v></c>")
}

/// The stale cells of a one-sheet workbook after `Data!{at}` is set.
fn dropped(rows: &str, at: &str) -> Vec<String> {
    let bytes = Book::new(vec![("Data", sheet("", rows, ""))]).build();
    let edit = set(&bytes, "Data", at, CellContent::Number(5.0));
    uncached(&apply(Format::Xlsx, &bytes, &[edit]).unwrap().bytes)
}

#[test]
fn an_array_formula_also_reads_areas_that_may_change() {
    // `B2` is in the first array's range and not listed.
    let rows = row(
        1,
        &[
            array("B1", "", "B1:B2", "A1:A2*2"),
            array("C1", "", "C1", "SUM(B2:B2)"),
            cell("D1", "C1+1", 1.0),
        ],
    );
    let found = dropped(&rows, "A2");
    assert!(
        found.contains(&"Data!C1".into()) && found.contains(&"Data!D1".into()),
        "{found:?}"
    );
    // A spill from `A1` could reach what the array in `C1` sums.
    let rows = [
        row(
            1,
            &[
                array("A1", " cm=\"1\"", "A1:A2", "H1:H2"),
                array("C1", "", "C1", "SUM(A5:A10)"),
            ],
        ),
        row(2, &[number("A2", 1.0)]),
    ]
    .concat();
    assert!(dropped(&rows, "H1").contains(&"Data!C1".into()));
}

/// An edit of `B2`, a shared child, prepared against an empty formula.
fn child_edit(master: &str) -> Result<(), &'static str> {
    let rows = [
        row(
            1,
            &[
                number("A1", 1.0),
                format!("<c r=\"B1\">{master}<v>1</v></c>"),
            ],
        ),
        row(
            2,
            &[
                number("A2", 2.0),
                "<c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>2</v></c>".into(),
            ],
        ),
    ]
    .concat();
    let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    let edit = Edit::Cell(CellEdit {
        sheet: "Data".into(),
        cell: "B2".into(),
        seen: CellContent::Formula(String::new()),
        content: CellContent::Number(1.0),
    });
    let applied = apply(Format::Xlsx, &bytes, &[edit]);
    applied.map(|_| ()).map_err(|r| r.0)
}

#[test]
fn a_cell_whose_formula_cannot_be_stated_cannot_be_edited() {
    let why = Err("the cell holds a formula this editor can't read");
    // No master for the group, and a master that can't be read at all.
    assert_eq!(child_edit("<f>1</f>"), why);
    assert_eq!(
        child_edit("<f t=\"shared\" si=\"0\" ref=\"B1:B2\">A1|2</f>"),
        why
    );
    for empty in ["<f></f>", "<f/>", "<f t=\"array\" ref=\"B2\"> </f>"] {
        let rows = row(2, &[format!("<c r=\"B2\">{empty}<v>2</v></c>")]);
        let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
        let edit = Edit::Cell(CellEdit {
            sheet: "Data".into(),
            cell: "B2".into(),
            seen: CellContent::Formula(if empty.contains("array") { " " } else { "" }.into()),
            content: CellContent::Number(1.0),
        });
        let got = apply(Format::Xlsx, &bytes, &[edit]).err().map(|r| r.0);
        assert!(got.is_some(), "{empty}");
    }
}

#[test]
fn a_shared_formula_is_shifted_whatever_surrounds_its_references() {
    let shared = |at: &str, f: &str| format!("<c r=\"{at}\">{f}<v>1</v></c>");
    for (master, child) in [
        (
            "SUM($A$1:INDEX($A$1:$A$2,ROW()))+1",
            "SUM($A$1:INDEX($A$1:$A$2,ROW()))+1",
        ),
        ("SUM(A1:INDEX(A1:A9,2))", "SUM(A2:INDEX(A2:A10,2))"),
        (
            "LOG10(A1)+Data!A1+SUM(A:A,1:1)",
            "LOG10(A2)+Data!A2+SUM(A:A,2:2)",
        ),
        ("'Q1:Q3'!A1&\"A1\"", "'Q1:Q3'!A2&\"A1\""),
    ] {
        let text = master.replace('&', "&amp;").replace('"', "&quot;");
        let master = format!("<f t=\"shared\" si=\"0\" ref=\"B1:B2\">{text}</f>");
        let rows = [
            row(1, &[shared("B1", &master)]),
            row(2, &[shared("B2", "<f t=\"shared\" si=\"0\"/>")]),
        ]
        .concat();
        let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
        assert_eq!(content(&bytes, "Data", "B2"), formula(child));
    }
}

/// Excel may read `_x0041_` in a formula as `A`, so what it refers to is open.
#[test]
fn a_formula_holding_a_character_code_is_not_trusted() {
    let rows = row(1, &[cell("B1", "LEN(\"_x0041_\")", 7.0), number("C1", 1.0)]);
    assert_eq!(dropped(&rows, "C1"), ["Data!B1"]);
    let bytes = Book::new(vec![("Data", sheet("", &rows, ""))]).build();
    let edit = set(&bytes, "Data", "D1", formula("\"_x0041_\""));
    let got = apply(Format::Xlsx, &bytes, &[edit]).err().map(|r| r.0);
    assert_eq!(
        got,
        Some("the formula holds a sequence Excel would read as a character")
    );
}

#[test]
fn an_item_that_is_not_known_takes_the_whole_table() {
    let columns = ["#Qty", "Price", "Other"];
    assert!(table_drops(&columns, "SUM(T[['#Qty]:[Price]])", "A2"));
    assert!(table_drops(&columns, "SUM(T[[#Qty],[Price]])", "A2"));
    assert!(table_drops(&columns, "SUM(T[[#Qty]:[Price]])", "C2"));
    // The known items still narrow.
    for item in ["#All", "#Data", "#Headers", "#Totals", "#This Row"] {
        let formula = format!("SUM(T[[{item}],[Price]])");
        assert!(!table_drops(&columns, &formula, "A2"), "{item}");
    }
}

/// A blocked spill shows `#SPILL!` until the way is clear, `cm` or not.
#[test]
fn an_array_that_says_it_is_blocked_loses_its_result() {
    let spill = "<c r=\"A1\" t=\"e\"><f t=\"array\" ref=\"A1\">Data!A1:A3</f><v>#SPILL!</v></c>";
    let blocked = [row(1, &[spill.into()]), row(2, &[number("A2", 1.0)])].concat();
    let data = row(1, &[number("A1", 1.0)]);
    let bytes = Book::new(vec![
        ("Data", sheet("", &data, "")),
        ("Calc", sheet("", &blocked, "")),
    ])
    .build();
    let edit = set(&bytes, "Calc", "A2", CellContent::Empty);
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(uncached(&done.bytes), ["Calc!A1"]);
}
