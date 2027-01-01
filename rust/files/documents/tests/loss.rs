//! What an edit takes away is told whole, also what no model shows. Each file here differs from
//! the first one in one thing.

mod common;
mod fixtures;

use aulora_documents::{
    CellContent, Edit, Format, Limits, Loss, Outcome, Scope, SheetEdit, SlideEdit, WordEdit,
};
use common::{open, paragraphs, set, sheets, text};
use fixtures::{letter, results, show, unzip, workbook, zip};

/// The package with some text of one part changed.
fn changed(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut parts = unzip(bytes);
    let part = parts.iter_mut().find(|part| part.0 == name);
    let part = part.unwrap_or_else(|| panic!("no {name}"));
    let old = String::from_utf8_lossy(&part.1).into_owned();
    assert!(old.contains(from), "no {from} in {name}");
    part.1 = old.replacen(from, to, 1).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

/// The package with another picture in the same place.
fn repainted(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut parts = unzip(bytes);
    let part = parts.iter_mut().find(|part| part.0 == name);
    part.unwrap_or_else(|| panic!("no {name}")).1.reverse();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

fn loses(format: Format, bytes: &[u8], edit: &Edit) -> Option<Loss> {
    open(format, bytes).loses(edit).unwrap()
}

#[test]
fn an_edit_that_takes_nothing_away_says_so() {
    let bytes = letter::letter();
    let seen = paragraphs(&bytes)[0].text.clone();
    let at = 1;
    let split = WordEdit::SplitParagraph {
        paragraph: 0,
        seen,
        at,
    };
    let split = Edit::WordStructure(split);
    assert_eq!(loses(Format::Docx, &bytes, &split), None);
    let far = Edit::WordStructure(WordEdit::RemoveRow {
        table: 9,
        seen: 1,
        row: 0,
    });
    assert_eq!(loses(Format::Docx, &bytes, &far), None);
}

#[test]
fn a_paragraph_goes_with_its_look_and_the_very_picture() {
    let bytes = letter::letter();
    let found = paragraphs(&bytes);
    let place = |has: &str| found.iter().position(|p| p.text.contains(has)).unwrap();
    let remove = |paragraph: usize| {
        let seen = found[paragraph].text.clone();
        Edit::WordStructure(WordEdit::RemoveParagraph { paragraph, seen })
    };
    let heading = remove(place("Ridgeline letter"));
    let own = loses(Format::Docx, &bytes, &heading);
    assert!(own.is_some());
    let main = "word/document.xml";
    let other = changed(&bytes, main, "w:val=\"Heading1\"", "w:val=\"Heading2\"");
    assert_ne!(loses(Format::Docx, &other, &heading), own);
    // The picture has the same name, the same place and the same text around it.
    let drawn = found.iter().rposition(|p| p.text == "\u{fffc}").unwrap();
    let drawn = remove(drawn);
    let other = repainted(&bytes, "word/media/image1.png");
    assert_eq!(paragraphs(&other), found);
    let own_picture = loses(Format::Docx, &bytes, &drawn);
    assert_ne!(loses(Format::Docx, &other, &drawn), own_picture);
    // What isn't in the paragraph doesn't count.
    assert_eq!(loses(Format::Docx, &other, &heading), own);
}

#[test]
fn a_slide_goes_with_what_its_speaker_reads() {
    let bytes = show::show();
    let remove = |slide| Edit::SlideStructure(SlideEdit::RemoveSlide { seen: 3, slide });
    let parts = unzip(&bytes);
    let notes = parts
        .iter()
        .find(|(name, _)| name.contains("notesSlides/") && name.ends_with(".xml"));
    let (name, content) = notes.expect("notes");
    let content = String::from_utf8_lossy(content);
    let from = content
        .split("<a:t>")
        .nth(1)
        .and_then(|t| t.split('<').next());
    let other = changed(&bytes, name, from.expect("words"), "Something else");
    // Nothing that a client is shown has changed.
    let decks = [&bytes, &other].map(|bytes| open(Format::Pptx, bytes).deck().unwrap());
    assert_eq!(decks[0], decks[1]);
    let count = decks[0].slides.len();
    let differs: Vec<usize> = (0..count)
        .filter(|&slide| {
            let edit = remove(slide);
            loses(Format::Pptx, &bytes, &edit) != loses(Format::Pptx, &other, &edit)
        })
        .collect();
    let noted: Vec<usize> = (0..count).filter(|&at| decks[0].slides[at].notes).collect();
    assert_eq!(differs.len(), 1);
    assert!(noted.contains(&differs[0]));
}

#[test]
fn rows_go_with_their_looks_and_a_sheet_with_all_that_is_on_it() {
    let bytes = workbook::budget();
    let sheet = common::sheets(&bytes)[0].name.clone();
    let rows = |rows: &str| {
        let (sheet, rows) = (sheet.clone(), rows.into());
        Edit::SheetStructure(SheetEdit::RemoveRows { sheet, rows })
    };
    let columns = |columns: &str| {
        let (sheet, columns) = (sheet.clone(), columns.into());
        Edit::SheetStructure(SheetEdit::RemoveColumns { sheet, columns })
    };
    let whole = Edit::SheetStructure(SheetEdit::RemoveSheet {
        sheet: sheet.clone(),
    });
    let same = |other: &[u8], edit: &Edit| {
        let [own, theirs] = [&bytes[..], other].map(|bytes| loses(Format::Xlsx, bytes, edit));
        assert!(own.is_some());
        own == theirs
    };
    let apply = |edit: Edit| common::apply(Format::Xlsx, &bytes, &[edit]).unwrap().bytes;
    // A value.
    let other = apply(set(&bytes, &sheet, "D9", text("new")));
    assert!(!same(&other, &rows("9")) && !same(&other, &columns("D")) && !same(&other, &whole));
    assert!(same(&other, &rows("40")) && same(&other, &columns("H")));
    // A look alone.
    let other = apply(Edit::SheetStructure(SheetEdit::FormatCells {
        sheet: sheet.clone(),
        range: "D9".into(),
        format: aulora_documents::CellFormat {
            bold: Some(true),
            ..Default::default()
        },
    }));
    assert!(!same(&other, &rows("9")) && !same(&other, &whole));
    assert!(same(&other, &rows("8")));
    // Merged cells that reach into the row, and a height.
    let other = apply(Edit::SheetStructure(SheetEdit::MergeCells {
        sheet: sheet.clone(),
        range: "G20:G21".into(),
    }));
    assert!(!same(&other, &rows("21")) && same(&other, &rows("22")));
    let other = apply(Edit::SheetStructure(SheetEdit::SetRowHeight {
        sheet: sheet.clone(),
        rows: "30".into(),
        height: Some(40.0),
    }));
    assert!(!same(&other, &rows("30")) && same(&other, &rows("31")));
    // Limits hold here too.
    let limits = Limits {
        nodes: 3,
        ..Limits::default()
    };
    let small = aulora_documents::Document::open(Format::Xlsx, &bytes, limits).unwrap();
    assert!(small.loses(&whole).is_err());
}

/// They tell two slides apart that look the same, and a sheet from another one that has got its
/// name.
#[test]
fn slides_and_sheets_keep_their_numbers() {
    let ids = |format, bytes: &[u8]| open(format, bytes).ids().unwrap();
    let show = show::show();
    let before = ids(Format::Pptx, &show);
    let edit = |edit| {
        let edit = Edit::SlideStructure(edit);
        common::apply(Format::Pptx, &show, &[edit]).unwrap().bytes
    };
    let seen = before.len();
    let after = ids(
        Format::Pptx,
        &edit(SlideEdit::DuplicateSlide { seen, slide: 0 }),
    );
    assert_eq!((&after[0], &after[2..]), (&before[0], &before[1..]));
    assert!(!before.contains(&after[1]));
    let mut turned = before.clone();
    turned.swap(0, 1);
    let (from, to) = (0, 1);
    let after = ids(Format::Pptx, &edit(SlideEdit::MoveSlide { seen, from, to }));
    assert_eq!(after, turned);
    // The number of one that was removed isn't given to the next.
    let last = seen - 1;
    let gone = Edit::SlideStructure(SlideEdit::RemoveSlide { seen, slide: last });
    let fewer = common::apply(Format::Pptx, &show, &[gone]).unwrap().bytes;
    let copy = |bytes: &[u8]| {
        let seen = seen - 1;
        let copy = Edit::SlideStructure(SlideEdit::DuplicateSlide { seen, slide: 0 });
        ids(
            Format::Pptx,
            &common::apply(Format::Pptx, bytes, &[copy]).unwrap().bytes,
        )
    };
    let (one, two) = (copy(&fewer), copy(&fewer));
    assert!(!before.contains(&one[1]) && !before.contains(&two[1]));
    assert_ne!(one[1], two[1], "it is by chance, and not by what is there");
    // PowerPoint gives numbers again, and writes another one into each slide.
    let slide = |number: &str, made: Option<&str>| aulora_documents::Mark {
        number: number.into(),
        made: made.map(Into::into),
    };
    assert!(slide("256", Some("1")).is(&slide("256", None)));
    assert!(!slide("256", Some("1")).is(&slide("256", Some("2"))));
    assert!(!slide("", None).is(&slide("", None)));

    let budget = workbook::budget();
    let renamed = Edit::SheetStructure(SheetEdit::RenameSheet {
        sheet: "Costs".into(),
        name: "Money".into(),
    });
    let renamed = common::apply(Format::Xlsx, &budget, &[renamed]).unwrap();
    let before = ids(Format::Xlsx, &budget);
    assert_eq!(before.len(), 2);
    assert_eq!(ids(Format::Xlsx, &renamed.bytes), before);
    let letter = letter::letter();
    assert!(open(Format::Docx, &letter).ids().is_err());
}

#[test]
fn what_a_formula_reads_is_told_by_its_sheets_and_cells() {
    let budget = workbook::budget();
    let reads = |bytes: &[u8], sheet: &str, formula: &str| {
        let found = open(Format::Xlsx, bytes).reads(&[(sheet, (1, 1), formula)]);
        found.unwrap().remove(0)
    };
    let sheets = |formula: &str| reads(&budget, "Summary", formula).unwrap().sheets;
    assert_eq!(sheets("Costs!B7*5+A1"), ["Costs", "Summary"]);
    assert_eq!(sheets("SUM(FixedCosts)"), ["Costs"]);
    assert!(sheets("1+1").is_empty());
    // It could be any.
    assert_eq!(sheets("INDIRECT(\"B2\")"), ["Costs", "Summary"]);
    assert_eq!(reads(&budget, "Other", "1+1"), None);
    // The name stands for other cells after rows come in front of them.
    let shifted = Edit::SheetStructure(SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: "2".into(),
    });
    let shifted = common::apply(Format::Xlsx, &budget, &[shifted])
        .unwrap()
        .bytes;
    let same =
        |formula: &str| reads(&budget, "Summary", formula) == reads(&shifted, "Summary", formula);
    assert!(!same("SUM(FixedCosts)"));
    assert!(
        same("Costs!B7*5"),
        "its rows are for somebody else to compare"
    );
    // Whoever compares two versions has to know where more than cells counts.
    let known = |formula: &str| {
        let found = reads(&budget, "Summary", formula).unwrap();
        (found.is_told, found.by_name)
    };
    assert_eq!(known("Costs!B7*5"), (true, false));
    assert_eq!(known("SUM(FixedCosts)"), (true, true));
    assert_eq!(known("TODAY()+Costs!B7"), (true, false));
    assert!(!known("INDIRECT(\"B2\")").0 && !known("CELL(\"row\")").0);
    // How a word is spoken isn't in what a cell holds.
    assert!(!known("PHONETIC(A1)").0);
    let defined = |bytes: &[u8]| open(Format::Xlsx, bytes).defined().unwrap();
    assert!(
        defined(&budget)
            .iter()
            .any(|own| own.contains("FixedCosts"))
    );
    assert_ne!(defined(&budget), defined(&shifted));
}

/// The cells, the place and the columns of a table can all be the same, and a formula that names a
/// column reads other rows of it.
#[test]
fn a_table_stands_for_other_rows_with_other_headers_and_totals() {
    let base = results::wired();
    let table = |to: &str| changed(&base, "xl/tables/table1.xml", " totalsRowCount=\"1\"", to);
    let defined = |bytes: &[u8]| open(Format::Xlsx, bytes).defined().unwrap();
    let formula = ("Data", (1, 4), "SUM(Costs[Cost])");
    let reads = |bytes: &[u8]| open(Format::Xlsx, bytes).reads(&[formula]).unwrap();
    let sum = |bytes: &[u8]| {
        let all = open(Format::Xlsx, bytes).calculate(Scope::All).unwrap();
        all.into_iter()
            .find(|own| own.cell == "D1")
            .unwrap()
            .outcome
    };
    let number = |number| Outcome::Value(CellContent::Number(number));
    assert_eq!(sum(&base), number(5.0));
    let without_totals = table("");
    assert_eq!(sum(&without_totals), number(10.0));
    let without_headers = table(" headerRowCount=\"0\" totalsRowCount=\"1\"");
    for other in [&without_totals, &without_headers] {
        assert_eq!(sheets(other), sheets(&base));
        assert_eq!(reads(other), reads(&base), "only the definition tells");
        assert!(reads(other)[0].as_ref().unwrap().by_name);
        assert_ne!(defined(other), defined(&base));
    }
    assert_ne!(defined(&without_totals), defined(&without_headers));
    // What a file leaves out is the same as what it then means.
    let said = table(" headerRowCount=\"1\" totalsRowCount=\"1\"");
    assert_eq!(defined(&said), defined(&base));
}
