//! What changed between two versions of a list. A table that is told only this keeps the
//! place of everything else, and VoiceOver keeps its focus.
//!
//! And which row a finger meant, if they have just moved.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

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

/// Nobody sees that rows have moved and stops their finger faster than this.
const REACTION: Duration = Duration::from_millis(400);

/// Where a row was on the screen, from its top to its bottom, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub id: i64,
    pub top: f64,
    pub bottom: f64,
}

/// What a touch counts for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meant {
    /// What lies there now.
    Now,
    /// The row with this name, wherever it is now.
    Row(i64),
}

/// How the rows were before they moved, the oldest first, each with the moment when that ended.
#[derive(Debug, Default)]
pub struct Moves(Vec<(Instant, Vec<Place>)>);

impl Moves {
    /// The rows move now, and this is how they were.
    pub fn moved(&mut self, were: Vec<Place>, now: Instant) {
        self.0.retain(|(until, _)| *until + REACTION > now);
        self.0.push((now, were));
    }

    /// Somebody scrolls, so they have seen the rows where they are now.
    pub fn forget(&mut self) {
        self.0.clear();
    }

    /// For a touch at this height, which began at that moment.
    pub fn meant(&self, height: f64, began: Instant) -> Meant {
        let seen = self.0.iter().find(|(until, _)| *until + REACTION > began);
        let there = seen.and_then(|(_, rows)| {
            let mut rows = rows.iter();
            rows.find(|row| (row.top..row.bottom).contains(&height))
        });
        there.map_or(Meant::Now, |row| Meant::Row(row.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of 50 points each, from this height on.
    fn stand(ids: &[i64], from: f64) -> Vec<Place> {
        let each = ids.iter().enumerate();
        let each = each.map(|(at, id)| {
            let top = from + at as f64 * 50.;
            Place {
                id: *id,
                top,
                bottom: top + 50.,
            }
        });
        each.collect()
    }

    #[test]
    fn a_touch_counts_for_the_row_that_was_there_when_somebody_aimed() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut moves = Moves::default();
        assert_eq!(moves.meant(120., after(0)), Meant::Now);
        // A line about the connection stood above them, and goes. So all of them move up.
        moves.moved(stand(&[1, 2, 3], 50.), after(1_000));
        assert_eq!(moves.meant(120., after(1_100)), Meant::Row(2));
        assert_eq!(moves.meant(120., after(1_399)), Meant::Row(2));
        assert_eq!(moves.meant(120., after(1_400)), Meant::Now);
        // Where the line was, there was no row.
        assert_eq!(moves.meant(20., after(1_100)), Meant::Now);
        assert_eq!(moves.meant(200., after(1_100)), Meant::Now);
        moves.forget();
        assert_eq!(moves.meant(120., after(1_100)), Meant::Now);
    }

    #[test]
    fn of_two_moves_the_first_counts_for_as_long_as_nobody_can_know_of_it() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut moves = Moves::default();
        moves.moved(stand(&[1, 2], 0.), after(0));
        moves.moved(stand(&[9, 1, 2], 0.), after(200));
        assert_eq!(moves.meant(60., after(300)), Meant::Row(2));
        assert_eq!(moves.meant(60., after(500)), Meant::Row(1));
        assert_eq!(moves.meant(60., after(600)), Meant::Now);
        // What is over isn't kept.
        moves.moved(stand(&[1], 0.), after(5_000));
        assert_eq!(moves.0.len(), 1);
    }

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
