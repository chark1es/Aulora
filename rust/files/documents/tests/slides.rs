//! PowerPoint: the refusals a slide adds to Word's.

mod common;
mod fixtures;

use aulora_documents::{Edit, Format};
use common::*;
use fixtures::{deck, part};

fn at(shape: usize, paragraph: usize, seen: &str, start: usize, end: usize, new: &str) -> Edit {
    Edit::Slide {
        slide: 0,
        shape,
        paragraph,
        change: change(seen, start, end, new),
    }
}

fn refused(bytes: &[u8], edit: Edit) -> &'static str {
    apply(Format::Pptx, bytes, &[edit]).unwrap_err().0
}

#[test]
fn breaks_and_fields_are_not_crossed() {
    let bytes = deck::deck();
    let why = refused(&bytes, at(1, 0, "Sites\nCosts", 4, 7, "x"));
    assert_eq!(why, "the range crosses a line break");
    let why = refused(&bytes, at(1, 1, "1", 0, 1, "2"));
    assert_eq!(why, "the range crosses a field");
    let done = apply(Format::Pptx, &bytes, &[at(2, 0, "North", 0, 5, " South ")]).unwrap();
    let expected = part(&bytes, "ppt/slides/slide1.xml").replace(">North<", "> South <");
    assert_eq!(part(&done.bytes, "ppt/slides/slide1.xml"), expected);
}

#[test]
fn addresses_and_protection_are_checked() {
    let bytes = deck::deck();
    let away = Edit::Slide {
        slide: 5,
        shape: 0,
        paragraph: 0,
        change: change("", 0, 0, "x"),
    };
    assert_eq!(refused(&bytes, away), "no such slide");
    assert_eq!(refused(&bytes, at(9, 0, "", 0, 0, "x")), "no such shape");
    assert_eq!(
        refused(&bytes, at(0, 9, "", 0, 0, "x")),
        "no such paragraph"
    );
    let locked = deck::first_slide().replace(
        "<p:cNvSpPr/>",
        "<p:cNvSpPr><a:spLocks noTextEdit=\"1\"/></p:cNvSpPr>",
    );
    let locked = deck::with(&locked, "");
    let why = refused(&locked, at(0, 0, "Ridgeline review", 0, 1, "x"));
    assert_eq!(why, "the shape's text is locked");
    let guarded = deck::with(
        &deck::first_slide(),
        "<p:modifyVerifier hashData=\"c3ludGg=\"/>",
    );
    let why = refused(&guarded, at(0, 0, "Ridgeline review", 0, 1, "x"));
    assert_eq!(why, "the presentation is protected");
    let word = Edit::Word {
        paragraph: 0,
        change: change("", 0, 0, "x"),
    };
    assert_eq!(
        refused(&bytes, word),
        "that edit doesn't apply to a presentation"
    );
}
