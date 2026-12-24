//! Shorthands for the editor's tests.
#![allow(dead_code)]

use aulora_pdf::{Applied, Date, Document, Highlight, Limits, Page, Quad, Rect, Refusal, Seen};

pub fn open(bytes: &[u8]) -> Document<'_> {
    Document::open(bytes, Limits::default()).unwrap_or_else(|why| panic!("refused: {why}"))
}

pub fn refused(bytes: &[u8]) -> &'static str {
    match Document::open(bytes, Limits::default()) {
        Ok(_) => panic!("not refused"),
        Err(why) => why.0,
    }
}

pub fn rect([left, bottom, right, top]: [f64; 4]) -> Rect {
    Rect {
        left,
        bottom,
        right,
        top,
    }
}

pub fn highlight(page: usize, over: [f64; 4], name: &str) -> Highlight {
    Highlight {
        page,
        quads: vec![Quad::upright(rect(over))],
        color: [1.0, 0.85, 0.2],
        opacity: 0.8,
        author: "Mira".into(),
        note: Some("check this".into()),
        date: Date {
            year: 2026,
            month: 12,
            day: 23,
            hour: 10,
            minute: 30,
            second: 0,
        },
        name: name.into(),
    }
}

pub fn seen(document: &Document) -> Seen {
    Seen {
        page_count: document.pages().len(),
        pages: document.pages().to_vec(),
    }
}

pub fn apply(bytes: &[u8], highlights: &[Highlight]) -> Result<Applied, Refusal> {
    let document = open(bytes);
    document.highlight(&seen(&document), highlights)
}

/// The box a page shows, a little in from its edges.
pub fn middle(page: &Page) -> [f64; 4] {
    let shown = page.crop;
    let (width, height) = (shown.right - shown.left, shown.top - shown.bottom);
    [
        shown.left + width * 0.2,
        shown.bottom + height * 0.45,
        shown.left + width * 0.8,
        shown.bottom + height * 0.5,
    ]
}

/// What an update appended, as text.
pub fn appended(before: &[u8], after: &[u8]) -> String {
    assert!(after.starts_with(before), "the original isn't the prefix");
    String::from_utf8_lossy(&after[before.len()..]).into_owned()
}
