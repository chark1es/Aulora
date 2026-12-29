//! Which row a finger meant, if the rows have just moved. A line about the connection comes or
//! goes above them, or a new row comes in, and whoever taps right then would open the neighbour
//! of what they aimed at.

use std::time::{Duration, Instant};

use crate::view::Row;

/// Nobody sees that something has moved or come, and stops their finger, faster than this.
pub const REACTION: Duration = Duration::from_millis(400);

/// Where a row is on the screen, from its top to its bottom, in whatever the app measures with.
/// Zero is a place that doesn't move with the rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub id: i64,
    pub top: f64,
    pub bottom: f64,
}

/// What a touch counts for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Meant {
    /// What lies there now.
    #[default]
    Now,
    /// The row with this name, wherever it is now.
    Row(i64),
}

impl Meant {
    /// Whether what is in the row counts for itself, such as a link, a reaction or a quote.
    /// Whoever hits one in a row that has just moved aimed at the row and not at that, so the
    /// touch is one on the row.
    pub fn counts_parts(self) -> bool {
        self == Self::Now
    }

    /// The row that a touch on `hit` counts for, also one on the button at its end. Nothing if
    /// the one that somebody meant is gone, because no other one takes its place.
    pub fn row(self, hit: Option<&Row>, rows: &[Row]) -> Option<Row> {
        match self {
            Self::Now => hit.cloned(),
            Self::Row(id) => rows.iter().find(|row| row.id == id).cloned(),
        }
    }
}

/// How the rows were before they moved, the oldest first, each with the moment when that ended.
#[derive(Debug, Default)]
pub struct Moves(Vec<(Instant, Vec<Place>)>);

impl Moves {
    /// The rows move now, and this is how they were. Nobody aims at rows that aren't there yet.
    pub fn moved(&mut self, were: Vec<Place>, now: Instant) {
        self.0.retain(|(until, _)| *until + REACTION > now);
        if !were.is_empty() {
            self.0.push((now, were));
        }
    }

    /// Somebody scrolls, so they have seen the rows where they are now.
    pub fn forget(&mut self) {
        self.0.clear();
    }

    /// For a touch at this height, which began at that moment.
    pub fn meant(&self, height: f64, began: Instant) -> Meant {
        let there = self.there(height, began);
        there.map_or(Meant::Now, |row| Meant::Row(row.id))
    }

    /// The row that somebody saw at this height, where it was then.
    fn there(&self, height: f64, began: Instant) -> Option<&Place> {
        let (_, rows) = self.0.iter().find(|(until, _)| *until + REACTION > began)?;
        let mut rows = rows.iter();
        rows.find(|row| (row.top..row.bottom).contains(&height))
    }
}

/// The same for a system that only says where the rows are once it has moved them.
#[derive(Debug, Default)]
pub struct Aim {
    moves: Moves,
    /// Where they were last.
    stand: Vec<Place>,
    meant: Meant,
}

impl Aim {
    /// The system has laid out the rows, and they are here now.
    pub fn laid_out(&mut self, places: Vec<Place>, now: Instant) {
        if places != self.stand {
            let were = std::mem::replace(&mut self.stand, places);
            self.moves.moved(were, now);
        }
    }

    /// They are here now, without any layout: a mouse or a screen reader went there.
    pub fn went(&mut self, places: Vec<Place>) {
        self.stand = places;
    }

    /// A finger has scrolled them here, and whoever did that has seen it.
    pub fn settled(&mut self, places: Vec<Place>) {
        self.moves.forget();
        self.went(places);
    }

    /// They are all further down by this much, without any layout. It counts as a move, unless
    /// somebody did that and has seen it.
    pub fn scrolled(&mut self, by: f64, is_seen: bool, now: Instant) {
        let there = self.stand.iter().map(|place| Place {
            top: place.top + by,
            bottom: place.bottom + by,
            ..*place
        });
        let there = there.collect();
        if is_seen {
            self.settled(there);
        } else {
            self.laid_out(there, now);
        }
    }

    /// Somebody begins to scroll, so this touch is for no row.
    pub fn scrolls(&mut self) {
        self.moves.forget();
        self.meant = Meant::Now;
    }

    /// A finger comes down at this height. A row that is still where it was is hit as it is,
    /// with whatever is in it.
    pub fn touched(&mut self, height: f64, now: Instant) {
        let there = self.moves.there(height, now);
        let moved = there.filter(|row| !self.stand.contains(row));
        self.meant = moved.map_or(Meant::Now, |row| Meant::Row(row.id));
    }

    /// What the last touch counts for. A long press that does nothing goes on as a tap.
    pub fn meant(&self) -> Meant {
        self.meant
    }

    /// The same, once it has done something. A screen reader chooses a row without any touch.
    pub fn take(&mut self) -> Meant {
        std::mem::take(&mut self.meant)
    }
}

/// When something came by itself to where something else was, such as the buttons of a call that
/// rings, or a whole screen in place of another. Whoever answers a call by accident is heard, and
/// whoever aimed at "Leave call" may press "Send". Only for what no tap has asked for.
///
/// It is about fingers. What somebody chooses with a screen reader has been read out to them, so
/// that always counts: don't ask, or say that there was no finger.
#[derive(Clone, Copy, Debug)]
pub struct Came(Instant);

impl Came {
    pub fn at(now: Instant) -> Self {
        Self(now)
    }

    /// Whether a tap was for them. `began` says when its finger came down, however long it stayed.
    /// Nothing if somebody chose the button without one, with a screen reader that has read it
    /// out: that always counts.
    pub fn counts(self, began: Option<Instant>) -> bool {
        began.is_none_or(|began| began >= self.0 + REACTION)
    }
}

/// Something that lies over the screen and comes by itself, such as the card of a call that rings,
/// by the name of what it is about. It also goes by itself, when the caller gives up, and then
/// something else is where its buttons were: such as "Call".
#[derive(Debug)]
pub struct Over<T> {
    here: Option<T>,
    /// Somebody has pressed one of its buttons.
    is_used: bool,
    came: Option<Came>,
}

impl<T> Default for Over<T> {
    fn default() -> Self {
        Self {
            here: None,
            is_used: false,
            came: None,
        }
    }
}

impl<T: PartialEq> Over<T> {
    /// This lies there now, or nothing. It may be said as often as somebody likes, also if the
    /// same is only drawn anew.
    pub fn shows(&mut self, here: Option<T>, now: Instant) {
        if self.here == here {
            return;
        }
        // Whoever has sent it away waits for nothing. But they haven't seen the next one, and
        // may have tapped twice.
        let is_own = std::mem::take(&mut self.is_used) && here.is_none();
        self.came = (!is_own).then(|| Came::at(now));
        self.here = here;
    }

    pub fn is_there(&self) -> bool {
        self.here.is_some()
    }

    /// Somebody presses one of its buttons. Say it before that does anything.
    pub fn used(&mut self) {
        self.is_used = true;
    }

    /// Whether a touch counts where it lies, or where it lay last. See [`Came::counts`].
    pub fn counts(&self, began: Option<Instant>) -> bool {
        self.came.is_none_or(|came| came.counts(began))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Action;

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

    /// Android's list: it says where the rows are after each layout, moved or not.
    #[test]
    fn only_a_layout_that_moves_rows_counts() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut aim = Aim::default();
        // The list has just opened. There was nothing to aim at before.
        aim.laid_out(stand(&[1, 2, 3], 0.), after(0));
        aim.touched(60., after(100));
        assert_eq!(aim.take(), Meant::Now);
        // “Offline” comes above them.
        aim.laid_out(stand(&[1, 2, 3], 50.), after(1_000));
        aim.laid_out(stand(&[1, 2, 3], 50.), after(1_050));
        aim.touched(60., after(1_100));
        // A long press finds nothing to do, and the finger goes.
        assert_eq!(aim.meant(), Meant::Row(2));
        assert_eq!(aim.take(), Meant::Row(2));
        // It was for that touch only.
        assert_eq!(aim.take(), Meant::Now);
        aim.touched(60., after(1_400));
        assert_eq!(aim.take(), Meant::Now);
    }

    /// A message has parts of their own to tap, which count only where somebody saw them.
    #[test]
    fn a_row_that_stays_is_hit_as_it_is() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut aim = Aim::default();
        aim.laid_out(stand(&[1, 2], 0.), after(0));
        // A third one comes below them.
        aim.laid_out(stand(&[1, 2, 3], 0.), after(1_000));
        aim.touched(60., after(1_100));
        assert_eq!(aim.take(), Meant::Now);
        // The last one gets another line, so it is the same row and lies there otherwise.
        let mut taller = stand(&[1, 2, 3], 0.);
        taller[2].bottom += 20.;
        aim.laid_out(taller, after(2_000));
        // Its links lie elsewhere too, and none of them opens.
        aim.touched(120., after(2_100));
        assert_eq!(aim.meant(), Meant::Row(3));
        assert!(!aim.take().counts_parts());
        aim.touched(60., after(2_100));
        assert_eq!(aim.meant(), Meant::Now);
        assert!(aim.take().counts_parts());
    }

    #[test]
    fn whoever_scrolls_has_seen_the_rows() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut aim = Aim::default();
        aim.laid_out(stand(&[1, 2, 3], 0.), after(0));
        aim.laid_out(stand(&[1, 2, 3], 50.), after(1_000));
        aim.touched(60., after(1_100));
        aim.scrolls();
        assert_eq!(aim.take(), Meant::Now);
        aim.settled(stand(&[2, 3, 4], 0.));
        aim.touched(60., after(1_200));
        assert_eq!(aim.take(), Meant::Now);
        // The next layout begins from where they went, and moves nothing.
        aim.laid_out(stand(&[2, 3, 4], 0.), after(1_300));
        aim.touched(60., after(1_350));
        assert_eq!(aim.take(), Meant::Now);
        // The same with the wheel of a mouse, of which only the places tell.
        aim.went(stand(&[3, 4, 5], 0.));
        aim.laid_out(stand(&[3, 4, 5], 0.), after(1_400));
        aim.touched(60., after(1_450));
        assert_eq!(aim.take(), Meant::Now);
    }

    #[test]
    fn nobody_answers_a_call_that_they_did_not_see_coming() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let card = Came::at(after(1_000));
        // The finger was on its way, or was down already for what lies below.
        assert!(!card.counts(Some(after(900))));
        assert!(!card.counts(Some(after(1_000))));
        assert!(!card.counts(Some(after(1_399))));
        assert!(card.counts(Some(after(1_400))));
        // A screen reader has read the button out.
        assert!(card.counts(None));
    }

    #[test]
    fn a_card_that_goes_by_itself_leaves_its_place_untouched_for_a_moment() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut card = Over::default();
        card.shows(None, after(0));
        assert!(card.counts(Some(after(0))));
        card.shows(Some("first"), after(1_000));
        assert!(!card.counts(Some(after(1_399))));
        // Another screen opens below it, and it is laid over that too. It is still the same call.
        card.shows(Some("first"), after(1_350));
        assert!(card.counts(Some(after(1_400))));
        // The caller gives up, and "Call" is where "Decline" was.
        card.shows(None, after(5_000));
        card.shows(None, after(5_300));
        assert!(!card.counts(Some(after(4_990))));
        assert!(!card.counts(Some(after(5_399))));
        assert!(card.counts(Some(after(5_400))));
        assert!(card.counts(None));
    }

    #[test]
    fn whoever_sends_a_card_away_waits_for_nothing_but_the_next_one() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut card = Over::default();
        card.shows(Some("first"), after(0));
        card.used();
        card.shows(None, after(1_000));
        assert!(card.counts(Some(after(1_001))));
        // The second call rings already, and a double tap declines only the first one.
        card.shows(Some("first"), after(2_000));
        card.used();
        card.shows(Some("second"), after(3_000));
        assert!(!card.counts(Some(after(3_200))));
        assert!(card.counts(Some(after(3_400))));
        // Nobody has touched that one.
        card.shows(None, after(9_000));
        assert!(!card.counts(Some(after(9_100))));
    }

    /// A page goes to the caret by itself while a text grows, and to wherever a finger moves it.
    #[test]
    fn a_page_that_scrolls_by_itself_has_moved_its_rows() {
        let start = Instant::now();
        let after = |millis| start + Duration::from_millis(millis);
        let mut aim = Aim::default();
        aim.laid_out(stand(&[1, 2, 3], 100.), after(0));
        aim.scrolled(-50., false, after(1_000));
        // Android says the same again after the layout.
        aim.laid_out(stand(&[1, 2, 3], 50.), after(1_010));
        aim.touched(110., after(1_100));
        assert_eq!(aim.take(), Meant::Row(1));
        aim.touched(110., after(1_500));
        assert_eq!(aim.take(), Meant::Now);
        // Now somebody scrolls, right after it has moved once more.
        aim.scrolled(-50., false, after(2_000));
        aim.scrolled(-10., true, after(2_050));
        aim.touched(110., after(2_100));
        assert_eq!(aim.take(), Meant::Now);
        aim.laid_out(stand(&[1, 2, 3], -10.), after(2_110));
        aim.touched(80., after(2_120));
        assert_eq!(aim.take(), Meant::Now);
    }

    #[test]
    fn a_tap_and_the_button_of_a_row_are_for_the_same_one_and_no_neighbour() {
        let row = |id| Row {
            id,
            tap: Some((Action::OpenWorkspace(id.cast_unsigned()), "Open")),
            more: Some(Action::SignOut(id.cast_unsigned())),
            ..Row::default()
        };
        let rows = [row(1), row(2), row(3)];
        let hit = rows.first();
        assert_eq!(Meant::Now.row(hit, &rows), Some(row(1)));
        let meant = Meant::Row(2).row(hit, &rows).unwrap();
        assert_eq!((meant.tap, meant.more), (row(2).tap, row(2).more));
        // It has gone meanwhile, and nothing else opens in its place.
        assert_eq!(Meant::Row(7).row(hit, &rows), None);
        assert_eq!(Meant::Now.row(None, &rows), None);
    }
}
