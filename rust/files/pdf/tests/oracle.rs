//! Writes the cases that `oracle/` reads with PDFium and qpdf: rotated,
//! scanned and mixed-size pages in each form of cross-reference, the places
//! annotations can be, and random documents edited several times.

mod common;
mod fixtures;
#[path = "fixtures/marks.rs"]
mod marks;
#[path = "fixtures/random.rs"]
mod random;
#[path = "fixtures/typed.rs"]
mod typed;

use aulora_pdf::{Document, Flatten, Highlight, Limits, Mark};
use common::*;
use fixtures::cases;
use fixtures::document::{Sheet, file, mixed};
use fixtures::{FORMS, Form};
use rand::{SeedableRng, rngs::StdRng};
use random::edits;
use std::path::PathBuf;

fn out() -> PathBuf {
    let root = std::env::var_os("AULORA_PDF_OUT").expect("AULORA_PDF_OUT");
    PathBuf::from(root)
}

fn keep(name: &str, before: &[u8], asked: &[Highlight]) -> Vec<u8> {
    let document = open(before);
    let done = document.highlight(&seen(&document), asked).unwrap();
    cases::write(&out(), name, before, &done.bytes, document.pages(), asked);
    done.bytes
}

/// Every page of a document that has them all, its line of print or its dark
/// bands highlighted.
fn over_each(sheets: &[Sheet], name: &str) -> Vec<Highlight> {
    let pages = sheets.iter().enumerate();
    pages
        .map(|(i, sheet)| highlight(i, sheet.line(), &format!("{name}-{i}")))
        .collect()
}

#[test]
#[ignore = "writes cases for the oracle"]
fn rotated_scanned_and_mixed_pages() {
    for form in FORMS {
        let before = file(&mixed()).build(form);
        keep(
            &format!("mixed-{form:?}"),
            &before,
            &over_each(&mixed(), "a"),
        );
    }
}

#[test]
#[ignore = "writes cases for the oracle"]
fn annotations_in_each_place() {
    let note = "<< /Type /Annot /Subtype /Text /Rect [500 500 520 520] /NM (kept) >>";
    for form in FORMS {
        for (place, annots) in [
            ("direct", format!("[{note}]")),
            ("shared", "100 0 R".into()),
        ] {
            let sheet = Sheet {
                extra: format!("/Annots {annots}"),
                ..Sheet::default()
            };
            let sheets = [sheet.clone(), sheet];
            let mut made = file(&sheets);
            made.set(100, "[101 0 R]");
            made.set(101, note);
            let name = format!("annots-{place}-{form:?}");
            keep(&name, &made.build(form), &over_each(&sheets[..1], "a"));
        }
    }
}

#[test]
#[ignore = "writes cases for the oracle"]
fn several_edits_in_a_row() {
    for form in FORMS {
        let mut bytes = file(&mixed()).build(form);
        for round in 0..3 {
            let name = format!("row-{form:?}-{round}");
            bytes = keep(&name, &bytes, &over_each(&mixed()[..3], &name));
        }
    }
    let flushed = fixtures::flushed();
    keep("flushed", &flushed, &over_each(&[Sheet::default()], "a"));
    let mut aged = file(&[Sheet::default()]);
    aged.objects.get_mut(&4).unwrap().generation = 3;
    aged.set(2, "<< /Type /Pages /Kids [4 3 R] /Count 1 >>");
    for form in [Form::Table, Form::Stream] {
        let asked = over_each(&[Sheet::default()], "a");
        keep(&format!("generation-{form:?}"), &aged.build(form), &asked);
    }
}

/// Random documents, each edited once: its quadrilaterals turned by any angle.
#[test]
#[ignore = "writes cases for the oracle"]
fn random_documents() {
    let mut random = StdRng::seed_from_u64(21);
    for round in 0..60 {
        let before = random::document(&mut random);
        let pages = open(&before).pages().to_vec();
        let asked = edits(&mut random, &pages, &format!("{round}"));
        keep(&format!("random-{round:02}"), &before, &asked);
    }
}

/// Documents bent where readers differ: those the editor takes must read the
/// same to PDFium and qpdf before and after.
#[test]
#[ignore = "writes cases for the oracle"]
fn bent_documents() {
    let mut random = StdRng::seed_from_u64(41);
    for round in 0..440 {
        let before = random::varied(&mut random, round % random::KINDS);
        let Ok(document) = Document::open(&before, Limits::default()) else {
            continue;
        };
        let asked = edits(&mut random, document.pages(), &format!("{round}"));
        let Ok(done) = document.highlight(&seen(&document), &asked) else {
            continue;
        };
        let name = format!("bent-{:02}-{round:03}", round % random::KINDS);
        cases::write(
            &out(),
            &name,
            &before,
            &done.bytes,
            document.pages(),
            &asked,
        );
    }
}

/// Ink, a comment and a highlight on every page of each kind, and the copy
/// with them drawn in.
#[test]
#[ignore = "writes cases for the oracle"]
fn marks_and_flattened_copies() {
    for form in FORMS {
        let before = file(&mixed()).build(form);
        let document = open(&before);
        let mut asked = Vec::new();
        for page in document.pages() {
            // Moved to where every page shows them.
            let (dx, dy) = (page.crop.left + 10.0, page.crop.bottom + 10.0);
            let mut ink = marks::ink(page.number, "ink");
            for point in ink.strokes.iter_mut().flatten() {
                point.x += dx;
                point.y += dy;
            }
            let mut comment = marks::comment(page.number, "comment");
            comment.at.x += dx;
            comment.at.y += dy;
            asked.extend([Mark::Ink(ink), Mark::Comment(comment)]);
        }
        let after = document.annotate(&seen(&document), &asked).unwrap().bytes;
        let pages = document.pages();
        let name = format!("marks-{form:?}");
        cases::marked(&out(), &name, &before, &after, pages, &asked);

        let lines = over_each(&mixed(), "line").into_iter();
        // With words of its own, one would stay as it is.
        let lines = lines.map(|line| Highlight { note: None, ..line });
        asked.extend(lines.map(Mark::Highlight));
        let marked = document.annotate(&seen(&document), &asked).unwrap().bytes;
        for comments in [false, true] {
            let flat = open(&marked).flatten(Flatten { comments }).unwrap();
            let every: Vec<usize> = (0..pages.len()).collect();
            let name = format!("flat-{form:?}-{comments}");
            cases::flat(&out(), &name, &marked, &flat.bytes, &every, flat.kept);
        }
    }
}

#[test]
#[ignore = "writes cases for the oracle"]
fn text_of_each_kind() {
    let mut files = Vec::new();
    for form in FORMS {
        files.push((format!("text-typed-{form:?}"), typed::build(form)));
        files.push((format!("text-mixed-{form:?}"), file(&mixed()).build(form)));
    }
    for (name, bytes) in files {
        let document = open(&bytes);
        let pages = 0..document.pages().len();
        let pages: Vec<_> = pages.map(|p| document.text(p).unwrap()).collect();
        cases::text(&out(), &name, &bytes, &pages);
    }
}
