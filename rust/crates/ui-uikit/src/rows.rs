//! What changed between two versions of a list. A table that is told only this keeps the
//! place of everything else, and VoiceOver keeps its focus.

use std::collections::BTreeMap;

/// Names a row for as long as it is there, with something that differs when the row does.
pub type Key<R> = (i64, R);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Rows of the old list that are gone.
    pub gone: Vec<usize>,
    /// Rows of the new list that weren't there.
    pub new: Vec<usize>,
    /// Rows of the new list that were there and look different.
    pub changed: Vec<usize>,
}

/// Nothing if rows have changed places, or if two have the same name. Load the table anew
/// then: UIKit ends the app over changes that don't add up.
pub fn changes<R: PartialEq>(old: &[Key<R>], new: &[Key<R>]) -> Option<Changes> {
    let places = |rows: &[Key<R>]| {
        let places = rows.iter().enumerate().map(|(at, (id, _))| (*id, at));
        let places: BTreeMap<i64, usize> = places.collect();
        (places.len() == rows.len()).then_some(places)
    };
    let (before, after) = (places(old)?, places(new)?);
    let mut changes = Changes::default();
    let mut last = None;
    for (at, (id, revision)) in new.iter().enumerate() {
        match before.get(id) {
            None => changes.new.push(at),
            Some(was) if last.is_some_and(|last| last > *was) => return None,
            Some(was) => {
                last = Some(*was);
                if old[*was].1 != *revision {
                    changes.changed.push(at);
                }
            }
        }
    }
    let gone = old.iter().enumerate();
    let gone = gone.filter(|(_, (id, _))| !after.contains_key(id));
    changes.gone = gone.map(|(at, _)| at).collect();
    Some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(rows: &[(i64, u8)]) -> Vec<Key<u8>> {
        rows.to_vec()
    }

    #[test]
    fn only_what_differs_is_told() {
        let old = keys(&[(1, 0), (2, 0), (3, 0), (-5, 0)]);
        assert_eq!(changes(&old, &old), Some(Changes::default()));
        // Older ones came, one was edited, one is gone, and one that waited was sent.
        let new = keys(&[(-9, 0), (1, 0), (3, 1), (4, 0)]);
        let found = changes(&old, &new).unwrap();
        assert_eq!(found.gone, [1, 3]);
        assert_eq!(found.new, [0, 3]);
        assert_eq!(found.changed, [2]);
        assert_eq!(old.len() - found.gone.len() + found.new.len(), new.len());
    }

    #[test]
    fn a_list_in_another_order_is_loaded_anew() {
        assert_eq!(
            changes(&keys(&[(1, 0), (2, 0)]), &keys(&[(2, 0), (1, 0)])),
            None
        );
        assert_eq!(changes(&keys(&[(1, 0)]), &keys(&[(1, 0), (1, 1)])), None);
        assert_eq!(changes(&keys(&[(1, 0), (1, 0)]), &keys(&[(1, 0)])), None);
    }

    #[test]
    fn an_empty_list_fills_and_empties() {
        let some = keys(&[(1, 0), (2, 0)]);
        assert_eq!(changes(&[], &some).unwrap().new, [0, 1]);
        assert_eq!(changes(&some, &[]).unwrap().gone, [0, 1]);
    }
}
