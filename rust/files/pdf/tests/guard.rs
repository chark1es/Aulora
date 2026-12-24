//! What a caller must have seen, and what a highlight may be.

mod common;
mod fixtures;

use aulora_pdf::{Date, Highlight, Page, Point, Refusal, Seen};
use common::*;
use fixtures::document::{Sheet, file, mixed};
use fixtures::{FORMS, Form};

const MOVED: &str = "the file has changed since it was opened";
const LINE: [f64; 4] = [20.0, 728.0, 220.0, 746.0];

#[test]
fn the_pages_are_told_with_what_they_inherit() {
    let mut made = file(&mixed());
    made.set(
        2,
        made.body(2).replace(
            "/Type /Pages",
            "/Type /Pages /Rotate 180 /MediaBox [0 0 10 10] /UserUnit 5",
        ),
    );
    // Page 0 states no box of its own, and takes the tree's.
    made.set(4, "<< /Type /Page /Parent 2 0 R >>");
    for form in FORMS {
        let bytes = made.build(form);
        let pages = open(&bytes).pages().to_vec();
        assert_eq!(pages.len(), 10);
        assert_eq!(pages[0].media, rect([0.0, 0.0, 10.0, 10.0]));
        assert_eq!(pages[0].rotate, 180);
        // UserUnit isn't inherited.
        assert_eq!(pages[0].user_unit, 1.0);
        assert_eq!(pages[1].rotate, 90, "a page's own stands");
        assert_eq!(pages[4].rotate, 270, "-90 turned the other way");
        assert_eq!(pages[5].crop, rect([100.0, 50.0, 700.0, 500.0]));
        assert_eq!(pages[6].user_unit, 2.0);
        assert_eq!(pages[7].media, rect([0.0, 0.0, 612.0, 792.0]));
        assert_eq!(pages[7].crop, rect([20.0, 30.0, 500.0, 700.0]));
    }
}

fn ask(change: impl FnOnce(&mut Seen), edit: impl FnOnce(&mut Highlight)) -> Result<(), Refusal> {
    let bytes = file(&[Sheet::default(), Sheet::default()]).build(Form::Table);
    let document = open(&bytes);
    let mut saw = seen(&document);
    change(&mut saw);
    let mut asked = highlight(0, LINE, "one");
    edit(&mut asked);
    document.highlight(&saw, &[asked]).map(|_| ())
}

#[test]
fn a_file_that_differs_from_what_was_seen_is_refused() {
    let page = |change: fn(&mut Page)| ask(|seen| change(&mut seen.pages[0]), |_| {});
    let changes: [fn(&mut Page); 6] = [
        |p| p.id.number += 1,
        |p| p.id.generation += 1,
        |p| p.media.right -= 1.0,
        |p| p.crop.top -= 1.0,
        |p| p.rotate = 90,
        |p| p.user_unit = 2.0,
    ];
    for (i, change) in changes.into_iter().enumerate() {
        assert_eq!(page(change).unwrap_err().0, MOVED, "change {i}");
    }
    let count = ask(|seen| seen.page_count = 3, |_| {});
    assert_eq!(count.unwrap_err().0, MOVED);
    let unseen = ask(|seen| seen.pages.retain(|p| p.number != 0), |_| {});
    assert_eq!(unseen.unwrap_err().0, MOVED);
    let beyond = ask(|_| {}, |h| h.page = 2);
    assert_eq!(beyond.unwrap_err().0, MOVED);
    ask(|seen| seen.pages.truncate(1), |_| {}).unwrap();
}

fn judged(edit: impl FnOnce(&mut Highlight)) -> &'static str {
    ask(|_| {}, edit).unwrap_err().0
}

#[test]
fn a_quadrilateral_must_be_one_and_on_the_page() {
    let shape = "the highlighted area isn't a quadrilateral";
    let outside = "the highlighted area is outside the page";
    let at = |x, y| Point { x, y };
    assert_eq!(judged(|h| h.quads.clear()), shape);
    assert_eq!(judged(|h| h.quads[0].top_left.x = f64::NAN), shape);
    assert_eq!(judged(|h| h.quads[0].top_left.y = f64::INFINITY), shape);
    // No height, three corners in a line, two sides crossing.
    assert_eq!(
        judged(|h| h.quads = highlight(0, [20.0, 100.0, 220.0, 100.0], "a").quads),
        shape
    );
    assert_eq!(judged(|h| h.quads[0].top_right = at(120.0, 728.0)), shape);
    assert_eq!(
        judged(|h| {
            let quad = &mut h.quads[0];
            std::mem::swap(&mut quad.top_right, &mut quad.bottom_right);
        }),
        shape
    );
    assert_eq!(judged(|h| h.quads[0].top_right.x = 612.5), outside);
    assert_eq!(judged(|h| h.quads[0].bottom_left.x = -0.5), outside);
    // Within the media box and outside what is shown.
    let cropped = file(&[Sheet {
        crop: Some([100.0, 100.0, 500.0, 500.0]),
        ..Sheet::default()
    }])
    .build(Form::Table);
    let asked = [highlight(0, [50.0, 200.0, 90.0, 220.0], "a")];
    assert_eq!(apply(&cropped, &asked).unwrap_err().0, outside);
}

#[test]
fn a_highlights_other_fields_are_checked() {
    let shade = "the colour or opacity isn't valid";
    assert_eq!(judged(|h| h.color[0] = 1.1), shade);
    assert_eq!(judged(|h| h.color[2] = f64::NAN), shade);
    assert_eq!(judged(|h| h.opacity = 0.0), shade);
    assert_eq!(judged(|h| h.opacity = 1.5), shade);
    let date = "the date isn't valid";
    let bad: [fn(&mut Date); 6] = [
        |d| d.month = 13,
        |d| d.day = 32,
        |d| (d.month, d.day) = (2, 29),
        |d| d.hour = 24,
        |d| d.year = 0,
        |d| d.second = 60,
    ];
    for change in bad {
        assert_eq!(judged(|h| change(&mut h.date)), date);
    }
    ask(
        |_| {},
        |h| (h.date.year, h.date.month, h.date.day) = (2028, 2, 29),
    )
    .unwrap();
    let name = "the annotation's name isn't valid";
    for bad in ["", "two words", "né", &"x".repeat(129)] {
        assert_eq!(judged(|h| h.name = bad.into()), name);
    }
    let long = "the author or note is too long";
    assert_eq!(judged(|h| h.author = "a".repeat(1001)), long);
    assert_eq!(judged(|h| h.note = Some("a".repeat(65_537))), long);
}
