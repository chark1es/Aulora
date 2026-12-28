//! What a page says and where: each kind of font and operator, and what can't
//! be read told rather than guessed.

mod common;
mod fixtures;
#[path = "fixtures/typed.rs"]
mod typed;

use aulora_pdf::{Document, Limits, PageText, Quad};
use common::*;
use fixtures::document::{Sheet, file, simple};
use fixtures::{FORMS, File, Form};

fn read(bytes: &[u8], page: usize) -> PageText {
    open(bytes).text(page).unwrap()
}

fn dense(text: &str) -> String {
    text.split_whitespace().collect()
}

fn box_of(quad: &Quad) -> [f64; 4] {
    let points = [
        quad.top_left,
        quad.top_right,
        quad.bottom_left,
        quad.bottom_right,
    ];
    let least =
        |f: fn(&aulora_pdf::Point) -> f64| points.iter().map(f).fold(f64::INFINITY, f64::min);
    let most =
        |f: fn(&aulora_pdf::Point) -> f64| points.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    [least(|p| p.x), least(|p| p.y), most(|p| p.x), most(|p| p.y)]
}

#[test]
fn each_way_of_writing_text_is_read() {
    for form in FORMS {
        let bytes = typed::build(form);
        for (page, reads) in typed::READS.iter().enumerate() {
            let found = read(&bytes, page);
            assert_eq!(dense(&found.text), *reads, "{form:?} {}", found.text);
            assert!(found.complete, "{form:?} page {page}");
        }
    }
}

#[test]
fn words_and_lines_are_told_apart() {
    let bytes = typed::build(Form::Table);
    let found = read(&bytes, 0);
    // A gap of 0.9 em inside a TJ parts words, a kern of 0.02 doesn't, and a
    // move along the line doesn't start a new one.
    assert_eq!(
        found.text,
        "Ridgeline plan\nSites Costs Away\nNext\nline\nLast"
    );
    assert_eq!(read(&bytes, 4).text, "Inside a form\nDeeper");
}

#[test]
fn a_glyph_stands_where_it_is_drawn() {
    let found = read(&simple(Form::Table), 0);
    assert_eq!(found.text, "Ridgeline page 1 of the plan");
    // `R` is 0.722 em wide in Helvetica at 14 points, from 20, 732 on.
    let [left, bottom, right, top] = box_of(&found.glyphs[0].quad);
    assert!((left - 20.0).abs() < 1e-9 && (right - 30.108).abs() < 1e-9);
    assert!(bottom < 732.0 && top > 732.0 + 0.7 * 14.0);
    for (glyph, c) in found.glyphs.iter().zip(found.text.chars()) {
        assert_eq!(found.text[glyph.start..glyph.end], c.to_string());
    }
    // Turned a quarter round, it reads upwards.
    let turned = read(&typed::build(Form::Table), 2);
    let quad = turned.glyphs[0].quad;
    assert!(quad.bottom_right.y > quad.bottom_left.y);
    assert!((quad.bottom_right.x - quad.bottom_left.x).abs() < 1e-9);
    assert!(quad.top_left.x < quad.bottom_left.x);
}

#[test]
fn a_selection_makes_one_quadrilateral_a_line() {
    let bytes = typed::build(Form::Table);
    let document = open(&bytes);
    let found = document.text(0).unwrap();
    let from = found.text.find("plan").unwrap();
    let to = found.text.find("Costs").unwrap() + 5;
    let quads = found.quads(from..to);
    assert_eq!(quads.len(), 2);
    let (first, second) = (box_of(&quads[0]), box_of(&quads[1]));
    assert!(first[0] > 60.0 && first[1] > second[1]);
    assert!((second[0] - 20.0).abs() < 0.01 && second[2] < 130.0);
    // It can be highlighted as it is.
    let mut mark = highlight(0, [0.0, 0.0, 1.0, 1.0], "selection");
    mark.quads = quads;
    assert!(document.highlight(&seen(&document), &[mark]).is_ok());
    assert!(found.quads(3..3).is_empty());
}

/// One page whose resources and content are given.
fn page(font: &str, content: &str) -> File {
    let mut made = file(&[Sheet::default()]);
    made.set(3, font);
    made.stream(5, "", content.as_bytes());
    made
}

#[test]
fn what_cannot_be_told_is_said_not_guessed() {
    let helvetica = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let show = "BT /F 14 Tf 20 700 Td (ab) Tj ET";
    let odd = [
        // A font of pictures, and codes no map explains.
        (
            "<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>",
            show,
            "\u{fffd}\u{fffd}",
        ),
        (
            "<< /Type /Font /Subtype /Type0 /BaseFont /X /Encoding /Identity-H \
             /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /X >>] >>",
            show,
            "\u{fffd}",
        ),
        // No such font, and content that isn't.
        (helvetica, "BT /G 14 Tf (ab) Tj ET", ""),
        (helvetica, "BT /F 14 Tf 20 700 Td (ab) Tj ET ) >", "ab"),
        (helvetica, "/Missing Do", ""),
    ];
    for (font, content, text) in odd {
        let found = read(&page(font, content).build(Form::Table), 0);
        assert_eq!(found.text, text, "{content}");
        assert!(!found.complete, "{content}");
    }
    // A picture among the content is passed over, whatever it holds.
    let picture = "BI /W 4 /H 1 /BPC 8 /CS /G ID (Tj EI2 \nEI BT /F 9 Tf 9 9 Td (after) Tj ET";
    let found = read(&page(helvetica, picture).build(Form::Table), 0);
    assert_eq!((found.text.as_str(), found.complete), ("after", true));
}

#[test]
fn a_page_that_takes_too_long_is_refused() {
    // Each form draws the next twice, 40 deep.
    let mut made = file(&[Sheet::default()]);
    for i in 0..40 {
        let next = 101 + i;
        let entries = format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /N {next} 0 R >> >>"
        );
        made.stream(100 + i, &entries, b"/N Do /N Do");
    }
    made.stream(140, "/Type /XObject /Subtype /Form /BBox [0 0 1 1]", b"");
    let body = made
        .body(4)
        .replace("/Resources <<", "/Resources << /XObject << /N 100 0 R >>");
    made.set(4, body);
    made.stream(5, "", b"/N Do");
    let bytes = made.build(Form::Table);
    let limits = Limits {
        steps: 100_000,
        ..Limits::default()
    };
    let refused = Document::open(&bytes, limits).unwrap().text(0).unwrap_err();
    assert_eq!(refused.0, "the file is too complex to edit");
    // One that draws itself ends too.
    let mut made = file(&[Sheet::default()]);
    let entries =
        "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /N 100 0 R >> >>";
    made.stream(100, entries, b"/N Do");
    let body = made
        .body(4)
        .replace("/Resources <<", "/Resources << /XObject << /N 100 0 R >>");
    made.set(4, body);
    made.stream(5, "", b"/N Do");
    let found = read(&made.build(Form::Table), 0);
    assert!(!found.complete);
    let few = Limits {
        glyphs: 5,
        ..Limits::default()
    };
    let bytes = simple(Form::Table);
    assert!(Document::open(&bytes, few).unwrap().text(0).is_err());
}

/// Content cut or changed anywhere is read as far as it goes.
#[test]
fn damaged_content_does_not_panic() {
    let content = "q 2 0 0 2 9 9 cm BT /F 14 Tf 9 Tc 80 Tz 20 70 Td [(a) -9 <62>] TJ T* (c) ' \
         1 2 (d) \" 1 0 0 1 3 4 Tm (e) Tj ET Q BI /W 1 ID x EI /N Do";
    let helvetica = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    for at in 0..content.len() {
        read(&page(helvetica, &content[..at]).build(Form::Table), 0);
        for c in ["(", "]", "<<", "-", "\0", "9e9", "/"] {
            let bent = format!("{}{c}{}", &content[..at], &content[at + 1..]);
            read(&page(helvetica, &bent).build(Form::Table), 0);
        }
    }
}
