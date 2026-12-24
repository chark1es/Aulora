//! Damaged and hostile input: a refusal or a checked result, in bounded time,
//! and never a panic.

mod common;
mod fixtures;

use aulora_pdf::{Document, Limits};
use common::*;
use fixtures::document::{PAGES, Sheet, file, mixed};
use fixtures::{FORMS, File, Form};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::time::{Duration, Instant};

/// Open and, if that works, highlight the first page.
fn exercise(bytes: &[u8]) {
    let limits = Limits {
        stream: 1 << 20,
        inflated: 4 << 20,
        objects: 20_000,
        ..Limits::default()
    };
    let Ok(document) = Document::open(bytes, limits) else {
        return;
    };
    let Some(page) = document.pages().first() else {
        return;
    };
    let asked = [highlight(0, middle(page), "hostile")];
    // A result is reopened and checked before it is returned.
    let _ = document.highlight(&seen(&document), &asked);
}

fn samples() -> Vec<Vec<u8>> {
    let sheet = Sheet {
        extra: "/Annots 100 0 R".into(),
        ..Sheet::default()
    };
    let mut made = file(&[sheet, Sheet::default()]);
    made.set(100, "[101 0 R]");
    made.set(101, "<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] >>");
    FORMS.iter().map(|&form| made.build(form)).collect()
}

fn quickly(started: Instant) {
    let took = started.elapsed();
    assert!(took < Duration::from_secs(120), "{took:?}");
}

#[test]
fn truncated_and_bit_flipped_files_never_panic() {
    let started = Instant::now();
    let mut random = StdRng::seed_from_u64(4);
    for whole in samples() {
        for length in (0..whole.len()).step_by(11) {
            exercise(&whole[..length]);
        }
        for _ in 0..3_000 {
            let mut bytes = whole.clone();
            for _ in 0..random.random_range(1..4) {
                let at = random.random_range(0..bytes.len());
                bytes[at] ^= 1 << random.random_range(0..8);
            }
            exercise(&bytes);
        }
    }
    quickly(started);
}

#[test]
fn mutated_syntax_never_panics() {
    const PIECES: [&str; 20] = [
        "<<",
        ">>",
        "[",
        "]",
        "(",
        ")",
        "<",
        ">",
        "/",
        "%",
        "\\",
        " 0 R",
        " obj",
        "endobj",
        "stream",
        "xref",
        "trailer",
        " 99999999999999999999 ",
        " -1 ",
        "#",
    ];
    let started = Instant::now();
    let mut random = StdRng::seed_from_u64(5);
    for whole in samples() {
        for _ in 0..3_000 {
            let mut bytes = whole.clone();
            for _ in 0..random.random_range(1..5) {
                let at = random.random_range(0..bytes.len());
                let piece = PIECES[random.random_range(0..PIECES.len())].as_bytes();
                // Over what is there, so that offsets still hold.
                let end = (at + piece.len()).min(bytes.len());
                bytes[at..end].copy_from_slice(&piece[..end - at]);
            }
            exercise(&bytes);
        }
    }
    quickly(started);
}

fn made(change: impl FnOnce(&mut File)) -> File {
    let mut made = file(&[Sheet::default()]);
    change(&mut made);
    made
}

/// Each way an object can lead back to itself.
#[test]
fn cycles_end() {
    let started = Instant::now();
    let cases = [
        made(|f| f.set(PAGES, "<< /Type /Pages /Kids [2 0 R] /Count 1 >>")),
        made(|f| f.add(1, "/AcroForm << /Fields [30 0 R] >>")),
        made(|f| f.add(4, "/Annots 30 0 R")),
        made(|f| f.add(4, "/Contents2 30 0 R")),
        made(|f| f.add(4, "/CropBox 30 0 R")),
    ];
    for (i, mut case) in cases.into_iter().enumerate() {
        // A field that is its own kid, an array of itself, a reference to a
        // reference to itself.
        match i {
            1 => case.set(30, "<< /Kids [30 0 R] >>"),
            2 => case.set(30, "[30 0 R]"),
            _ => case.set(30, "30 0 R"),
        }
        for form in FORMS {
            exercise(&case.build(form));
        }
    }
    quickly(started);
}

/// A stream whose length is itself, a chain of sections that returns, and a
/// hybrid's stream that points at its own table.
#[test]
fn cycles_in_the_cross_reference_end() {
    let started = Instant::now();
    let whole = made(|_| {}).build(Form::Stream);
    let text = String::from_utf8_lossy(&whole).into_owned();
    assert!(text.contains("/Type /ObjStm"));
    let replace = |from: &str, to: &str| {
        let at = whole.windows(from.len()).position(|w| w == from.as_bytes());
        let at = at.expect("text to replace");
        [&whole[..at], to.as_bytes(), &whole[at + from.len()..]].concat()
    };
    // The object stream's number is one past the highest given.
    exercise(&replace("/N ", "/Length 7 0 R /N "));
    exercise(&replace("/N ", "/N 4000000000 /N2 "));
    exercise(&replace("/First ", "/First 99999999 /F2 "));
    exercise(&replace("/W [1 4 2]", "/W [8 8 8]"));
    exercise(&replace("/Index [", "/Index [0 4000000000 "));
    let table = made(|_| {}).build(Form::Hybrid);
    let text = String::from_utf8_lossy(&table).into_owned();
    let at = text.rfind("startxref\n").unwrap() + 10;
    let start = text[at..].lines().next().unwrap().to_owned();
    for entry in ["/Prev", "/XRefStm"] {
        let trailer = format!(
            "xref\n0 0\ntrailer\n<< /Size 30 /Root 1 0 R {entry} {} >>\n",
            table.len()
        );
        let mut bytes = table.clone();
        bytes.extend(trailer.bytes());
        bytes.extend(format!("startxref\n{}\n%%EOF\n", table.len()).bytes());
        assert!(!start.is_empty());
        exercise(&bytes);
    }
    quickly(started);
}

#[test]
fn deep_nesting_is_refused_without_overflow() {
    for (open, close) in [("[", "]"), ("<< /A ", ">>")] {
        let deep = format!("{}{}", open.repeat(200_000), close.repeat(200_000));
        let mut made = file(&mixed());
        made.set(100, deep);
        for form in FORMS {
            let bytes = made.build(form);
            let why = refused(&bytes);
            assert_eq!(
                why,
                "the file is too complex to edit",
                "{open} {form:?} {}",
                bytes.len()
            );
        }
    }
    // Stray tokens and strings nest too.
    let stray = format!("<< {} >>", "[".repeat(200_000));
    let mut made = file(&mixed());
    made.set(100, stray);
    assert_eq!(
        refused(&made.build(Form::Table)),
        "the file is too complex to edit"
    );
}
