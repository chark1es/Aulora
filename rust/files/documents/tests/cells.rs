//! Excel: how a cell is written, and every reason one can't be.

mod common;
mod fixtures;

use aulora_documents::{CellContent, CellEdit, Edit, Format};
use common::*;
use fixtures::workbook::{Book, formula as cell, number, row, sheet, text as words};
use fixtures::{MAIN, differing, part, relationships, workbook};

const SHEET: &str = "xl/worksheets/sheet1.xml";

fn one(before: &str, rows: &str, after: &str) -> Book {
    let mut book = Book::new(vec![("Data", sheet(before, rows, after))]);
    book.styles();
    book
}

fn put(bytes: &[u8], at: &str, to: CellContent) -> (Vec<u8>, String) {
    let done = apply(Format::Xlsx, bytes, &[set(bytes, "Data", at, to.clone())]).unwrap();
    assert_eq!(content(&done.bytes, "Data", at), to, "{at}");
    let xml = part(&done.bytes, SHEET);
    (done.bytes, xml)
}

fn refused(bytes: &[u8], at: &str, to: CellContent) -> &'static str {
    let edit = set(bytes, "Data", at, to);
    apply(Format::Xlsx, bytes, &[edit]).unwrap_err().0
}

#[test]
fn a_cell_keeps_its_style_and_takes_each_kind_of_value() {
    let rows = row(
        2,
        &["<c r=\"B2\" s=\"1\" t=\"s\" cm=\"1\"><v>0</v></c>".into()],
    );
    let mut book = one("<dimension ref=\"B2\"/>", &rows, "");
    book.shared_strings(&["shared by others"]);
    let bytes = book.build();
    for (to, written) in [
        (
            CellContent::Number(1.5),
            "<c r=\"B2\" s=\"1\"><v>1.5</v></c>",
        ),
        (
            CellContent::Bool(true),
            "<c t=\"b\" r=\"B2\" s=\"1\"><v>1</v></c>",
        ),
        (
            formula("SUM(A1:A2)"),
            "<c r=\"B2\" s=\"1\"><f>SUM(A1:A2)</f></c>",
        ),
        (
            text("=1 & <2>"),
            "<c t=\"inlineStr\" r=\"B2\" s=\"1\"><is><t>=1 &amp; &lt;2&gt;</t></is></c>",
        ),
        (
            text(" _x0041_\n"),
            "<is><t xml:space=\"preserve\"> _x005F_x0041_\n</t></is>",
        ),
        (CellContent::Empty, "<c r=\"B2\" s=\"1\"></c>"),
    ] {
        let (after, xml) = put(&bytes, "B2", to);
        assert!(xml.contains(written), "{xml}");
        assert_eq!(differing(&bytes, &after), [SHEET]);
        assert!(xml.contains("<dimension ref=\"B2\"/>"));
    }
}

#[test]
fn missing_cells_and_rows_are_made_in_order() {
    let rows = "<row r=\"2\" spans=\"2:3\" s=\"1\" customFormat=\"1\"><c r=\"B2\"><v>1</v></c></row>\
                <row r=\"4\"/>";
    let cols =
        "<dimension ref=\"B2\"/><cols><col min=\"5\" max=\"6\" width=\"9\" style=\"2\"/></cols>";
    let bytes = one(cols, rows, "").build();
    let edits: Vec<Edit> = ["E9", "D2", "A2", "C1", "B4", "A3", "F5"]
        .iter()
        .map(|at| set(&bytes, "Data", at, CellContent::Number(3.0)))
        .collect();
    let done = apply(Format::Xlsx, &bytes, &edits).unwrap();
    let xml = part(&done.bytes, SHEET);
    let expected = "<sheetData><row r=\"1\"><c r=\"C1\"><v>3</v></c></row>\
        <row r=\"2\" s=\"1\" customFormat=\"1\"><c r=\"A2\" s=\"1\"><v>3</v></c><c r=\"B2\"><v>1</v></c>\
        <c r=\"D2\" s=\"1\"><v>3</v></c></row><row r=\"3\"><c r=\"A3\"><v>3</v></c></row>\
        <row r=\"4\"><c r=\"B4\"><v>3</v></c></row><row r=\"5\"><c r=\"F5\" s=\"2\"><v>3</v></c></row>\
        <row r=\"9\"><c r=\"E9\" s=\"2\"><v>3</v></c></row></sheetData>";
    assert!(xml.contains(expected), "{xml}");
    assert!(xml.contains("<dimension ref=\"A1:F9\"/>"), "{xml}");
    let empty = one("", "", "").build();
    let empty_xml = part(&empty, SHEET).replace("<sheetData></sheetData>", "<sheetData/>");
    let empty = replaced(&empty, SHEET, &empty_xml);
    let (_, xml) = put(&empty, "B2", CellContent::Bool(false));
    assert!(
        xml.contains("<sheetData><row r=\"2\"><c r=\"B2\" t=\"b\"><v>0</v></c></row></sheetData>"),
        "{xml}"
    );
}

fn replaced(bytes: &[u8], name: &str, xml: &str) -> Vec<u8> {
    let mut parts = fixtures::unzip(bytes);
    parts.iter_mut().find(|p| p.0 == name).unwrap().1 = xml.as_bytes().to_vec();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    fixtures::zip(&parts)
}

#[test]
fn cells_without_addresses_are_read_but_not_shifted() {
    let bytes = one("", "<row><c><v>1</v></c><c><v>2</v></c></row>", "").build();
    assert_eq!(content(&bytes, "Data", "B1"), CellContent::Number(2.0));
    put(&bytes, "B1", CellContent::Number(3.0));
    let out_of_order = "the sheet's cells are out of order";
    let gap = one(
        "",
        "<row r=\"1\"><c r=\"B1\"><v>1</v></c><c><v>2</v></c></row>",
        "",
    )
    .build();
    let (_, xml) = put(&gap, "D1", CellContent::Number(1.0));
    assert!(xml.contains("<c r=\"D1\">"));
    let shifted = one(
        "",
        "<row r=\"1\"><c><v>1</v></c></row><row><c><v>2</v></c></row>",
        "",
    )
    .build();
    put(&shifted, "A3", CellContent::Number(1.0));
    let behind = one(
        "",
        &[row(2, &[number("A2", 1.0)]), row(1, &[])].concat(),
        "",
    )
    .build();
    let edit = Edit::Cell(CellEdit {
        sheet: "Data".into(),
        cell: "A1".into(),
        seen: CellContent::Empty,
        content: CellContent::Number(1.0),
    });
    assert_eq!(
        apply(Format::Xlsx, &behind, &[edit]).unwrap_err().0,
        out_of_order
    );
}

#[test]
fn merged_cells_and_protection_are_respected() {
    let rows = row(
        1,
        &[number("A1", 1.0), "<c r=\"C1\" s=\"2\"><v>1</v></c>".into()],
    );
    let bytes = one(
        "",
        &rows,
        "<mergeCells><mergeCell ref=\"A1:B2\"/></mergeCells>",
    )
    .build();
    let why = "the cell is hidden inside a merged range";
    assert_eq!(refused(&bytes, "B2", CellContent::Number(1.0)), why);
    put(&bytes, "A1", CellContent::Number(2.0));
    let locked = "the sheet is protected and the cell is locked";
    let protected = one(
        "",
        &rows,
        "<sheetProtection sheet=\"1\" password=\"CC1A\"/>",
    )
    .build();
    assert_eq!(refused(&protected, "A1", CellContent::Number(2.0)), locked);
    assert_eq!(refused(&protected, "Z9", CellContent::Number(2.0)), locked);
    put(&protected, "C1", CellContent::Number(2.0));
    let off = one("", &rows, "<sheetProtection sheet=\"0\"/>").build();
    put(&off, "A1", CellContent::Number(2.0));
    let plain = one("", &rows, "").build();
    let sharing = "<fileSharing userName=\"x\" reservationPassword=\"CC1A\"/><sheets>";
    let xml = part(&plain, "xl/workbook.xml").replace("<sheets>", sharing);
    let reserved = replaced(&plain, "xl/workbook.xml", &xml);
    assert_eq!(
        refused(&reserved, "A1", CellContent::Number(2.0)),
        "the workbook is protected"
    );
}

fn table_xml() -> String {
    format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"T\" displayName=\"T\" ref=\"A1:B4\" totalsRowCount=\"1\">\
         <tableColumns count=\"2\"><tableColumn id=\"1\" name=\"Item\" totalsRowLabel=\"Total\"/>\
         <tableColumn id=\"2\" name=\"Cost\"/></tableColumns></table>",
        workbook::S
    )
}

/// A workbook with a table with a totals row over `A1:B4`, a pivot table at
/// `E5:F7` with one page field, and a pivot cache over `A1:B3`.
fn tabled() -> Vec<u8> {
    let table = table_xml();
    let pivot = format!(
        "<pivotTableDefinition xmlns=\"{}\" name=\"P\" cacheId=\"1\">\
         <location ref=\"E5:F7\" rowPageCount=\"1\" colPageCount=\"1\"/></pivotTableDefinition>",
        workbook::S
    );
    let cache = format!(
        "<pivotCacheDefinition xmlns=\"{}\"><cacheSource type=\"worksheet\">\
         <worksheetSource ref=\"A1:B3\" sheet=\"Data\"/></cacheSource></pivotCacheDefinition>",
        workbook::S
    );
    let rows = row(2, &[words("A2", "Rent"), number("B2", 1.0)]);
    let mut book = one("", &rows, "");
    let links = relationships(&[
        ("rId1", "table", "../tables/table1.xml"),
        ("rId2", "pivotTable", "../pivotTables/pivotTable1.xml"),
    ]);
    book.parts.extend([
        ("xl/worksheets/_rels/sheet1.xml.rels", links),
        ("xl/tables/table1.xml", table),
        ("xl/pivotTables/pivotTable1.xml", pivot),
        ("xl/pivotCache/pivotCacheDefinition1.xml", cache),
    ]);
    book.links.push((
        "rId50",
        "pivotCacheDefinition",
        "pivotCache/pivotCacheDefinition1.xml",
    ));
    book.build()
}

#[test]
fn table_headers_totals_and_pivot_output_are_refused() {
    let bytes = tabled();
    let header = "a table's header must match its definition";
    assert_eq!(refused(&bytes, "B1", text("Price")), header);
    let total = "the table's definition sets that total";
    assert_eq!(refused(&bytes, "A4", text("Sum")), total);
    put(&bytes, "B4", CellContent::Number(1.0));
    let why = "the cell belongs to a pivot table";
    for at in ["E5", "F7", "E3"] {
        assert_eq!(refused(&bytes, at, CellContent::Number(1.0)), why, "{at}");
    }
    let edit = set(&bytes, "Data", "B2", CellContent::Number(5.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(
        done.stale_caches,
        ["xl/pivotCache/pivotCacheDefinition1.xml"]
    );
    assert_eq!(done.changed, [SHEET]);
    let edit = set(&bytes, "Data", "H9", CellContent::Number(5.0));
    assert!(
        apply(Format::Xlsx, &bytes, &[edit])
            .unwrap()
            .stale_caches
            .is_empty()
    );
}

#[test]
fn addresses_values_and_guards_are_checked() {
    let bytes = one("", &row(1, &[number("A1", 1.0)]), "").build();
    let one_cell = |sheet: &str, cell: &str, seen: CellContent, content: CellContent| {
        Edit::Cell(CellEdit {
            sheet: sheet.into(),
            cell: cell.into(),
            seen,
            content,
        })
    };
    let n = CellContent::Number;
    let why = |edits: &[Edit]| apply(Format::Xlsx, &bytes, edits).unwrap_err().0;
    let range = "the cell reference is out of range";
    for at in ["A0", "XFE1", "A1048577", "1A", "A1:B2", ""] {
        assert_eq!(
            why(&[one_cell("Data", at, CellContent::Empty, n(1.0))]),
            range,
            "{at}"
        );
    }
    assert_eq!(
        why(&[one_cell("No", "A1", n(1.0), n(2.0))]),
        "no such sheet"
    );
    let stale = "the cell changed since it was read";
    assert_eq!(why(&[one_cell("Data", "A1", n(2.0), n(3.0))]), stale);
    let twice = [
        one_cell("Data", "A1", n(1.0), n(2.0)),
        one_cell("data", "$A$1", n(1.0), n(3.0)),
    ];
    assert_eq!(why(&twice), "two edits to one cell");
    put(&bytes, "A1", text(&"x".repeat(32_767)));
}

#[test]
fn values_the_file_cannot_hold_are_refused() {
    let bytes = one("", &row(1, &[number("A1", 1.0)]), "").build();
    let n = CellContent::Number;
    for (value, reason) in [
        (n(f64::NAN), "the number isn't finite"),
        (n(f64::INFINITY), "the number isn't finite"),
        (text(&"x".repeat(32_768)), "the text is too long for a cell"),
        (formula(&"1+".repeat(5000)), "the formula is too long"),
        (
            text("\u{1}"),
            "the new text holds a character the file can't store",
        ),
        (
            text("a\rb"),
            "the new text holds a character the file can't store",
        ),
        (
            CellContent::Error("#N/A".into()),
            "an error value can't be written",
        ),
    ] {
        assert_eq!(refused(&bytes, "A1", value), reason);
    }
}

#[test]
fn a_formula_that_goes_takes_the_calculation_chain_with_it() {
    let rows = row(
        1,
        &[
            number("A1", 1.0),
            cell("B1", "A1*2", 2.0),
            cell("C1", "A1*3", 3.0),
        ],
    );
    let chain = format!(
        "<calcChain xmlns=\"{}\"><c r=\"B1\" i=\"1\"/><c r=\"C1\"/></calcChain>",
        workbook::S
    );
    let mut book = one("", &rows, "");
    book.parts.push(("xl/calcChain.xml", chain));
    book.types.push((
        "xl/calcChain.xml",
        format!("{MAIN}.spreadsheetml.calcChain+xml"),
    ));
    book.links.push(("rId60", "calcChain", "calcChain.xml"));
    let bytes = book.build();
    // A value that isn't a formula leaves the chain alone.
    let edit = set(&bytes, "Data", "A1", CellContent::Number(5.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(done.changed, [SHEET]);
    assert!(done.removed.is_empty());
    let edit = set(&bytes, "Data", "C1", formula("A1*4"));
    assert!(
        apply(Format::Xlsx, &bytes, &[edit])
            .unwrap()
            .removed
            .is_empty()
    );
    let edit = set(&bytes, "Data", "C1", CellContent::Number(5.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(done.removed, ["xl/calcChain.xml"]);
    let changed = ["[Content_Types].xml", "xl/_rels/workbook.xml.rels", SHEET];
    assert_eq!(done.changed, changed);
    assert!(!part(&done.bytes, "[Content_Types].xml").contains("calcChain"));
    assert!(!part(&done.bytes, "xl/_rels/workbook.xml.rels").contains("calcChain"));
    assert!(
        fixtures::unzip(&done.bytes)
            .iter()
            .all(|p| p.0 != "xl/calcChain.xml")
    );
}

#[test]
fn a_sheet_listed_without_a_part_has_no_cells() {
    let plain = one("", &row(1, &[number("A1", 1.0)]), "").build();
    let listed = "<sheet name=\"Module\" sheetId=\"9\" r:id=\"\"/></sheets>";
    let xml = part(&plain, "xl/workbook.xml").replace("</sheets>", listed);
    let bytes = replaced(&plain, "xl/workbook.xml", &xml);
    assert!(sheets(&bytes)[1].cells.is_empty());
    put(&bytes, "A1", CellContent::Number(2.0));
    let edit = Edit::Cell(CellEdit {
        sheet: "Module".into(),
        cell: "A1".into(),
        seen: CellContent::Empty,
        content: CellContent::Number(1.0),
    });
    let why = apply(Format::Xlsx, &bytes, &[edit]).unwrap_err().0;
    assert_eq!(why, "that sheet has no cells");
}

#[test]
fn a_package_whose_names_read_two_ways_is_refused() {
    use std::io::Write;
    let parts = fixtures::unzip(&one("", "", "").build());
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in &parts {
        let mut options = zip::write::FullFileOptions::default();
        if name == SHEET {
            // A version, a checksum of the old name, and another name.
            let other = [&[1u8][..], &[0; 4], b"xl/worksheets/other.xml"].concat();
            options.add_extra_field(0x7075, other, false).unwrap();
        }
        zip.start_file(name.as_str(), options).unwrap();
        zip.write_all(content).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let opened = aulora_documents::Document::open(Format::Xlsx, &bytes, Default::default());
    assert_eq!(
        opened.err().unwrap().0,
        "the package's entry names can be read two ways"
    );
}

#[test]
fn a_second_byte_order_mark_is_refused_without_panicking() {
    let clean = blank();
    let mut parts = fixtures::unzip(&clean);
    let (_, sheet) = parts.iter_mut().find(|part| part.0 == SHEET).unwrap();
    *sheet = ["\u{feff}\u{feff}".as_bytes(), &sheet[..]].concat();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|p| (p.0.as_str(), &p.1[..])).collect();
    let edit = set(&clean, "Data", "A1", CellContent::Number(2.0));
    let bytes = fixtures::zip(&parts);
    let file = aulora_documents::Document::open(Format::Xlsx, &bytes, Default::default());
    let why = file.and_then(|file| file.apply(&[edit])).err().map(|r| r.0);
    assert_eq!(why, Some("a part of the file isn't well-formed XML"));
}

/// A sheet with `A1` set.
fn blank() -> Vec<u8> {
    one("", &row(1, &[number("A1", 1.0)]), "").build()
}

#[test]
fn a_number_outside_excels_range_is_refused_and_far_ones_use_an_exponent() {
    let bytes = blank();
    let why = "the number is outside what Excel holds";
    for n in [f64::MAX, -1e308, 1e-308, 5e-324] {
        let edit = set(&bytes, "Data", "A1", CellContent::Number(n));
        let got = apply(Format::Xlsx, &bytes, &[edit]).err().map(|r| r.0);
        assert_eq!(got, Some(why), "{n:e}");
    }
    for (n, written) in [
        (9.999_999_999_999_99e307, "9.99999999999999E307"),
        (-1.5e300, "-1.5E300"),
        (1e21, "1E21"),
        (1e-300, "1E-300"),
        (2.5e-8, "2.5E-8"),
        (-0.0, "0"),
        (123_456.5, "123456.5"),
        (0.000_001, "0.000001"),
    ] {
        let (_, xml) = put(&bytes, "A1", CellContent::Number(n));
        assert!(xml.contains(&format!("<v>{written}</v>")), "{n:e}: {xml}");
    }
}

#[test]
fn a_formula_the_chain_does_not_list_takes_the_chain_with_it() {
    let rows = row(1, &[number("A1", 1.0), cell("B1", "A1*2", 2.0)]);
    let chain = format!(
        "<calcChain xmlns=\"{}\"><c r=\"B1\" i=\"1\"/><c r=\"C1\"/></calcChain>",
        workbook::S
    );
    let mut book = one("", &rows, "");
    book.parts.push(("xl/calcChain.xml", chain));
    book.types.push((
        "xl/calcChain.xml",
        format!("{MAIN}.spreadsheetml.calcChain+xml"),
    ));
    book.links.push(("rId60", "calcChain", "calcChain.xml"));
    let bytes = book.build();
    let removed = |at: &str, to: CellContent| {
        let edit = set(&bytes, "Data", at, to);
        apply(Format::Xlsx, &bytes, &[edit]).unwrap().removed
    };
    assert_eq!(removed("D1", formula("A1")), ["xl/calcChain.xml"]);
    assert_eq!(removed("A1", formula("2")), ["xl/calcChain.xml"]);
    // Listed already, or no formula at all.
    assert!(removed("C1", formula("A1")).is_empty());
    assert!(removed("D1", CellContent::Number(1.0)).is_empty());
}
