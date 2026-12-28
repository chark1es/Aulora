//! Any sheet, list of sheets and formats take any edit or refuse it for a
//! reason: see `package::judge`.
#![no_main]

mod package;

use aulora_documents::{
    CellContent, CellEdit, CellFormat, Document, Edit, Format, Horizontal, Limits, Outline,
    SheetEdit,
};
use libfuzzer_sys::fuzz_target;
use package::{BETWEEN, OPEN, judge, links, package};

const MAIN: &str = "xl/workbook.xml";

fn wrapped(sheet: &str, workbook: &str, styles: Option<&str>) -> Vec<u8> {
    // Reads the first in the ways a formula can.
    let other = format!(
        "<worksheet xmlns=\"{OPEN}/spreadsheetml/2006/main\"><sheetData>\
         <row r=\"1\"><c r=\"A1\"><f>SUM(Data!A1:B3)</f><v>1</v></c><c r=\"B1\"><f>Data!$B$2</f><v>2</v></c></row>\
         <row r=\"2\"><c r=\"A2\"><f t=\"shared\" ref=\"A2:A3\" si=\"0\">Data!A2+Name</f><v>1</v></c></row>\
         <row r=\"3\"><c r=\"A3\"><f t=\"shared\" si=\"0\"/><v>1</v></c></row></sheetData></worksheet>"
    );
    let mut all = vec![
        ("rId1", "worksheet", "s1.xml"),
        ("rId2", "worksheet", "s2.xml"),
    ];
    let mut kinds = vec![
        (MAIN, "spreadsheetml.sheet.main"),
        ("xl/s1.xml", "spreadsheetml.worksheet"),
        ("xl/s2.xml", "spreadsheetml.worksheet"),
    ];
    if styles.is_some() {
        all.push(("rId3", "styles", "f.xml"));
        kinds.push(("xl/f.xml", "spreadsheetml.styles"));
    }
    let main = links(&all);
    let mut parts = vec![
        (MAIN, workbook),
        ("xl/_rels/workbook.xml.rels", main.as_str()),
        ("xl/s1.xml", sheet),
        ("xl/s2.xml", other.as_str()),
    ];
    parts.extend(styles.map(|text| ("xl/f.xml", text)));
    package(&kinds, &parts)
}

fn format(bits: usize) -> CellFormat {
    let on = |bit: usize| (bits & bit > 0).then_some(bits & 1 > 0);
    let codes = ["0", "0.00", "0.0", "yyyy-mm-dd"];
    CellFormat {
        number: (bits & 2 > 0).then(|| codes[bits / 64].into()),
        bold: on(4),
        underline: on(4),
        size: (bits & 8 > 0).then_some(12.5),
        color: (bits & 8 > 0).then(|| "c00000".into()),
        font: (bits & 16 > 0).then(|| "A & B".into()),
        fill: (bits & 32 > 0).then(|| if bits & 1 > 0 { "00c000" } else { "" }.into()),
        align: (bits & 64 > 0).then_some(Horizontal::Center),
        wrap: on(128),
        ..CellFormat::default()
    }
}

fn letter(column: usize) -> char {
    char::from(b'A' + (column % 26) as u8)
}

fn edit(outline: &[aulora_documents::Sheet], [kind, a, b, c]: [usize; 4]) -> Option<Edit> {
    let own = outline.get(b / 16 % outline.len().max(1))?;
    let sheet = own.name.clone();
    let (first, count) = (a % 6, b % 3);
    let rows = format!("{}:{}", first + 1, first + 1 + count);
    let columns = format!("{}:{}", letter(first), letter(first + count));
    let (top, left) = (a % 6 + 1, a / 6 % 6);
    let range = format!(
        "{}{top}:{}{}",
        letter(left),
        letter(left + b % 3),
        top + b / 3 % 3
    );
    let size = (c % 4 > 0).then_some(c as f64 / 4.0);
    let names = ["New", "It's", "A1", "data", "a & b", "R1C1"];
    let name = names[a % names.len()].to_owned();
    Some(Edit::SheetStructure(match kind {
        0 => SheetEdit::FormatCells {
            sheet,
            range,
            format: format(c),
        },
        1 => SheetEdit::SetColumnWidth {
            sheet,
            columns,
            width: size,
        },
        2 => SheetEdit::SetRowHeight {
            sheet,
            rows,
            height: size,
        },
        3 => SheetEdit::InsertRows { sheet, rows },
        4 => SheetEdit::RemoveRows { sheet, rows },
        5 => SheetEdit::InsertColumns { sheet, columns },
        6 => SheetEdit::RemoveColumns { sheet, columns },
        7 => SheetEdit::MergeCells { sheet, range },
        8 => SheetEdit::UnmergeCells { sheet, range },
        9 => SheetEdit::AddSheet {
            name,
            at: c % (outline.len() + 1),
        },
        10 => SheetEdit::RenameSheet { sheet, name },
        11 => SheetEdit::MoveSheet {
            sheet,
            to: c % outline.len(),
        },
        12 => SheetEdit::RemoveSheet { sheet },
        _ => {
            let cell = format!("{}{top}", letter(left));
            let seen = own.cells.iter().find(|held| held.address == cell);
            let seen = seen.map_or(CellContent::Empty, |held| held.content.clone());
            let content = match c % 5 {
                0 => CellContent::Empty,
                1 => CellContent::Number(1.5),
                2 => CellContent::Text(" _x0041_ & \n".into()),
                3 => CellContent::Bool(true),
                _ => CellContent::Formula("SUM(A1:A3)+1".into()),
            };
            return Some(Edit::Cell(CellEdit {
                sheet,
                cell,
                seen,
                content,
            }));
        }
    }))
}

fuzz_target!(|data: &[u8]| {
    let [kind, a, b, c, parts @ ..] = data else {
        return;
    };
    let Ok(parts) = std::str::from_utf8(parts) else {
        return;
    };
    let mut parts = parts.split(BETWEEN);
    let (Some(sheet), Some(workbook)) = (parts.next(), parts.next()) else {
        return;
    };
    let bytes = wrapped(sheet, workbook, parts.next());
    let Ok(document) = Document::open(Format::Xlsx, &bytes, Limits::default()) else {
        return;
    };
    let (Ok(_), Ok(Outline::Sheets(outline))) = (document.workbook(), document.outline()) else {
        return;
    };
    let choices = [kind % 14, *a, *b, *c].map(usize::from);
    if let Some(edit) = edit(&outline, choices) {
        judge(Format::Xlsx, &bytes, edit);
    }
});
