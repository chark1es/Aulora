//! From where the next edit goes on. **Only here is that decided, for all kinds of documents.**
//!
//! Somebody types on while a save is on its way, and what they typed then goes out with the revision in
//! that save's answer. They have seen nothing of what others did meanwhile. So a revision only passes as
//! theirs if it is proven that nothing but their own change made it. Any other one gets a mark:
//!
//! - In Docs and Slides, steps count paragraphs and slides, and nothing is known under a revision with the
//!   mark. So nothing goes on from there until the document has been read again.
//! - In Sheets, steps name their cells. What the person saw, with what they have written into it, is known
//!   under the marked revision. A step whose own place is compared with that goes on, and one that needs
//!   the very version doesn't.
use aulora_api::files::{EditedGoogle, Review};

/// At the end of a revision that isn't proven. Google has none that end like this, and clients give it
/// back as it is.
const OPEN: char = '+';

/// What shows that a save was the only change since the person has looked.
pub(super) enum Proof {
    /// Google took it for no other revision than the one that they saw, and says that this one came of
    /// it.
    Made(String),
    /// Nothing does. Google has no revisions there, or it could put others' changes together with this
    /// one, or its answer was lost.
    Missing,
}

/// How the steps of an edit say where they belong.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Places {
    /// By their number, so whatever others have added moves them.
    Counted,
    /// By a name, and what stands there is compared before every edit.
    Named,
}

/// What a look at the document after a save has shown.
#[derive(Default)]
pub(super) struct Looked {
    /// It was compared with what the edit should have made.
    pub checked: bool,
    /// Something else in it is different, too.
    pub differs: bool,
    pub review: Vec<Review>,
}

/// The name of a revision that isn't proven.
pub(super) fn open(revision: &str) -> String {
    format!("{revision}{OPEN}")
}

/// The revision that was read, whether it is proven or not.
pub(super) fn read(revision: &str) -> &str {
    revision.trim_end_matches(OPEN)
}

impl Proof {
    /// `only` says that Google was asked to take the edit for nothing but the revision that the person
    /// saw, and `made` is what it says that came of it.
    pub fn of(only: bool, made: Option<String>) -> Self {
        made.filter(|_| only).map_or(Self::Missing, Self::Made)
    }

    /// The answer to a save that is in the document. `found` is the revision that was read after it.
    pub fn saved(self, found: Option<String>, places: Places, looked: Looked) -> EditedGoogle {
        let Looked {
            checked,
            differs,
            review,
        } = looked;
        let is_other = differs || !review.is_empty();
        let is_own = !is_other && matches!(&self, Self::Made(made) if Some(made) == found.as_ref());
        // Then nobody can say which places the next steps would count, or what stands there.
        let stops = !is_own && (places == Places::Counted || !checked);
        EditedGoogle::Saved {
            revision: found.map(|found| if is_own { found } else { open(&found) }),
            merged: is_other || stops,
            checked,
            review,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(proof: Proof, places: Places, looked: Looked) -> (String, bool) {
        match proof.saved(Some("r2".into()), places, looked) {
            EditedGoogle::Saved {
                revision, merged, ..
            } => (revision.unwrap(), merged),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_a_revision_that_google_made_of_this_edit_alone_is_passed_on() {
        let looked = |checked| Looked {
            checked,
            ..Looked::default()
        };
        let differs = Looked {
            checked: true,
            differs: true,
            ..Looked::default()
        };
        let made = |only, name: &str| Proof::of(only, Some(name.into()));
        let (counted, named) = (Places::Counted, Places::Named);
        let own = ("r2".to_owned(), false);
        assert_eq!(answer(made(true, "r2"), counted, looked(true)), own);
        // Nobody knows how a new tab should look, and Google says that it is all there is.
        assert_eq!(answer(made(true, "r2"), counted, looked(false)), own);
        let open = |stops| ("r2+".to_owned(), stops);
        for (proof, places, looked, stops) in [
            // Somebody has written after it.
            (made(true, "r1"), counted, looked(true), true),
            // Google could put it together with others' changes.
            (made(false, "r2"), counted, looked(true), true),
            (Proof::of(true, None), counted, looked(true), true),
            (made(true, "r2"), counted, differs, true),
            // Cells are compared before every edit, but not if nobody could look.
            (Proof::Missing, named, looked(true), false),
            (Proof::Missing, named, looked(false), true),
        ] {
            assert_eq!(answer(proof, places, looked), open(stops));
        }
        assert_eq!((read("r2+"), read("r2")), ("r2", "r2"));
    }
}
