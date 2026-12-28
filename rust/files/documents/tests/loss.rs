//! What an edit takes away is told whole, also what no model shows. Each file here differs from
//! the first one in one thing.

mod common;
mod fixtures;

use aulora_documents::{Edit, Format, Limits, Loss, SheetEdit, SlideEdit, WordEdit};
use common::{open, paragraphs, set, text};
use fixtures::{letter, show, unzip, workbook, zip};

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
