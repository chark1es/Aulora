//! The M0d fidelity cases, as `docs/rust-redesign/architecture.md` states them.

mod common;
mod fixtures;

use aulora_documents::{CellContent, Edit, Format, Outline};
use common::*;
use fixtures::{deck, differing, memo, part, workbook};

const SHEET1: &str = "xl/worksheets/sheet1.xml";
const SHEET2: &str = "xl/worksheets/sheet2.xml";

#[test]
fn the_budget_changes_two_sheets_and_drops_the_stale_result() {
    let before = workbook::budget();
    let edit = set(&before, "Costs", "B7", CellContent::Number(12.0));
    let done = apply(Format::Xlsx, &before, &[edit]).unwrap();
    assert_eq!(done.changed, [SHEET1, SHEET2]);
    assert!(done.removed.is_empty());
    // The chart covers B2 to B4, which did not change.
    assert!(done.stale_caches.is_empty());
    assert_eq!(differing(&before, &done.bytes), [SHEET1, SHEET2]);
    let input = part(&before, SHEET1).replace("<v>10</v>", "<v>12</v>");
    assert_eq!(part(&done.bytes, SHEET1), input);
    let summary = part(&before, SHEET2).replace("<v>50</v>", "");
    assert_eq!(part(&done.bytes, SHEET2), summary);
    assert!(part(&done.bytes, SHEET2).contains("<f>Costs!B7*5</f>"));
    assert_eq!(content(&done.bytes, "Summary", "B2"), formula("Costs!B7*5"));
    // `SUM(FixedCosts)` doesn't read B7 and keeps its result.
    assert_eq!(uncached(&done.bytes), ["Summary!B2"]);
}

#[test]
fn a_value_under_the_chart_reports_it_and_leaves_it_alone() {
    let before = workbook::budget();
    let edit = set(&before, "Costs", "B3", CellContent::Number(250.0));
    let done = apply(Format::Xlsx, &before, &[edit]).unwrap();
    assert_eq!(done.stale_caches, ["xl/charts/chart1.xml"]);
    assert_eq!(done.changed, [SHEET1, SHEET2]);
    assert_eq!(uncached(&done.bytes), ["Summary!B3"]);
}

#[test]
fn one_paragraph_changes_only_the_document_part() {
    let before = memo::memo();
    let edit = word(&before, memo::PLAN, "three new", "four new");
    let done = apply(Format::Docx, &before, &[edit]).unwrap();
    assert_eq!(done.changed, ["word/document.xml"]);
    assert_eq!(differing(&before, &done.bytes), ["word/document.xml"]);
    let expected = part(&before, "word/document.xml").replace("three new ", "four new ");
    assert_eq!(part(&done.bytes, "word/document.xml"), expected);
    let now = &paragraphs(&done.bytes)[memo::PLAN].text;
    assert_eq!(
        now,
        "We will open four new \u{fffc}sites this year.\u{fffc}\u{fffc}"
    );
}

#[test]
fn a_paragraph_in_a_nested_table_has_an_address() {
    let before = memo::memo();
    assert_eq!(paragraphs(&before)[memo::NESTED - 1].text, "North site");
    let edit = word(&before, memo::NESTED - 1, "North", "South");
    let done = apply(Format::Docx, &before, &[edit]).unwrap();
    let expected = part(&before, "word/document.xml").replace("North site", "South site");
    assert_eq!(part(&done.bytes, "word/document.xml"), expected);
}

#[test]
fn one_title_changes_only_the_first_slide() {
    let before = deck::deck();
    let Outline::Slides(slides) = open(Format::Pptx, &before).outline().unwrap() else {
        panic!("not a presentation");
    };
    let title = &slides[0].shapes[0];
    assert!(title.title);
    assert_eq!(title.paragraphs[0].text, "Ridgeline review");
    assert_eq!(slides[0].shapes[2].paragraphs[0].text, "North");
    assert_eq!(slides[1].shapes[0].paragraphs[0].text, "Next steps");
    let edit = Edit::Slide {
        slide: 0,
        shape: 0,
        paragraph: 0,
        change: change("Ridgeline review", 10, 16, "outlook"),
    };
    let done = apply(Format::Pptx, &before, &[edit]).unwrap();
    assert_eq!(done.changed, ["ppt/slides/slide1.xml"]);
    assert_eq!(differing(&before, &done.bytes), ["ppt/slides/slide1.xml"]);
    let expected = part(&before, "ppt/slides/slide1.xml").replace("review", "outlook");
    assert_eq!(part(&done.bytes, "ppt/slides/slide1.xml"), expected);
}
