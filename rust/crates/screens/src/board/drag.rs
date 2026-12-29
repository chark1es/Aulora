//! What a finger means that carries a card over a board. The app knows where the finger and the
//! rows are, and this decides what follows from it. The card is let go with
//! [`Client::drop_card`](crate::Client::drop_card).

use std::time::{Duration, Instant};

/// As near as this to an edge of the cards, a finger wants the column on that side. In the
/// steps of the screen that look the same on every phone.
pub const EDGE: f32 = 36.;
/// For so long it has to stay there. Whoever only passes by wants no other column.
const PAUSE: Duration = Duration::from_millis(600);
/// And for so long until the one after that, because they look at the first one now.
const LOOK: Duration = Duration::from_millis(1_200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The column before the one in view.
    Before,
    Next,
}

/// The side whose edge a finger is near, that is `x` from the left of the cards.
pub fn side(x: f64, width: f64, near: f64, right_to_left: bool) -> Option<Side> {
    let (left, right) = if right_to_left {
        (Side::Next, Side::Before)
    } else {
        (Side::Before, Side::Next)
    };
    if x < near {
        Some(left)
    } else if x > width - near {
        Some(right)
    } else {
        None
    }
}

/// How far the cards scroll with the next step for a finger that is `y` below their top: down, or
/// up if it is negative. It is `most` right at the edge, and nothing further than `near` from it.
pub fn scrolled(y: f64, height: f64, near: f64, most: f64) -> f64 {
    let into = |far: f64| (far / near).clamp(0., 1.);
    (into(y - (height - near)) - into(near - y)) * most
}

/// The edge that the finger is near, and when the next column comes for it.
#[derive(Debug, Default)]
pub struct Edge(Option<(Side, Instant)>);

impl Edge {
    /// The finger is near this edge now, or near none. The answer is the column that comes into
    /// view for it. Whoever stays there gets one after the other.
    pub fn at(&mut self, side: Option<Side>, now: Instant) -> Option<Side> {
        let due = self.0.filter(|(own, _)| Some(*own) == side);
        let goes = due.is_some_and(|(_, due)| now >= due);
        if goes || due.is_none() {
            let wait = if goes { LOOK } else { PAUSE };
            self.0 = side.map(|side| (side, now + wait));
        }
        side.filter(|_| goes)
    }

    /// Ask [`Self::at`] again after so long, also if the finger rests. Nothing while it is near
    /// no edge.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let (_, due) = self.0?;
        Some(due.saturating_duration_since(now))
    }
}

/// A row that is laid out: its place in the list, and from where to where it reaches.
pub type Stand = (usize, f64, f64);

/// Where the gap for the card belongs among the rows, if the middle of the card is at this
/// height. The gap is a row too, at the place `at`. It goes past another one with the middle of
/// that, so it never jumps back and forth between two rows of different heights.
pub fn gap(stands: &[Stand], at: usize, middle: f64) -> usize {
    let others = || stands.iter().filter(move |(place, ..)| *place != at);
    // Without the gap, everything below it is one place further up.
    let places = others().map(|(place, ..)| place - usize::from(*place > at));
    let Some(first) = places.min() else {
        return at;
    };
    let above = others().filter(|(_, top, bottom)| (top + bottom) / 2. < middle);
    first + above.count()
}

/// The rows below the place where a card is let go, for `drop_card`. `keys` are those in the column,
/// and the card goes in front of the one at `place`, where it doesn't count itself.
pub fn below(keys: impl IntoIterator<Item = i64>, card: i64, place: usize) -> Vec<i64> {
    let others = keys.into_iter().filter(|key| *key != card);
    others.skip(place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_comes_only_for_a_finger_that_stays_at_the_edge() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut edge = Edge::default();
        assert_eq!(edge.at(None, start), None);
        assert_eq!(edge.wait(start), None);
        assert_eq!(edge.at(Some(Side::Next), after(100)), None);
        assert_eq!(edge.at(Some(Side::Next), after(400)), None);
        assert_eq!(edge.wait(after(400)), Some(Duration::from_millis(300)));
        // Away and back again counts from the start.
        assert_eq!(edge.at(None, after(500)), None);
        assert_eq!(edge.at(Some(Side::Next), after(600)), None);
        assert_eq!(edge.at(Some(Side::Next), after(1_100)), None);
        assert_eq!(edge.at(Some(Side::Next), after(1_200)), Some(Side::Next));
        // The one after that needs longer.
        assert_eq!(edge.at(Some(Side::Next), after(2_300)), None);
        assert_eq!(edge.at(Some(Side::Next), after(2_400)), Some(Side::Next));
        assert_eq!(edge.at(Some(Side::Before), after(2_500)), None);
    }

    #[test]
    fn an_edge_leads_to_the_side_that_it_is_on() {
        assert_eq!(side(10., 400., 36., false), Some(Side::Before));
        assert_eq!(side(390., 400., 36., false), Some(Side::Next));
        assert_eq!(side(200., 400., 36., false), None);
        // A finger can leave the cards sideways.
        assert_eq!(side(-5., 400., 36., false), Some(Side::Before));
        // Everything is mirrored in Arabic and Hebrew.
        assert_eq!(side(10., 400., 36., true), Some(Side::Next));
    }

    #[test]
    fn the_cards_scroll_only_near_the_top_and_the_bottom() {
        let far = |y| scrolled(y, 600., 40., 12.);
        assert_eq!([far(300.), far(40.), far(560.)], [0.; 3]);
        assert_eq!([far(20.), far(-100.)], [-6., -12.]);
        assert_eq!([far(580.), far(900.)], [6., 12.]);
    }

    #[test]
    fn the_gap_passes_a_row_at_its_middle_and_stays_there() {
        // The gap is the first row, 50 high, and below it are one of 100 and one of 40.
        let stands = [(0, 0., 50.), (1, 50., 150.), (2, 150., 190.)];
        assert_eq!(gap(&stands, 0, 25.), 0);
        assert_eq!(gap(&stands, 0, 99.), 0);
        assert_eq!(gap(&stands, 0, 101.), 1);
        assert_eq!(gap(&stands, 0, 180.), 2);
        // After that, at the same height, it doesn't go back.
        let after = [(0, 0., 100.), (1, 100., 150.), (2, 150., 190.)];
        assert_eq!(gap(&after, 1, 101.), 1);
        assert_eq!(gap(&after, 1, 49.), 0);
        // The rows above are out of view.
        let deep = [(7, 0., 50.), (8, 50., 100.), (9, 100., 150.)];
        assert_eq!(gap(&deep, 8, 75.), 8);
        assert_eq!(gap(&deep, 8, 10.), 7);
        assert_eq!(gap(&deep, 8, 130.), 9);
        // It is above everything in view, such as after the list has scrolled.
        assert_eq!(gap(&deep, 2, 75.), 7);
        // Nothing else is in this column.
        assert_eq!(gap(&[(0, 0., 50.)], 0, 400.), 0);
    }

    #[test]
    fn a_card_is_let_go_above_the_rows_below_the_gap() {
        assert_eq!(below([1, 2, 3, 4], 2, 1), [3, 4]);
        assert_eq!(below([1, 2, 3, 4], 2, 0), [1, 3, 4]);
        assert!(below([1, 3], 2, 2).is_empty());
    }
}
