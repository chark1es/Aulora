//! Random documents and several random edits on each: the file before is always
//! the start of the file after, the pages stay, and each highlight is added to
//! its page after what was there. The seeds are fixed. `oracle.rs` hands the
//! same documents to independent readers.

mod common;
mod fixtures;
#[path = "fixtures/random.rs"]
mod random;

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
