//! Edits of a workbook's form: what each changes, what it leaves and what it
//! refuses. Every edit made here has also been read back and compared, model
//! and cells, by the editor itself.

mod common;
mod fixtures;

use aulora_documents::{
    BookModel, CellContent, CellFormat, Edit, Format, Horizontal, SheetEdit, SheetModel,
};
use common::*;
use fixtures::workbook::{Book, budget, formula as computed, number, row, sheet, text as worded};
use fixtures::{MAIN, differing, part};

const ONE: &str = "xl/worksheets/sheet1.xml";
const BOOK: &str = "xl/workbook.xml";

fn model(bytes: &[u8]) -> BookModel {
    open(Format::Xlsx, bytes).workbook().unwrap()
}

fn done(bytes: &[u8], edit: SheetEdit) -> Result<Vec<u8>, &'static str> {
    let found = apply(Format::Xlsx, bytes, &[Edit::SheetStructure(edit)]);
    found.map(|d| d.bytes).map_err(|why| why.0)
}

fn names(bytes: &[u8]) -> Vec<String> {
    model(bytes).sheets.into_iter().map(|s| s.name).collect()
}

fn insert_rows(sheet: &str, rows: &str) -> SheetEdit {
    SheetEdit::InsertRows {
        sheet: sheet.into(),
        rows: rows.into(),
    }
}

fn remove_rows(sheet: &str, rows: &str) -> SheetEdit {
    SheetEdit::RemoveRows {
        sheet: sheet.into(),
        rows: rows.into(),
    }
}

/// One sheet with these rows, and what follows them.
fn data(rows: &str, after: &str) -> Vec<u8> {
    Book::new(vec![("Data", sheet("", rows, after))]).build()
}

fn stored(bytes: &[u8], sheet: &str, cell: &str) -> Option<CellContent> {
    let sheets = sheets(bytes);
    let sheet = sheets.iter().find(|s| s.name == sheet).unwrap();
    let cell = sheet.cells.iter().find(|c| c.address == cell);
    cell.unwrap_or_else(|| panic!("no such cell"))
        .cached
        .clone()
}

#[test]
fn a_workbook_reads_as_sheets_and_formats() {
    let found = model(&budget());
    assert_eq!(found.sheets[0].merged, ["A1:C1"]);
    assert_eq!(found.formats.len(), 3);
    assert_eq!(found.formats[1].bold, Some(true));
    assert_eq!(found.formats[0].number.as_deref(), Some("General"));
    let sent = serde_json::to_value(&found).unwrap();
    assert_eq!(sent["sheets"][1]["name"], "Summary");
}

#[test]
fn a_text_with_two_looks_is_known_and_one_with_one_isnt() {
    let run = |look: &str, text: &str| format!("<r>{look}<t>{text}</t></r>");
    let bold = "<rPr><b/></rPr>";
    let two = run("", "high ") + &run(bold, "at noon");
    let one = run(bold, "low ") + &run(bold, "at six") + &run("", "");
    let inline =
        |at: &str, item: &str| format!("<c r=\"{at}\" t=\"inlineStr\"><is>{item}</is></c>");
    let rows = [
        row(
            1,
            &["A1", "B1", "C1"].map(|at| {
                let number = usize::from(at.as_bytes()[0] - b'A');
                format!("<c r=\"{at}\" t=\"s\"><v>{number}</v></c>")
            }),
        ),
        // Without its address, and a number that is no text.
        row(
            2,
            &[
                "<c><v>1</v></c>".into(),
                inline("B2", &two),
                inline("C2", &one),
            ],
        ),
    ];
    let plain = sheet("", &row(1, &[worded("A1", "calm")]), "");
    let mut book = Book::new(vec![
        ("Tides", sheet("", &rows.concat(), "")),
        ("Wind", plain.clone()),
    ]);
    book.shared_strings(&["calm", "TWO", "ONE"]);
    let texts = &mut book.parts[0].1;
    *texts = texts
        .replace("<t>TWO</t>", &two)
        .replace("<t>ONE</t>", &one);
    let before = book.build();
    let parted = |bytes: &[u8]| {
        let found = open(Format::Xlsx, bytes).parted().unwrap();
        let sorted = |own: std::collections::HashSet<String>| {
            let mut own: Vec<String> = own.into_iter().collect();
            own.sort();
            own
        };
        found.into_iter().map(sorted).collect::<Vec<_>>()
    };
    assert_eq!(parted(&before), [vec!["B1", "B2"], vec![]]);
    // One look for all of a text is still a look, and the same one wherever the text is kept.
    let looks = open(Format::Xlsx, &before).dressed().unwrap();
    assert_eq!((looks[0].len(), looks[1].len()), (4, 0));
    assert_eq!(looks[0]["B1"], looks[0]["B2"]);
    assert_eq!(looks[0]["C1"], looks[0]["C2"]);
    assert_eq!(
        parted(&Book::new(vec![("Wind", plain)]).build()),
        [Vec::<String>::new()]
    );
}

#[test]
fn a_cell_that_isnt_there_has_the_look_of_its_row_or_its_column() {
    let rows = "<row r=\"2\" s=\"1\" customFormat=\"1\"/><row r=\"3\" s=\"1\"/>\
        <row r=\"5\"><c r=\"C5\"/><c r=\"D5\" s=\"2\"/></row>";
    let columns = "<cols><col min=\"3\" max=\"4\" style=\"2\"/></cols>";
    let plain = sheet("", &row(1, &[worded("A1", "calm")]), "");
    let mut book = Book::new(vec![("Tides", sheet(columns, rows, "")), ("Wind", plain)]);
    book.styles();
    let bytes = book.build();
    let found = open(Format::Xlsx, &bytes).inherited().unwrap();
    let own = |row, column| found[0].style(row, column);
    assert_eq!((own(2, 1), own(2, 3)), (1, 1), "the row comes first");
    assert_eq!((own(3, 1), own(3, 3), own(9, 4)), (0, 2, 2));
    // This one is there, and says that it has none.
    assert_eq!((own(5, 3), own(5, 5)), (0, 0));
    assert_eq!(found[0].bare_names().collect::<Vec<_>>(), ["C5"]);
    assert_eq!(found[1].style(1, 2), 0);
}

#[test]
fn hidden_rows_and_filled_areas_are_conditions_of_a_formula() {
    let row = |hidden: &str| format!("<row r=\"4\"{hidden}><c r=\"A4\"><v>1</v></c></row>");
    let array = "<row r=\"1\"><c r=\"B1\"><f t=\"array\" ref=\"B1\">SUM(A1:A9*2)</f></c></row>";
    let once = "<row r=\"1\"><c r=\"B1\"><f>SUM(A1:A9*2)</f></c></row>";
    let of = |before: &str, rows: String| {
        let bytes = Book::new(vec![("Tides", sheet(before, &rows, ""))]).build();
        open(Format::Xlsx, &bytes).conditions().unwrap()
    };
    let plain = of("", once.to_owned() + &row(""));
    assert!(plain.is_exact);
    assert_eq!(plain, of("", once.to_owned() + &row(" spans=\"1:1\"")));
    for other in [
        of("", once.to_owned() + &row(" hidden=\"1\"")),
        of("", array.to_owned() + &row("")),
        of(
            "<sheetFormatPr defaultRowHeight=\"15\" zeroHeight=\"1\"/>",
            once.to_owned() + &row(""),
        ),
    ] {
        assert_ne!(other.sheets, plain.sheets);
        assert_eq!(other.file, plain.file);
    }
    let older = of(
        "<sheetPr transitionEvaluation=\"1\"/>",
        once.to_owned() + &row(""),
    );
    assert_ne!(older.file, plain.file);
}

#[test]
fn formats_that_have_only_a_number_say_what_they_are() {
    let mut book = Book::new(vec![("Data", sheet("", "", ""))]);
    let as_usual = model(&book.build());
    assert!(!as_usual.from_1904);
    book.workbook = "<workbookPr date1904=\"1\"/>".into();
    assert!(model(&book.build()).from_1904);
    for (number, expected) in [
        ("14", Some("yyyy-mm-dd")),
        ("22", Some("yyyy-mm-dd h:mm")),
        ("46", Some("[h]:mm:ss")),
        ("2", Some("0.00")),
        ("39", Some("#,##0.00_);(#,##0.00)")),
        // A currency, which every system writes in its own way.
        ("44", None),
    ] {
        let mut entries = fixtures::unzip(&budget());
        let styles = entries.iter_mut().find(|(name, _)| name == "xl/styles.xml");
        let styles = &mut styles.unwrap().1;
        let named = format!("<xf numFmtId=\"{number}\" fontId=\"1\"");
        let text = String::from_utf8(styles.clone()).unwrap();
        assert!(text.contains("<xf fontId=\"1\""));
        *styles = text.replacen("<xf fontId=\"1\"", &named, 1).into_bytes();
        let entries: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_slice()))
            .collect();
        let found = model(&fixtures::zip(&entries)).formats;
        assert_eq!(found[1].number.as_deref(), expected, "{number}");
    }
}

fn format(range: &str, format: CellFormat) -> SheetEdit {
    SheetEdit::FormatCells {
        sheet: "Costs".into(),
        range: range.into(),
        format,
    }
}

#[test]
fn cells_are_formatted_and_others_keep_theirs() {
    let before = budget();
    let money = CellFormat {
        number: Some("#,##0.00 \"kr\"".into()),
        italic: Some(true),
        fill: Some("ffee00".into()),
        color: Some("0000ff".into()),
        size: Some(12.5),
        font: Some("Liberation Serif".into()),
        align: Some(Horizontal::Center),
        wrap: Some(true),
        ..CellFormat::default()
    };
    let after = done(&before, format("A1:B2", money.clone())).unwrap();
    assert_eq!(differing(&before, &after), [ONE, "xl/styles.xml"]);
    let formats = model(&after).formats;
    // One for the heading's bold cells and one for the plain ones.
    assert_eq!(formats.len(), 5);
    let looks = |cell: &str| {
        let sheets = sheets(&after);
        let cell = sheets[0].cells.iter().find(|c| c.address == cell).unwrap();
        formats[cell.style as usize].clone()
    };
    assert_eq!(looks("A1").bold, Some(true));
    assert_eq!(looks("B2").bold, None);
    assert_eq!(looks("B2").number.as_deref(), Some("#,##0.00 \"kr\""));
    assert_eq!(looks("B2").fill.as_deref(), Some("FFEE00"));
    assert_eq!(looks("C1").italic, None);
    // The same again adds nothing.
    assert_eq!(done(&after, format("A1:B2", money)).unwrap(), after);
    // A blank cell takes a format too, and no fill is one.
    let plain = CellFormat {
        fill: Some(String::new()),
        bold: Some(true),
        ..CellFormat::default()
    };
    let after = done(&after, format("B2:E9", plain)).unwrap();
    assert!(part(&after, ONE).contains("<row r=\"9\"><c r=\"B9\" s="));
}

#[test]
fn a_workbook_without_formats_gets_them() {
    let before = data(&row(1, &[number("A1", 0.5)]), "");
    let edit = |code: &str| SheetEdit::FormatCells {
        sheet: "data".into(),
        range: "A1".into(),
        format: CellFormat {
            number: Some(code.into()),
            ..CellFormat::default()
        },
    };
    let found = apply(Format::Xlsx, &before, &[Edit::SheetStructure(edit("0%"))]).unwrap();
    assert_eq!(found.added, ["xl/styles1.xml"]);
    // Known by number everywhere, so it isn't written out.
    assert!(!part(&found.bytes, "xl/styles1.xml").contains("numFmts"));
    let after = done(&found.bytes, edit("yyyy-mm-dd")).unwrap();
    assert!(part(&after, "xl/styles1.xml").contains("numFmtId=\"164\" formatCode=\"yyyy-mm-dd\""));
    for code in ["", "\"open", "[Red", "0\\", "1;2;3;4;5"] {
        assert_eq!(
            done(&before, edit(code)),
            Err("the number format isn't valid"),
            "{code}"
        );
    }
}

fn columns(found: &SheetModel) -> Vec<(u32, u32, Option<f64>)> {
    let each = found.columns.iter();
    each.map(|c| (c.first, c.last, c.width)).collect()
}

#[test]
fn columns_and_rows_are_sized() {
    let cols = "<cols><col min=\"2\" max=\"6\" width=\"20\" customWidth=\"1\" style=\"1\"/></cols>";
    let mut book = Book::new(vec![(
        "Costs",
        sheet(cols, &row(3, &[number("A3", 1.0)]), ""),
    )]);
    book.styles();
    let before = book.build();
    let width = |columns: &str, width| SheetEdit::SetColumnWidth {
        sheet: "Costs".into(),
        columns: columns.into(),
        width,
    };
    let after = done(&before, width("C:D", Some(8.5))).unwrap();
    let wanted = [(2, 2, Some(20.0)), (3, 4, Some(8.5)), (5, 6, Some(20.0))];
    assert_eq!(columns(&model(&after).sheets[0]), wanted);
    // Cut or not, each stretch keeps its format.
    assert_eq!(part(&after, ONE).matches("style=\"1\"").count(), 3);
    let after = done(&after, width("A:Z", None)).unwrap();
    assert!(columns(&model(&after).sheets[0]).is_empty());
    let after = done(&before, width("A:H", Some(5.0))).unwrap();
    assert_eq!(columns(&model(&after).sheets[0]), [(1, 8, Some(5.0))]);
    let height = |rows: &str, height| SheetEdit::SetRowHeight {
        sheet: "Costs".into(),
        rows: rows.into(),
        height,
    };
    let after = done(&before, height("2:4", Some(30.0))).unwrap();
    let rows: Vec<u32> = model(&after).sheets[0].rows.iter().map(|r| r.row).collect();
    assert_eq!(rows, [2, 3, 4]);
    let after = done(&after, height("3", None)).unwrap();
    assert_eq!(model(&after).sheets[0].rows.len(), 2);
    let wrong = "the columns aren't written as B:D";
    assert_eq!(done(&before, width("2:3", None)), Err(wrong));
    let wide = "the width isn't between 0 and 255";
    assert_eq!(done(&before, width("A", Some(300.0))), Err(wide));
    let tall = "the height isn't between 0 and 409.5";
    assert_eq!(done(&before, height("1", Some(f64::NAN))), Err(tall));
}

#[test]
fn rows_put_in_move_everything_that_names_them() {
    let before = budget();
    // Between Rent and Power, inside the named range and under the chart.
    let edit = Edit::SheetStructure(insert_rows("Costs", "3:4"));
    let found = apply(Format::Xlsx, &before, &[edit]).unwrap();
    let after = found.bytes;
    assert_eq!(content(&after, "Costs", "B5"), CellContent::Number(200.0));
    assert_eq!(content(&after, "Costs", "B3"), CellContent::Empty);
    assert_eq!(content(&after, "Summary", "B2"), formula("Costs!B9*5"));
    assert!(part(&after, BOOK).contains("Costs!$B$2:$B$6"));
    assert!(part(&after, "xl/charts/chart1.xml").contains("Costs!$B$2:$B$6"));
    assert_eq!(found.stale_caches, ["xl/charts/chart1.xml"]);
    assert!(part(&after, ONE).contains("<dimension ref=\"A1:C9\"/>"));
    // The picture's lower corner was past the new rows, its upper one not.
    let drawing = part(&after, "xl/drawings/drawing1.xml");
    assert!(drawing.contains("<xdr:row>1</xdr:row>") && drawing.contains("<xdr:row>14</xdr:row>"));
    // `B9*5` reads the same number as before; the sum's range has grown.
    assert_eq!(
        stored(&after, "Summary", "B2"),
        Some(CellContent::Number(50.0))
    );
    assert_eq!(uncached(&after), ["Summary!B3"]);
    let back = done(&after, remove_rows("Costs", "3:4")).unwrap();
    assert_eq!(content(&back, "Summary", "B2"), formula("Costs!B7*5"));
    assert_eq!(
        part(&back, "xl/charts/chart1.xml"),
        part(&before, "xl/charts/chart1.xml")
    );
}

#[test]
fn rows_taken_out_leave_errors_where_they_were_read() {
    let before = budget();
    let after = done(&before, remove_rows("Costs", "7")).unwrap();
    assert_eq!(content(&after, "Summary", "B2"), formula("Costs!#REF!*5"));
    assert_eq!(uncached(&after), ["Summary!B2"]);
    let after = done(&before, remove_rows("Costs", "1:3")).unwrap();
    assert!(model(&after).sheets[0].merged.is_empty());
    assert!(!part(&after, ONE).contains("mergeCells"));
    assert_eq!(content(&after, "Costs", "A1"), text("Water"));
}

#[test]
fn columns_move_with_their_widths_and_rules() {
    let before = "<cols><col min=\"2\" max=\"3\" width=\"9\" customWidth=\"1\"/></cols>";
    let rows = [
        row(
            1,
            &[
                number("A1", 1.0),
                number("B1", 2.0),
                computed("D1", "SUM(A1:C1)", 3.0),
            ],
        ),
        "<row r=\"2\" spans=\"1:4\"><c r=\"D2\"><f>COLUMN()</f><v>4</v></c></row>".to_owned(),
    ];
    let rules = "<conditionalFormatting sqref=\"B1:B9 D1\"><cfRule type=\"expression\" priority=\"1\">\
        <formula>$B1&gt;1</formula></cfRule></conditionalFormatting><conditionalFormatting sqref=\"C1\">\
        <cfRule type=\"expression\" priority=\"2\"><formula>C1</formula></cfRule></conditionalFormatting>\
        <dataValidations count=\"1\"><dataValidation type=\"list\" sqref=\"C2:C3\"><formula1>$A$1:$A$3</formula1>\
        </dataValidation></dataValidations><hyperlinks><hyperlink ref=\"D1\" location=\"Data!D1\"/></hyperlinks>";
    let bytes = Book::new(vec![("Data", sheet(before, &rows.concat(), rules))]).build();
    let insert = SheetEdit::InsertColumns {
        sheet: "Data".into(),
        columns: "B".into(),
    };
    let after = done(&bytes, insert).unwrap();
    let xml = part(&after, ONE);
    for wanted in [
        "sqref=\"C1:C9 E1\"",
        "<formula>$C1&gt;1</formula>",
        "sqref=\"D2:D3\"",
        "<formula1>$A$1:$A$3</formula1>",
        "ref=\"E1\" location=\"Data!E1\"",
        "min=\"3\" max=\"4\"",
        "<c r=\"E1\"><f>SUM(A1:D1)</f></c>",
    ] {
        assert!(xml.contains(wanted), "{wanted} in {xml}");
    }
    assert!(!xml.contains("spans"));
    // COLUMN gives another number now, though its text is the same.
    assert_eq!(uncached(&after), ["Data!E1", "Data!E2"]);
    let remove = SheetEdit::RemoveColumns {
        sheet: "Data".into(),
        columns: "C".into(),
    };
    let after = part(&done(&bytes, remove).unwrap(), ONE);
    // What stood only there is gone, list and all.
    assert!(!after.contains("priority=\"2\"") && !after.contains("dataValidation"));
    assert!(after.contains("SUM(A1:B1)"));
}

#[test]
fn shared_formulas_say_each_their_own_after_a_move() {
    let shared = "<row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><f t=\"shared\" ref=\"B1:B3\" si=\"0\">A1*2</f><v>2</v></c></row>\
        <row r=\"2\"><c r=\"A2\"><v>2</v></c><c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>4</v></c></row>\
        <row r=\"3\"><c r=\"A3\"><v>3</v></c><c r=\"B3\"><f t=\"shared\" si=\"0\"/><v>6</v></c></row>";
    let bytes = data(shared, "");
    let after = done(&bytes, insert_rows("Data", "2")).unwrap();
    let xml = part(&after, ONE);
    assert!(!xml.contains("shared"));
    for (cell, text) in [("B1", "A1*2"), ("B3", "A3*2"), ("B4", "A4*2")] {
        assert_eq!(content(&after, "Data", cell), formula(text));
    }
    // Every one still reads the number it read.
    assert!(uncached(&after).is_empty());
}

#[test]
fn what_cannot_be_moved_is_refused() {
    let array = "<row r=\"1\"><c r=\"A1\"><f t=\"array\" ref=\"A1:A3\">C1:C3</f><v>1</v></c></row>\
        <row r=\"2\"><c r=\"A2\"><v>1</v></c></row><row r=\"3\"><c r=\"A3\"><v>1</v></c></row>";
    let bytes = data(array, "");
    assert_eq!(
        done(&bytes, insert_rows("Data", "2")),
        Err("an array formula reads what would move")
    );
    assert!(done(&bytes, insert_rows("Data", "5")).is_ok());
    let last = data(&row(1_048_576, &[number("A1048576", 1.0)]), "");
    let off = "cells would be pushed off the sheet";
    assert_eq!(done(&last, insert_rows("Data", "1")), Err(off));
    let locked = data(
        &row(1, &[number("A1", 1.0)]),
        "<sheetProtection sheet=\"1\"/>",
    );
    let protected = "the sheet is protected";
    assert_eq!(done(&locked, insert_rows("Data", "1")), Err(protected));
    let newer = data(
        &row(1, &[number("A1", 1.0)]),
        "<extLst><ext xmlns:xm=\"urn:xm\"><xm:sqref>A1</xm:sqref></ext></extLst>",
    );
    let why = "the sheet holds something newer than this editor can move";
    assert_eq!(done(&newer, insert_rows("Data", "1")), Err(why));
    let wrong = "the rows aren't written as 3:5";
    for rows in ["0", "a", "1:2:3", ""] {
        assert_eq!(
            done(&locked, insert_rows("Data", rows)),
            Err(wrong),
            "{rows}"
        );
    }
    assert_eq!(done(&last, insert_rows("Other", "1")), Err("no such sheet"));
    // A table's own list of cells would have to move as well.
    let mut book = Book::new(vec![("Data", sheet("", &row(1, &[worded("A1", "a")]), ""))]);
    book.parts.push((
        "xl/worksheets/_rels/sheet1.xml.rels",
        fixtures::relationships(&[("rId1", "table", "../tables/table1.xml")]),
    ));
    let table = format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"T\" displayName=\"T\" ref=\"A1:A2\"><tableColumns>\
         <tableColumn id=\"1\" name=\"a\"/></tableColumns></table>",
        fixtures::workbook::S
    );
    book.parts.push(("xl/tables/table1.xml", table));
    let kind = format!("{MAIN}.spreadsheetml.table+xml");
    book.types.push(("xl/tables/table1.xml", kind));
    let why = "the sheet holds a table, which can't be moved yet";
    assert_eq!(done(&book.build(), insert_rows("Data", "1")), Err(why));
}

#[test]
fn cells_are_merged_and_taken_apart() {
    let before = budget();
    let merge = |range: &str| SheetEdit::MergeCells {
        sheet: "Costs".into(),
        range: range.into(),
    };
    let apart = |range: &str| SheetEdit::UnmergeCells {
        sheet: "Costs".into(),
        range: range.into(),
    };
    let after = done(&before, merge("B7:C8")).unwrap();
    assert_eq!(model(&after).sheets[0].merged, ["A1:C1", "B7:C8"]);
    assert!(part(&after, ONE).contains("<mergeCells count=\"2\">"));
    let after = done(&after, apart("A1:C3")).unwrap();
    assert_eq!(model(&after).sheets[0].merged, ["B7:C8"]);
    let after = done(&after, apart("A1:Z99")).unwrap();
    assert!(!part(&after, ONE).contains("mergeCell"));
    for (edit, why) in [
        (merge("A1:B2"), "some of those cells are merged already"),
        (
            merge("A2:B2"),
            "only the first of merged cells may hold something",
        ),
        (merge("D4"), "one cell alone can't be merged"),
        (merge("D"), "the range isn't one of cells"),
        (apart("D1:E9"), "no merged cells are there"),
    ] {
        assert_eq!(done(&before, edit), Err(why));
    }
}

#[test]
fn a_renamed_sheet_is_renamed_wherever_it_is_named() {
    let before = budget();
    let rename = |sheet: &str, name: &str| SheetEdit::RenameSheet {
        sheet: sheet.into(),
        name: name.into(),
    };
    let after = done(&before, rename("Costs", "Year's costs")).unwrap();
    assert_eq!(names(&after), ["Year's costs", "Summary"]);
    assert_eq!(
        content(&after, "Summary", "B2"),
        formula("'Year''s costs'!B7*5")
    );
    assert!(part(&after, BOOK).contains("'Year''s costs'!$B$2:$B$4"));
    assert!(part(&after, "xl/charts/chart1.xml").contains("'Year''s costs'!$A$2:$A$4"));
    assert!(uncached(&after).is_empty());
    let bad = "a sheet can't have that name";
    for name in [
        "",
        "a/b",
        "'a",
        "history",
        "a name that is far too long to be one",
    ] {
        assert_eq!(done(&before, rename("Costs", name)), Err(bad), "{name}");
    }
    let taken = done(&before, rename("Costs", "SUMMARY"));
    assert_eq!(taken, Err("another sheet has that name"));
    assert!(done(&before, rename("Costs", "COSTS")).is_ok());
}

/// A form whose lists, small charts, table and shapes all read the sheet `Lists`, as Excel
/// writes them.
fn form() -> Book {
    let newer = "<extLst><ext xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" \
        xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\">\
        <x14:dataValidations count=\"1\"><x14:dataValidation type=\"list\"><x14:formula1>\
        <xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>B2:B9</xm:sqref></x14:dataValidation>\
        </x14:dataValidations><x14:sparklineGroups><x14:sparklineGroup><x14:sparklines><x14:sparkline>\
        <xm:f>Lists!A1:C1</xm:f><xm:sqref>C2</xm:sqref></x14:sparkline></x14:sparklines>\
        </x14:sparklineGroup></x14:sparklineGroups></ext></extLst>";
    let cells = [
        row(1, &[worded("A1", "a")]),
        row(2, &[computed("A2", "Lists!$A$2*2", 4.0)]),
    ];
    let lists: Vec<String> = (1..=3)
        .map(|n| row(n, &[number(&format!("A{n}"), f64::from(n))]))
        .collect();
    let mut book = Book::new(vec![
        ("Form", sheet("", &cells.concat(), newer)),
        ("Lists", sheet("", &lists.concat(), "")),
    ]);
    let table = format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"T\" displayName=\"T\" ref=\"A1:A2\"><tableColumns>\
         <tableColumn id=\"1\" name=\"a\"><calculatedColumnFormula>Lists!$A$2*2</calculatedColumnFormula>\
         </tableColumn></tableColumns></table>",
        fixtures::workbook::S
    );
    let drawing = "<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\">\
        <xdr:absoluteAnchor><xdr:sp macro=\"\" textlink=\"Lists!$A$3\"/><xdr:sp macro=\"\" textlink=\"\"/>\
        </xdr:absoluteAnchor></xdr:wsDr>";
    let links = [
        ("rId1", "table", "../tables/table1.xml"),
        ("rId2", "drawing", "../drawings/drawing1.xml"),
    ];
    book.parts.extend([
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            fixtures::relationships(&links),
        ),
        ("xl/tables/table1.xml", table),
        ("xl/drawings/drawing1.xml", drawing.into()),
    ]);
    book.types.extend([
        (
            "xl/tables/table1.xml",
            format!("{MAIN}.spreadsheetml.table+xml"),
        ),
        ("xl/drawings/drawing1.xml", format!("{MAIN}.drawing+xml")),
    ]);
    book
}

#[test]
fn what_stands_beside_the_cells_of_another_sheet_goes_along() {
    let before = form().build();
    let texts = |bytes: &[u8]| {
        let parts = [ONE, "xl/tables/table1.xml", "xl/drawings/drawing1.xml"];
        parts.map(|name| part(bytes, name)).concat()
    };
    let rename = SheetEdit::RenameSheet {
        sheet: "Lists".into(),
        name: "All lists".into(),
    };
    let after = texts(&done(&before, rename).unwrap());
    for wanted in [
        "<xm:f>'All lists'!$A$1:$A$3</xm:f>",
        "<xm:f>'All lists'!A1:C1</xm:f>",
        "<calculatedColumnFormula>'All lists'!$A$2*2</calculatedColumnFormula>",
        "textlink=\"'All lists'!$A$3\"",
    ] {
        assert!(after.contains(wanted), "{wanted} in {after}");
    }
    assert!(!after.contains("Lists!"));
    let after = texts(&done(&before, insert_rows("Lists", "2")).unwrap());
    for wanted in [
        "<xm:f>Lists!$A$1:$A$4</xm:f>",
        "<xm:f>Lists!A1:C1</xm:f>",
        "<calculatedColumnFormula>Lists!$A$3*2</calculatedColumnFormula>",
        "textlink=\"Lists!$A$4\"",
        "<xm:sqref>B2:B9</xm:sqref>",
    ] {
        assert!(after.contains(wanted), "{wanted} in {after}");
    }
}

#[test]
fn a_sheet_that_only_a_list_to_choose_from_reads_is_not_removed() {
    let mut book = form();
    let (_, own) = &mut book.sheets[0];
    *own = own.replace("<f>Lists!$A$2*2</f>", "");
    let before = book.build();
    let remove = |sheet: &str| SheetEdit::RemoveSheet {
        sheet: sheet.into(),
    };
    let used = "something else in the workbook uses that sheet";
    assert_eq!(done(&before, remove("Lists")), Err(used));
    assert!(done(&before, remove("Form")).is_ok());
}

#[test]
fn a_control_that_reads_the_sheet_stops_its_change() {
    let mut book = form();
    let control = "<formControlPr xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" \
        objectType=\"Drop\" fmlaLink=\"$D$1\" fmlaRange=\"Lists!$A$1:$A$3\"/>";
    let links = [("rId1", "ctrlProp", "../ctrlProps/ctrlProp1.xml")];
    book.parts = vec![
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            fixtures::relationships(&links),
        ),
        ("xl/ctrlProps/ctrlProp1.xml", control.into()),
    ];
    let kind = "application/vnd.ms-excel.controlproperties+xml";
    book.types = vec![("xl/ctrlProps/ctrlProp1.xml", kind.into())];
    let before = book.build();
    let why = "a button or a list on a sheet uses cells of that sheet, which can't be changed yet";
    assert_eq!(done(&before, insert_rows("Lists", "2")), Err(why));
    // Below what it reads nothing changes for it.
    assert!(done(&before, insert_rows("Lists", "9")).is_ok());
}

#[test]
fn a_series_that_is_filtered_out_of_a_chart_goes_along() {
    let mut parts = fixtures::unzip(&budget());
    let (_, chart) = parts
        .iter_mut()
        .find(|p| p.0 == "xl/charts/chart1.xml")
        .unwrap();
    let text = String::from_utf8(chart.clone()).unwrap();
    let end = text.rfind("</").unwrap();
    let hidden = "<c:extLst xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:ext \
        xmlns:c15=\"http://schemas.microsoft.com/office/drawing/2012/chart\"><c15:fullRef>\
        <c15:sqref>Costs!$B$2:$B$6</c15:sqref></c15:fullRef></c:ext></c:extLst>";
    *chart = [&text[..end], hidden, &text[end..]].concat().into_bytes();
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let rename = SheetEdit::RenameSheet {
        sheet: "Costs".into(),
        name: "Year".into(),
    };
    let after = done(&fixtures::zip(&parts), rename).unwrap();
    let chart = part(&after, "xl/charts/chart1.xml");
    assert!(chart.contains("<c15:sqref>Year!$B$2:$B$6</c15:sqref>"));
}

#[test]
fn sheets_are_added_moved_and_removed() {
    let mut book = Book::new(vec![
        ("One", sheet("", &row(1, &[number("A1", 1.0)]), "")),
        (
            "Two",
            sheet("", &row(1, &[computed("A1", "One!A1", 1.0)]), ""),
        ),
        ("Three", sheet("", "", "")),
    ]);
    book.workbook =
        "<definedNames><definedName name=\"Own\" localSheetId=\"2\">Three!$A$1</definedName>\
        </definedNames>"
            .into();
    let before = book.build();
    let add = |name: &str, at| SheetEdit::AddSheet {
        name: name.into(),
        at,
    };
    let edit = Edit::SheetStructure(add("New & old", 1));
    let found = apply(Format::Xlsx, &before, &[edit]).unwrap();
    assert_eq!(found.added, ["xl/worksheets/sheet4.xml"]);
    assert_eq!(names(&found.bytes), ["One", "New & old", "Two", "Three"]);
    assert!(part(&found.bytes, BOOK).contains("localSheetId=\"3\""));
    let set = set(&found.bytes, "New & old", "A1", CellContent::Number(5.0));
    assert!(apply(Format::Xlsx, &found.bytes, &[set]).is_ok());
    let shift = |sheet: &str, to| SheetEdit::MoveSheet {
        sheet: sheet.into(),
        to,
    };
    let after = done(&before, shift("Three", 0)).unwrap();
    assert_eq!(names(&after), ["Three", "One", "Two"]);
    assert!(part(&after, BOOK).contains("localSheetId=\"0\""));
    let after = done(&before, shift("One", 2)).unwrap();
    assert_eq!(names(&after), ["Two", "Three", "One"]);
    assert!(part(&after, BOOK).contains("localSheetId=\"1\""));
    let remove = |sheet: &str| SheetEdit::RemoveSheet {
        sheet: sheet.into(),
    };
    let after = done(&before, remove("Three")).unwrap();
    assert_eq!(names(&after), ["One", "Two"]);
    // The name that was the sheet's own went with it.
    assert!(!part(&after, BOOK).contains("Own"));
    let used = "something else in the workbook uses that sheet";
    assert_eq!(done(&before, remove("One")), Err(used));
    let one = done(&done(&before, remove("Two")).unwrap(), remove("Three")).unwrap();
    let only = "the only sheet in sight can't be removed";
    assert_eq!(done(&one, remove("One")), Err(only));
    assert_eq!(done(&before, shift("One", 3)), Err("no such sheet"));
    assert_eq!(
        done(&before, add("one", 0)),
        Err("another sheet has that name")
    );
    let spanned = Book::new(vec![
        (
            "One",
            sheet("", &row(1, &[computed("A1", "SUM(Two:Three!A1)", 0.0)]), ""),
        ),
        ("Two", sheet("", "", "")),
        ("Three", sheet("", "", "")),
    ]);
    let why = "a formula in the workbook may read a span of sheets";
    assert_eq!(done(&spanned.build(), shift("One", 2)), Err(why));
}

/// `TAX` and `N` are columns too, and `TAX2024` is a cell, but none of them is a sheet.
#[test]
fn a_name_that_could_be_a_column_is_no_span_of_sheets() {
    for name in ["Tax", "N", "Tax2024"] {
        let rows = row(1, &[number("A1", 2.0), computed("B1", name, 2.0)]);
        let mut book = Book::new(vec![
            ("Data", sheet("", &rows, "")),
            ("Other", sheet("", "", "")),
        ]);
        book.workbook = format!(
            "<definedNames><definedName name=\"{name}\">Data!$A$1</definedName></definedNames>"
        );
        let before = book.build();
        let add = SheetEdit::AddSheet {
            name: "New".into(),
            at: 1,
        };
        let shift = SheetEdit::MoveSheet {
            sheet: "Data".into(),
            to: 1,
        };
        let remove = SheetEdit::RemoveSheet {
            sheet: "Other".into(),
        };
        let rename = SheetEdit::RenameSheet {
            sheet: "Data".into(),
            name: "Costs".into(),
        };
        for edit in [add, shift, remove] {
            assert!(done(&before, edit).is_ok(), "{name}");
        }
        let after = done(&before, rename).unwrap();
        assert!(part(&after, BOOK).contains(">Costs!$A$1<"), "{name}");
    }
    // Rows move as well, as long as the name can't be a cell.
    let rows = row(3, &[number("A3", 2.0), computed("B3", "Tax*A3", 4.0)]);
    let mut book = Book::new(vec![("Data", sheet("", &rows, ""))]);
    book.workbook =
        "<definedNames><definedName name=\"Tax\">Data!$A$3</definedName></definedNames>".into();
    let after = done(&book.build(), insert_rows("Data", "1")).unwrap();
    let moved = CellContent::Formula("Tax*A4".into());
    assert_eq!(content(&after, "Data", "B4"), moved);
    assert!(part(&after, BOOK).contains("Data!$A$4"));
}

#[test]
fn a_form_edit_stands_alone_and_a_reserved_workbook_is_left() {
    let before = budget();
    let two = [
        Edit::SheetStructure(insert_rows("Costs", "1")),
        set(&before, "Costs", "B7", CellContent::Number(1.0)),
    ];
    let found = apply(Format::Xlsx, &before, &two).unwrap_err();
    assert_eq!(
        found.0,
        "a change to the structure has to be made by itself"
    );
    let mut book = Book::new(vec![("Data", sheet("", "", ""))]);
    book.workbook = "<fileSharing reservationPassword=\"ABCD\"/>".into();
    let edit = SheetEdit::AddSheet {
        name: "New".into(),
        at: 0,
    };
    assert_eq!(done(&book.build(), edit), Err("the workbook is protected"));
}

/// A workbook with one part written otherwise.
fn changed(before: &[u8], name: &str, change: impl FnOnce(String) -> String) -> Vec<u8> {
    let mut parts = fixtures::unzip(before);
    let found = parts.iter_mut().find(|p| p.0 == name).unwrap();
    found.1 = change(String::from_utf8(found.1.clone()).unwrap()).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    fixtures::zip(&parts)
}

/// The Open XML SDK declares the prefix on each sheet's entry and not above.
#[test]
fn a_sheet_is_added_where_each_entry_declares_its_prefix() {
    let r = format!(" xmlns:r=\"{}\"", fixtures::LINK);
    let before = changed(&data("", ""), BOOK, |text| {
        assert!(text.contains(&r));
        text.replacen(&r, "", 1)
            .replace(" r:id=", &format!("{r} r:id="))
    });
    for at in [0, 1] {
        let edit = SheetEdit::AddSheet {
            name: "New".into(),
            at,
        };
        assert_eq!(names(&done(&before, edit).unwrap())[at], "New");
    }
}

/// A format that names no font has the first one.
#[test]
fn a_font_is_set_where_a_format_names_none() {
    let before = data(&row(1, &[number("A1", 0.5)]), "");
    let edit = SheetEdit::FormatCells {
        sheet: "Data".into(),
        range: "A1".into(),
        format: CellFormat {
            bold: Some(true),
            ..CellFormat::default()
        },
    };
    let formats = model(&done(&before, edit).unwrap()).formats;
    assert_eq!(formats[0].font.as_deref(), Some("Calibri"));
    let last = formats.last().unwrap();
    assert_eq!((last.bold, last.size), (Some(true), Some(11.0)));
}

/// A file may give a built-in number a meaning of its own.
#[test]
fn a_number_format_is_found_by_what_the_file_says_it_is() {
    let own = "<numFmts count=\"1\"><numFmt numFmtId=\"1\" formatCode=\"0.0\"/></numFmts><fonts";
    let before = changed(&budget(), "xl/styles.xml", |text| {
        text.replacen("<fonts", own, 1)
    });
    let edit = format(
        "B2",
        CellFormat {
            number: Some("0".into()),
            ..CellFormat::default()
        },
    );
    let after = done(&before, edit).unwrap();
    assert!(part(&after, "xl/styles.xml").contains("numFmtId=\"164\" formatCode=\"0\""));
}

/// Excel lists each column by itself when their formats differ, and both are of
/// one width.
#[test]
fn columns_put_between_two_alike_part_them() {
    let one = |n: u32, style: u32| {
        format!("<col min=\"{n}\" max=\"{n}\" width=\"9\" customWidth=\"1\" style=\"{style}\"/>")
    };
    let cols = format!("<cols>{}{}</cols>", one(2, 0), one(3, 1));
    let rows = row(1, &[number("A1", 1.0)]);
    let bytes = Book::new(vec![("Data", sheet(&cols, &rows, ""))]).build();
    assert_eq!(columns(&model(&bytes).sheets[0]), [(2, 3, Some(9.0))]);
    let edit = SheetEdit::InsertColumns {
        sheet: "Data".into(),
        columns: "C".into(),
    };
    let found = model(&done(&bytes, edit).unwrap());
    assert_eq!(
        columns(&found.sheets[0]),
        [(2, 2, Some(9.0)), (4, 4, Some(9.0))]
    );
}

#[test]
fn an_array_is_not_left_without_its_formula() {
    let rows = "<row r=\"1\"><c r=\"A1\"><f t=\"array\" ref=\"A1:A2\">C1:C2</f><v>1</v></c></row>\
        <row r=\"2\"><c r=\"A2\"><v>1</v></c></row>";
    let bytes = data(rows, "");
    let why = "an array formula reaches across what would move";
    assert_eq!(done(&bytes, remove_rows("Data", "1")), Err(why));
    assert!(done(&bytes, remove_rows("Data", "1:2")).is_ok());
}

/// Such as the space between lines that Excel notes on each row.
#[test]
fn what_an_element_declares_for_its_attributes_stays() {
    let own = "xmlns:x=\"urn:x\" x:descent=\"0.25\"";
    let rows = format!("<row r=\"1\" {own}><c r=\"A1\"><v>1</v></c></row>");
    let cols = format!("<cols {own}><col min=\"1\" max=\"1\" width=\"9\" {own}/></cols>");
    let bytes = Book::new(vec![("Data", sheet(&cols, &rows, ""))]).build();
    let height = SheetEdit::SetRowHeight {
        sheet: "Data".into(),
        rows: "1".into(),
        height: Some(30.0),
    };
    let after = part(&done(&bytes, height).unwrap(), ONE);
    assert!(after.contains("x:descent=\"0.25\" ht=\"30\""), "{after}");
    let width = SheetEdit::SetColumnWidth {
        sheet: "Data".into(),
        columns: "A".into(),
        width: Some(12.0),
    };
    assert!(done(&bytes, width).is_ok());
}

#[test]
fn sheets_and_columns_that_can_be_taken_two_ways_are_refused() {
    let twice = Book::new(vec![("One", sheet("", "", "")), ("ONE", sheet("", "", ""))]);
    let why = "two sheets have the same name";
    assert_eq!(done(&twice.build(), insert_rows("One", "1")), Err(why));
    let why = "the sheet's columns are unreadable";
    for cols in [
        "<col min=\"1\" max=\"3\"/><col min=\"2\" max=\"4\"/>",
        "<col min=\"1\" max=\"4294967295\"/>",
        "<col min=\"0\" max=\"1\"/>",
        "<col min=\"3\" max=\"2\"/>",
    ] {
        let cols = format!("<cols>{cols}</cols>");
        let bytes = Book::new(vec![("Data", sheet(&cols, "", ""))]).build();
        let edit = SheetEdit::RemoveColumns {
            sheet: "Data".into(),
            columns: "A".into(),
        };
        assert_eq!(done(&bytes, edit), Err(why), "{cols}");
    }
    // A size that isn't a number says nothing.
    let rows = "<row r=\"1\" ht=\"NaN\" customHeight=\"1\"/>";
    assert!(done(&data(rows, ""), insert_rows("Data", "3")).is_ok());
}

/// The alignment stands where the schema has it last.
#[test]
fn a_format_keeps_its_alignment_wherever_it_stands() {
    let from = "<protection locked=\"0\"/>";
    let before = changed(&budget(), "xl/styles.xml", |text| {
        text.replacen(from, &format!("{from}<alignment horizontal=\"right\"/>"), 1)
    });
    let formats = model(&before).formats;
    assert_eq!(formats[2].align, Some(Horizontal::Right));
    let before = changed(&before, ONE, |text| {
        text.replacen("<c r=\"B2\"", "<c s=\"2\" r=\"B2\"", 1)
    });
    let edit = format(
        "B2",
        CellFormat {
            bold: Some(true),
            ..CellFormat::default()
        },
    );
    let formats = model(&done(&before, edit).unwrap()).formats;
    let last = formats.last().unwrap();
    assert_eq!(
        (last.bold, last.align),
        (Some(true), Some(Horizontal::Right))
    );
}

/// A sheet whose cells have formats of its own, and these lists of them.
fn formatted(rows: &str, lists: &str) -> Vec<u8> {
    let mut book = Book::new(vec![("Costs", sheet("", rows, ""))]);
    book.styles();
    changed(&book.build(), "xl/styles.xml", |_| {
        format!(
            "<styleSheet xmlns=\"{}\">{lists}</styleSheet>",
            fixtures::workbook::S
        )
    })
}

/// One new item would take the number that is named, and give the format a look.
#[test]
fn a_format_that_names_what_is_not_there_does_not_get_it() {
    let rows = row(
        1,
        &["<c r=\"A1\" s=\"1\"><v>1</v></c>".into(), number("B1", 2.0)],
    );
    let lists = |xf: &str| {
        format!(
            "<fonts count=\"2\"><font/><font><b/></font></fonts><fills count=\"2\"><fill/><fill/>\
             </fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/>\
             </cellStyleXfs><cellXfs count=\"2\"><xf xfId=\"0\"/><xf {xf} xfId=\"0\"/></cellXfs>"
        )
    };
    let bold = || CellFormat {
        bold: Some(true),
        ..CellFormat::default()
    };
    let filled = || CellFormat {
        fill: Some("00c000".into()),
        ..CellFormat::default()
    };
    let dated = || CellFormat {
        number: Some("yyyy-mm-dd".into()),
        ..CellFormat::default()
    };
    let why = Err("the workbook's formats name a font or fill that isn't there");
    let font = formatted(&rows, &lists("fontId=\"2\""));
    // Whether or not the cell itself is meant.
    assert_eq!(done(&font, format("A1:B2", bold())), why);
    assert_eq!(done(&font, format("B1", bold())), why);
    // No font is added for these.
    assert!(done(&font, format("A1:B2", filled())).is_ok());
    assert!(done(&font, format("A1:B2", dated())).is_ok());
    let fill = formatted(&rows, &lists("fillId=\"2\""));
    assert_eq!(done(&fill, format("A1:B2", filled())), why);
    assert!(done(&fill, format("A1:B2", bold())).is_ok());
    // The looks that cell styles are made of count as well.
    let style = lists("").replacen("<xf/>", "<xf fontId=\"2\"/>", 1);
    assert_eq!(done(&formatted(&rows, &style), format("B1", bold())), why);
    // One that names none has the first, and here there is no first.
    let none = lists("").replacen("<font/><font><b/></font>", "", 1);
    assert_eq!(done(&formatted(&rows, &none), format("B1", bold())), why);
    // A number format's number is free to choose, so another one is taken.
    let code = formatted(&rows, &lists("numFmtId=\"164\""));
    let after = done(&code, format("B1", dated())).unwrap();
    let styles = part(&after, "xl/styles.xml");
    assert!(styles.contains("numFmtId=\"165\" formatCode=\"yyyy-mm-dd\""));
    let formats = model(&after).formats;
    assert_eq!(formats[1].number, None);
    assert_eq!(formats[2].number.as_deref(), Some("yyyy-mm-dd"));
}

#[test]
fn a_cell_that_names_a_format_that_is_not_there_does_not_get_it() {
    let bold = |range: &str| {
        let bold = CellFormat {
            bold: Some(true),
            ..CellFormat::default()
        };
        format(range, bold)
    };
    let plain = number("A1", 1.0);
    let odd = "<c r=\"C1\" s=\"3\"><v>1</v></c>".to_owned();
    let why = Err("a cell in the workbook names a format that isn't there");
    let sheets = [
        ("", row(1, &[plain.clone(), odd])),
        (
            "<cols><col min=\"5\" max=\"5\" style=\"3\"/></cols>",
            row(1, std::slice::from_ref(&plain)),
        ),
        (
            "",
            format!(
                "{}<row r=\"2\" s=\"3\" customFormat=\"1\"/>",
                row(1, std::slice::from_ref(&plain))
            ),
        ),
    ];
    for (before, rows) in sheets {
        let mut book = Book::new(vec![("Costs", sheet(before, &rows, ""))]);
        book.styles();
        assert_eq!(done(&book.build(), bold("A1")), why, "{before}{rows}");
    }
    // Nor does the first format of a workbook that has none.
    let rows = row(1, &[plain, "<c r=\"C1\" s=\"1\"/>".into()]);
    let bytes = Book::new(vec![("Costs", sheet("", &rows, ""))]).build();
    assert_eq!(done(&bytes, bold("A1")), why);
}

/// Columns turned round or listed twice, and a cell that doesn't say where it is: what
/// hangs on them is refused for that, and the rest is done.
#[test]
fn odd_columns_and_cells_are_refused_only_where_they_matter() {
    let cols = "<cols><col min=\"2\" max=\"1\" width=\"9\" customWidth=\"1\"/>\
                <col min=\"2\" max=\"2\" width=\"9\" customWidth=\"1\"/></cols>";
    let rows = row(3, &[number("A3", 3.0), "<c v=\"C3\"><v>6</v></c>".into()]);
    let build = |before: &str, rows: &str| {
        let mut book = Book::new(vec![("Costs", sheet(before, rows, ""))]);
        book.styles();
        book.build()
    };
    let columns = build(cols, &row(3, &[number("A3", 3.0)]));
    let width = SheetEdit::SetColumnWidth {
        sheet: "Costs".into(),
        columns: "A".into(),
        width: Some(5.0),
    };
    let insert = SheetEdit::InsertColumns {
        sheet: "Costs".into(),
        columns: "A".into(),
    };
    let unreadable = Err("the sheet's columns are unreadable");
    assert_eq!(done(&columns, width.clone()), unreadable);
    assert_eq!(done(&columns, insert.clone()), unreadable);
    assert!(done(&columns, insert_rows("Costs", "1")).is_ok());
    let cells = build("", &rows);
    // It stands after the one before it.
    assert_eq!(content(&cells, "Costs", "B3"), CellContent::Number(6.0));
    let nowhere = Err("the sheet's cells don't say where they are");
    assert_eq!(done(&cells, insert), nowhere);
    assert_eq!(done(&cells, insert_rows("Costs", "1")), nowhere);
    assert!(done(&cells, width).is_ok());
    let bold = CellFormat {
        bold: Some(true),
        ..CellFormat::default()
    };
    for bytes in [&columns, &cells] {
        assert!(done(bytes, format("A1:C4", bold.clone())).is_ok());
    }
}

/// Excel shows the first two fills as none and as grey dots, whatever they are.
#[test]
fn a_colour_is_never_one_of_the_first_two_fills() {
    let lists = |fills: &str, xf: &str| {
        format!(
            "<fonts count=\"1\"><font/></fonts>{fills}<borders count=\"1\"><border/></borders>\
             <cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\">\
             <xf {xf} xfId=\"0\"/></cellXfs>"
        )
    };
    let cells = row(1, &[number("A1", 1.0)]);
    let green = || CellFormat {
        fill: Some("00c000".into()),
        ..CellFormat::default()
    };
    let none = "<fill><patternFill patternType=\"none\"/></fill>";
    let dots = "<fill><patternFill patternType=\"gray125\"/></fill>";
    let own = "<fill><patternFill/></fill>";
    for (fills, wanted) in [
        ("<fills count=\"0\"/>".to_owned(), [none, dots].concat()),
        (
            format!("<fills count=\"1\">{own}</fills>"),
            [own, dots].concat(),
        ),
        (
            format!("<fills count=\"2\">{own}{own}</fills>"),
            [own, own].concat(),
        ),
    ] {
        let before = formatted(&cells, &lists(&fills, ""));
        let after = done(&before, format("A1", green())).unwrap();
        let styles = part(&after, "xl/styles.xml");
        let wanted =
            format!("<fills count=\"3\">{wanted}<fill><patternFill patternType=\"solid\">");
        assert!(styles.contains(&wanted), "{wanted} in {styles}");
        assert!(styles.contains(" fillId=\"2\""));
        let last = model(&after).formats.pop().unwrap();
        assert_eq!(last.fill.as_deref(), Some("00C000"));
        // Nothing is filled up for an edit without a colour.
        let bold = CellFormat {
            bold: Some(true),
            ..CellFormat::default()
        };
        let after = done(&before, format("A1", bold)).unwrap();
        assert!(part(&after, "xl/styles.xml").contains(&fills));
    }
    // One that is named has to be there.
    let one = format!("<fills count=\"1\">{own}</fills>");
    let named = formatted(&cells, &lists(&one, "fillId=\"1\""));
    assert_eq!(
        done(&named, format("A1", green())),
        Err("the workbook's formats name a font or fill that isn't there")
    );
}

/// A formula that names a missing sheet reads the one that gets its name.
#[test]
fn a_sheet_that_a_formula_waits_for_has_everything_worked_out() {
    let book = |formula: &str, workbook: &str| {
        let rows = row(1, &[computed("A1", formula, 5.0)]);
        let mut book = Book::new(vec![
            ("Data", sheet("", &rows, "")),
            ("Other", sheet("", "", "")),
        ]);
        book.workbook = workbook.into();
        book.build()
    };
    let add = |name: &str| SheetEdit::AddSheet {
        name: name.into(),
        at: 0,
    };
    let rename = |sheet: &str, name: &str| SheetEdit::RenameSheet {
        sheet: sheet.into(),
        name: name.into(),
    };
    let after = |bytes: &[u8], edit| part(&done(bytes, edit).unwrap(), BOOK);
    let plain = book("New!A1+1", "");
    let marked = "</sheets><calcPr fullCalcOnLoad=\"1\"/>";
    assert!(after(&plain, add("new")).contains(marked));
    assert!(after(&plain, rename("Other", "New")).contains(marked));
    // Nobody waits for these, though the second is named by its own new name.
    assert!(!after(&plain, add("Newer")).contains("calcPr"));
    assert!(!after(&book("Other!A1", ""), rename("Other", "OTHER")).contains("calcPr"));
    // Through a name, and beside settings there are.
    let names = "<definedNames><definedName name=\"N\">New!$A$1</definedName></definedNames>";
    let said = |own: &str| format!("{names}<calcPr calcId=\"9\"{own}/>");
    let through = after(&book("N", names), add("New"));
    assert!(through.contains("</definedNames><calcPr fullCalcOnLoad=\"1\"/>"));
    for own in ["", " fullCalcOnLoad=\"0\""] {
        let found = after(&book("N", &said(own)), add("New"));
        assert_eq!(found.matches("<calcPr").count(), 1);
        assert_eq!(found.matches("fullCalcOnLoad=\"1\"").count(), 1);
        assert!(found.contains("calcId=\"9\"") && !found.contains("=\"0\"/>"));
    }
}
