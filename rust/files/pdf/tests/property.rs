//! Random documents and several random edits on each: the file before is always
//! the start of the file after, the pages stay, and each highlight is added to
//! its page after what was there. The seeds are fixed. `oracle.rs` hands the
//! same documents to independent readers.

mod common;
mod fixtures;
#[path = "fixtures/random.rs"]
mod random;

use aulora_pdf::{Document, Limits};
use common::*;
use rand::{SeedableRng, rngs::StdRng};
use random::edits;

#[test]
fn random_edits_keep_everything_else() {
    let mut random = StdRng::seed_from_u64(11);
    for round in 0..300 {
        let mut bytes = random::document(&mut random);
        let pages = open(&bytes).pages().to_vec();
        let mut expected = 0;
        for edit in 0..3 {
            let asked = edits(&mut random, &pages, &format!("{round}-{edit}"));
            let done = apply(&bytes, &asked).unwrap();
            let added = appended(&bytes, &done.bytes);
            assert_eq!(open(&done.bytes).pages(), pages);
            let mut highlighted: Vec<usize> = asked.iter().map(|h| h.page).collect();
            highlighted.sort_unstable();
            highlighted.dedup();
            let replaced: Vec<_> = done.replaced.iter().map(|id| id.number).collect();
            let wanted: Vec<_> = highlighted.iter().map(|&p| pages[p].id.number).collect();
            assert_eq!(replaced, wanted);
            let made = added.matches("/Subtype /Highlight").count();
            assert_eq!(made, asked.len());
            expected += made;
            bytes = done.bytes;
        }
        // Every one of them is still on its page: its name is taken.
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(text.matches("/Subtype /Highlight").count(), expected);
    }
}

/// Each bent document is refused or edited like any other; `oracle.rs` hands
/// the edited ones to the readers.
#[test]
fn bent_documents_are_refused_or_edited_soundly() {
    let mut random = StdRng::seed_from_u64(31);
    let mut edited = [0; random::KINDS];
    let mut refused = [0; random::KINDS];
    for round in 0..660 {
        let kind = round % random::KINDS;
        let bytes = random::varied(&mut random, kind);
        let applied = Document::open(&bytes, Limits::default()).and_then(|document| {
            let asked = edits(&mut random, document.pages(), &format!("{round}"));
            document.highlight(&seen(&document), &asked)
        });
        match applied {
            Ok(done) => {
                appended(&bytes, &done.bytes);
                open(&done.bytes);
                edited[kind] += 1;
            }
            Err(_) => refused[kind] += 1,
        }
    }
    println!("edited {edited:?}\nrefused {refused:?}");
    // A kind that is never accepted shows nothing to the readers.
    assert!(edited.iter().filter(|&&n| n > 0).count() >= 9, "{edited:?}");
    assert!(
        refused.iter().filter(|&&n| n > 0).count() >= 9,
        "{refused:?}"
    );
}
