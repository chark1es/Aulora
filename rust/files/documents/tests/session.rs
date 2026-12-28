//! Edits one after another, and undo that gives back the very bytes.

mod common;
mod fixtures;

use aulora_documents::{CellContent, Edit, Format, Limits, Session, TextFormat, WordEdit};
use common::*;
use fixtures::{memo, workbook};

fn session(format: Format, bytes: &[u8]) -> Session {
    Session::open(format, bytes.to_vec(), Limits::default()).unwrap()
}

#[test]
fn undoing_a_group_gives_back_the_bytes_before_it() {
    let opened = memo::memo();
    let mut session = session(Format::Docx, &opened);
    let mut kept = Vec::new();
    for (group, from, to) in [
        (1, "three", "four"),
        (1, "four", "five"),
        (2, "open", "close"),
    ] {
        if kept.len() < group as usize {
            kept.push(session.bytes().to_vec());
        }
        let edit = word(session.bytes(), memo::PLAN, from, to);
        assert_eq!(session.apply(group, &[edit]).unwrap().changed.len(), 1);
    }
    let last = session.bytes().to_vec();
    assert!(session.undo());
    assert_eq!(session.bytes(), kept[1]);
    assert!(session.undo() && !session.undo());
    assert_eq!(session.bytes(), opened);
    assert!(session.redo() && session.redo() && !session.redo());
    assert_eq!(session.bytes(), last);
    session.undo();
    let edit = word(session.bytes(), memo::TITLE, "plan", "report");
    session.apply(3, &[edit]).unwrap();
    assert!(!session.can_redo() && session.can_undo());
}

#[test]
fn an_edit_that_adds_or_removes_parts_is_undone_too() {
    let mut book = workbook::Book::new(vec![(
        "Data",
        workbook::sheet("", &workbook::row(1, &[workbook::number("A1", 1.0)]), ""),
    )]);
    let chain = format!(
        "<calcChain xmlns=\"{}\"><c r=\"A1\" i=\"1\"/></calcChain>",
        workbook::S
    );
    book.parts.push(("xl/calcChain.xml", chain));
    let kind = format!("{}.spreadsheetml.calcChain+xml", fixtures::MAIN);
    book.types.push(("xl/calcChain.xml", kind));
    book.links.push(("rId80", "calcChain", "calcChain.xml"));
    let opened = book.build();
    let mut session = session(Format::Xlsx, &opened);
    let edit = set(&opened, "Data", "B1", CellContent::Formula("A1*2".into()));
    let done = session.apply(1, &[edit]).unwrap();
    assert_eq!(done.removed, ["xl/calcChain.xml"]);
    let edited = session.bytes().to_vec();
    assert!(session.undo());
    assert_eq!(session.bytes(), opened);
    assert!(session.redo());
    assert_eq!(session.bytes(), edited);
}

#[test]
fn a_refused_edit_or_one_that_changes_nothing_is_no_step() {
    let opened = memo::memo();
    let mut session = session(Format::Docx, &opened);
    let same = word(&opened, memo::PLAN, "three", "three");
    assert_eq!(session.apply(1, &[same]).unwrap(), Default::default());
    let gone = Edit::Word {
        paragraph: 99,
        change: change("", 0, 0, "x"),
    };
    assert_eq!(
        session.apply(1, &[gone]).unwrap_err().0,
        "no such paragraph"
    );
    assert!(!session.can_undo() && session.bytes() == opened);
    assert!(Session::open(Format::Xlsx, opened, Limits::default()).is_err());
}

#[test]
fn an_edit_crosses_a_process_boundary() {
    let opened = memo::memo();
    let structural = Edit::WordStructure(WordEdit::FormatText {
        paragraph: 0,
        seen: "a".into(),
        start: 0,
        end: 1,
        format: TextFormat {
            bold: Some(true),
            ..TextFormat::default()
        },
        clear: false,
    });
    let book = workbook::budget();
    let cell = set(&book, "Costs", "B7", CellContent::Number(1.5));
    let edits = vec![word(&opened, memo::PLAN, "three", "four"), structural, cell];
    let sent = serde_json::to_string(&edits).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Edit>>(&sent).unwrap(), edits);
    // What isn't stated is left alone.
    let short = r#"{"edit":"word_structure","change":"format_paragraph","paragraph":2,"seen":"x"}"#;
    assert!(serde_json::from_str::<Edit>(short).is_ok());
    let outline = open(Format::Xlsx, &book).outline().unwrap();
    let outline = serde_json::to_value(outline).unwrap();
    assert_eq!(outline["format"], "sheets");
    assert_eq!(outline["holds"][0]["name"], "Costs");
}
