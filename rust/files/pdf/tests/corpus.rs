//! Not a test of anything committed: every PDF of a list of your own is opened,
//! left unchanged, and highlighted on one page. Each result is kept under
//! `AULORA_PDF_OUT` for the checks in `oracle/`. See the README.

mod common;
mod fixtures;

use aulora_pdf::{Document, Limits};
use common::*;
use fixtures::cases;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The paths given, one a line, or `@` and a file of them.
fn paths() -> Vec<String> {
    let list = std::env::var("AULORA_FILES_CORPUS").expect("AULORA_FILES_CORPUS");
    let list = match list.strip_prefix('@') {
        Some(file) => std::fs::read_to_string(file).expect("the list of paths"),
        None => list,
    };
    let pdf = |line: &&str| line.to_ascii_lowercase().ends_with(".pdf");
    list.lines().filter(pdf).map(str::to_owned).collect()
}

/// One file: what became of it, and the case written if it was edited.
fn one(number: usize, path: &str) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return "unreadable".into();
    };
    let document = match Document::open(&bytes, Limits::default()) {
        Ok(document) => document,
        Err(why) => return format!("refused: {why}"),
    };
    let same = document.highlight(&seen(&document), &[]).unwrap();
    assert!(same.bytes == bytes, "no edit changed {path}");
    let Some(page) = document.pages().get(document.pages().len() / 2) else {
        return "no pages".into();
    };
    let mut asked = highlight(page.number, middle(page), "aulora-corpus");
    (asked.color, asked.opacity) = ([1.0, 0.8, 0.1], 0.6);
    match document.highlight(&seen(&document), std::slice::from_ref(&asked)) {
        Err(why) => format!("edit refused: {why}"),
        Ok(done) => {
            assert!(done.bytes.starts_with(&bytes), "no prefix: {path}");
            if let Ok(out) = std::env::var("AULORA_PDF_OUT") {
                cases::write(
                    out.as_ref(),
                    &format!("corpus-{number:04}"),
                    &bytes,
                    &done.bytes,
                    document.pages(),
                    &[asked],
                );
                let case = std::path::Path::new(&out).join(format!("corpus-{number:04}/source"));
                std::fs::write(case, path).unwrap();
            }
            "edited".into()
        }
    }
}

#[test]
#[ignore = "needs AULORA_FILES_CORPUS"]
fn edit_the_corpus() {
    let mut tally = BTreeMap::new();
    let (mut panicked, mut slowest) = (0, (Duration::ZERO, String::new()));
    for (number, path) in paths().iter().enumerate() {
        let started = Instant::now();
        let verdict = std::panic::catch_unwind(|| one(number, path)).unwrap_or_else(|_| {
            panicked += 1;
            "panicked".into()
        });
        if started.elapsed() > slowest.0 {
            slowest = (started.elapsed(), path.clone());
        }
        println!("{verdict}\t{path}");
        *tally.entry(verdict).or_insert(0) += 1;
    }
    for (verdict, count) in &tally {
        println!("{count:5}  {verdict}");
    }
    println!("slowest {slowest:?}");
    assert_eq!(panicked, 0);
}
