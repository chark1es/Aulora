//! Damaged and hostile input: a refusal or a checked result, in bounded time,
//! and never a panic.

mod common;
mod fixtures;

use aulora_documents::{CellContent, CellEdit, Document, Edit, Format, Limits, Outline};
use common::*;
use fixtures::{
    deck, memo, unzip,
    workbook::{self, Book, number, row, sheet},
    zip,
};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::time::{Duration, Instant};

/// Open, read and try an edit of the first thing there is.
fn exercise(format: Format, bytes: &[u8]) {
    let limits = Limits {
        part: 1 << 20,
        total: 4 << 20,
        nodes: 50_000,
        ..Limits::default()
    };
    let Ok(document) = Document::open(format, bytes, limits) else {
        return;
    };
    let Ok(outline) = document.outline() else {
        return;
    };
    let typed = |seen: &str| change(seen, 0, 0, "x");
    let edit = match outline {
        Outline::Word(found) => found.first().map(|p| Edit::Word {
            paragraph: 0,
            change: typed(&p.text),
        }),
        Outline::Slides(found) => found
            .first()
            .and_then(|s| s.shapes.first())
            .and_then(|s| s.paragraphs.first())
            .map(|p| Edit::Slide {
                slide: 0,
                shape: 0,
                paragraph: 0,
                change: typed(&p.text),
            }),
        Outline::Sheets(found) => found.first().map(|sheet| {
            Edit::Cell(CellEdit {
                sheet: sheet.name.clone(),
                cell: "B7".into(),
                seen: sheet
                    .cells
                    .iter()
                    .find(|c| c.address == "B7")
                    .map_or(CellContent::Empty, |c| c.content.clone()),
                content: CellContent::Number(123.0),
            })
        }),
    };
    // A result was reopened and checked before it was returned.
    let _ = edit.map(|edit| document.apply(&[edit]));
}

fn samples() -> [(Format, Vec<u8>); 3] {
    [
        (Format::Docx, memo::memo()),
        (Format::Xlsx, workbook::budget()),
        (Format::Pptx, deck::deck()),
    ]
}

#[test]
fn truncated_and_bit_flipped_packages_never_panic() {
    let started = Instant::now();
    let mut random = StdRng::seed_from_u64(4);
    for (format, whole) in samples() {
        for length in (0..whole.len()).step_by(7) {
            exercise(format, &whole[..length]);
        }
        for _ in 0..600 {
            let mut bytes = whole.clone();
            for _ in 0..random.random_range(1..4) {
                let at = random.random_range(0..bytes.len());
                bytes[at] ^= 1 << random.random_range(0..8);
            }
            exercise(format, &bytes);
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "{:?}",
        started.elapsed()
    );
}

/// Damage inside the XML, which the archive's checksums would otherwise catch.
#[test]
fn mutated_parts_never_panic() {
    const PIECES: [&str; 14] = [
        "<",
        ">",
        "/",
        "\"",
        "&",
        "=",
        ":",
        "!",
        "A1",
        "99999999",
        " xmlns=\"\"",
        "<![CDATA[x]]>",
        "'",
        "(",
    ];
    let started = Instant::now();
    let mut random = StdRng::seed_from_u64(5);
    for (format, whole) in samples() {
        let parts = unzip(&whole);
        for _ in 0..1500 {
            let mut parts = parts.clone();
            let which = random.random_range(0..parts.len());
            let content = &mut parts[which].1;
            let at = random.random_range(0..content.len());
            let end = (at + random.random_range(0..12)).min(content.len());
            let piece = PIECES[random.random_range(0..PIECES.len())];
            content.splice(at..end, piece.bytes());
            let entries: Vec<(&str, &[u8])> =
                parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
            exercise(format, &zip(&entries));
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn random_formulas_are_refused_or_written_never_a_panic() {
    const PIECES: [&str; 24] = [
        "A1", "B", "1", "$", ":", "!", "'", "\"", "(", ")", "[", "]", "{", "}", ",", ";", "#",
        "SUM", "+", " ", "Sheet", "é", ".", "@",
    ];
    let bytes = workbook::budget();
    let document = open(Format::Xlsx, &bytes);
    let mut random = StdRng::seed_from_u64(6);
    let started = Instant::now();
    for _ in 0..1500 {
        let text: String = (0..random.random_range(1..12))
            .map(|_| PIECES[random.random_range(0..PIECES.len())])
            .collect();
        let edit = Edit::Cell(CellEdit {
            sheet: "Costs".into(),
            cell: "D9".into(),
            seen: CellContent::Empty,
            content: CellContent::Formula(text),
        });
        let _ = document.apply(&[edit]);
    }
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "{:?}",
        started.elapsed()
    );
}

/// One long shared string in very many cells would be copied for each.
#[test]
fn copied_text_is_bounded() {
    let cells: String = (1..=2000)
        .map(|n| format!("<row r=\"{n}\"><c r=\"A{n}\" t=\"s\"><v>0</v></c></row>"))
        .collect();
    let mut book = workbook::Book::new(vec![("Data", workbook::sheet("", &cells, ""))]);
    let long = "x".repeat(30_000);
    book.shared_strings(&[&long]);
    let bytes = book.build();
    let limits = Limits {
        total: 8 << 20,
        ..Limits::default()
    };
    let document = Document::open(Format::Xlsx, &bytes, limits).unwrap();
    let why = document.outline().unwrap_err().0;
    assert_eq!(why, "the sheet's text is too large to edit");
}

/// Each new cell looks up its column's format, which must not mean reading the
/// sheet again.
#[test]
fn many_new_cells_in_a_long_sheet_are_set_in_bounded_time() {
    let value = |at: u32| {
        [
            number(&format!("A{at}"), 1.0),
            number(&format!("B{at}"), 1.0),
        ]
    };
    let rows: String = (1..=30_000).map(|at| row(at, &value(at))).collect();
    let columns = "<cols><col min=\"4\" max=\"4\" style=\"3\"/></cols>";
    let bytes = Book::new(vec![("Data", sheet(columns, &rows, ""))]).build();
    let edits: Vec<Edit> = (1..=10_000)
        .map(|at| {
            Edit::Cell(CellEdit {
                sheet: "Data".into(),
                cell: format!("F{at}"),
                seen: CellContent::Empty,
                content: CellContent::Number(2.0),
            })
        })
        .collect();
    let started = Instant::now();
    apply(Format::Xlsx, &bytes, &edits).unwrap();
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}
