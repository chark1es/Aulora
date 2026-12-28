//! New files: they are what they say, the same every time, and take edits.

mod common;

use aulora_documents::{Block, CellContent, Edit, Format, SlideEdit, WordEdit, blank};
use common::*;

#[test]
fn a_new_file_is_the_same_every_time_and_what_it_says() {
    for format in [Format::Docx, Format::Xlsx, Format::Pptx] {
        let made = blank(format).unwrap();
        assert_eq!(made, blank(format).unwrap());
        assert!(format.check(&made).is_ok(), "{format:?}");
    }
    assert!(blank(Format::Pdf).is_err());
}

#[test]
fn a_new_document_takes_text_and_a_heading() {
    let made = blank(Format::Docx).unwrap();
    let edit = Edit::Word {
        paragraph: 0,
        change: change("", 0, 0, "Plan"),
    };
    let made = apply(Format::Docx, &made, &[edit]).unwrap().bytes;
    let edit = Edit::WordStructure(WordEdit::FormatParagraph {
        paragraph: 0,
        seen: "Plan".into(),
        style: Some("Heading1".into()),
        align: None,
        list: None,
        no_list: false,
    });
    let made = apply(Format::Docx, &made, &[edit]).unwrap().bytes;
    let model = open(Format::Docx, &made).word().unwrap();
    let Block::Paragraph(first) = &model.blocks[0] else {
        panic!("not a paragraph");
    };
    assert_eq!(
        (first.text.as_str(), first.style.as_deref()),
        ("Plan", Some("Heading1"))
    );
    let heading = model.styles.iter().find(|s| s.id == "Heading1").unwrap();
    assert_eq!(heading.heading, Some(1));
}

#[test]
fn a_new_workbook_takes_a_cell() {
    let made = blank(Format::Xlsx).unwrap();
    let edit = set(&made, "Sheet1", "B2", CellContent::Number(4.0));
    let made = apply(Format::Xlsx, &made, &[edit]).unwrap().bytes;
    assert_eq!(content(&made, "Sheet1", "B2"), CellContent::Number(4.0));
    assert_eq!(
        open(Format::Xlsx, &made).workbook().unwrap().formats.len(),
        1
    );
}

#[test]
fn a_new_presentation_takes_a_title_and_a_slide() {
    let made = blank(Format::Pptx).unwrap();
    let edit = Edit::Slide {
        slide: 0,
        shape: 0,
        paragraph: 0,
        change: change("", 0, 0, "Plan"),
    };
    let made = apply(Format::Pptx, &made, &[edit]).unwrap().bytes;
    let edit = Edit::SlideStructure(SlideEdit::AddSlide {
        seen: 1,
        at: 1,
        layout: 1,
    });
    let made = apply(Format::Pptx, &made, &[edit]).unwrap().bytes;
    let model = open(Format::Pptx, &made).deck().unwrap();
    assert_eq!(model.layouts.len(), 3);
    assert_eq!(model.slides[0].shapes[0].paragraphs[0].text, "Plan");
    // Each placeholder has a place, by its layout or the master behind it.
    let shapes = model.slides.iter().flat_map(|s| &s.shapes);
    assert!(shapes.clone().all(|s| s.geometry.is_some()));
    assert_eq!(shapes.count(), 4);
}
