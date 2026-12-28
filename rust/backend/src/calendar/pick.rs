//! Which times a list shows, before anything is read twice. A series says its whole text again
//! for each of its times, so a list first chooses among numbers, and only what it shows is made.
use super::{
    repeat::{Series, Work, times},
    wire::Stored,
};
use std::collections::BinaryHeap;

/// The earliest times of many events: when each starts, and the number of its event. It never
/// holds more than one over its limit, whatever the events say.
pub(super) struct Earliest {
    max: usize,
    /// The last one is on top.
    kept: BinaryHeap<(i64, usize)>,
}

impl Earliest {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            kept: BinaryHeap::with_capacity(max + 2),
        }
    }

    pub fn add(&mut self, at: i64, event: usize) {
        self.kept.push((at, event));
        if self.kept.len() > self.max + 1 {
            self.kept.pop();
        }
    }

    /// What starts at `to` or later can't be among them any more.
    fn until(&self, to: i64) -> i64 {
        match self.kept.peek() {
            Some((last, _)) if self.kept.len() > self.max => to.min(last.saturating_add(1)),
            _ => to,
        }
    }

    /// Adds the times of a series, except those that were changed. False if its rule isn't
    /// understood, so that some are missing.
    pub fn add_series(
        &mut self,
        event: usize,
        stored: &Stored,
        zone: &str,
        changed: &[i64],
        (from, to): (i64, i64),
        work: &mut Work,
    ) -> bool {
        let Some(series) = Series::new(&stored.start, &stored.end, zone) else {
            return false;
        };
        let range = (from, self.until(to));
        let max = self.max + 1;
        let found = times(&series, &stored.recurrence, changed, range, max, work);
        for at in found.starts {
            self.add(at, event);
        }
        !found.unknown
    }

    /// The first ones, in order, whose events take no more than `bytes` together, and whether
    /// something is missing. There is at least one if there is any.
    pub fn finish(self, bytes: usize, size: impl Fn(usize) -> usize) -> (Vec<(i64, usize)>, bool) {
        let mut all = self.kept.into_sorted_vec();
        let mut left = bytes;
        let fitting = all.iter().take(self.max).take_while(|(_, event)| {
            let rest = left.checked_sub(size(*event));
            left = rest.unwrap_or(0);
            rest.is_some()
        });
        let count = fitting.count().max(1).min(all.len());
        let more = count < all.len();
        all.truncate(count);
        (all, more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::calendar::When;

    const MAX: usize = 2000;
    const BYTES: usize = 4 * 1024 * 1024;
    const HOUR: i64 = 60 * 60 * 1000;
    const DAY: i64 = 24 * HOUR;
    /// 1 July 2027 at midnight in UTC.
    const FROM: i64 = 1_814_400_000_000;
    const RANGE: (i64, i64) = (FROM, FROM + 62 * DAY);

    fn series(at: i64, recurrence: Vec<String>, text: usize) -> Stored {
        let time = |at| When::Time {
            at,
            zone: "UTC".into(),
        };
        Stored {
            title: Some("Stand-up".into()),
            description: Some("x".repeat(text)),
            location: None,
            start: time(at),
            end: time(at + HOUR),
            recurrence,
            url: None,
            guests: vec![],
            tentative: false,
            private: false,
            own: true,
            guests_can_modify: false,
            locked: false,
            ordinary: true,
            meeting: None,
        }
    }

    fn daily() -> Vec<String> {
        vec!["RRULE:FREQ=DAILY".into()]
    }

    /// Looks at all of them, and never holds more than it may.
    fn earliest(all: &[Stored]) -> Earliest {
        let mut kept = Earliest::new(MAX);
        let mut work = Work::new(5_000_000);
        for (event, stored) in all.iter().enumerate() {
            assert!(kept.add_series(event, stored, "UTC", &[], RANGE, &mut work));
            assert!(kept.kept.len() <= MAX + 1);
        }
        assert!(!work.is_spent());
        kept
    }

    #[test]
    fn two_thousand_long_series_make_no_more_events_than_an_answer_holds() {
        // Each begins a second after the one before, on a day long before the range.
        let begins = |n: usize| FROM - 300 * DAY + n as i64 * 1000;
        let all: Vec<Stored> = (0..MAX)
            .map(|n| series(begins(n), daily(), 8 * 1024))
            .collect();
        // There are 124,000 times. What is chosen here is all that is ever made.
        let (chosen, more) = earliest(&all).finish(BYTES, |_| 8 * 1024 + 512);
        assert!(more);
        assert_eq!(chosen.len(), BYTES / (8 * 1024 + 512));
        let first: Vec<_> = (0..chosen.len())
            .map(|n| (FROM + n as i64 * 1000, n))
            .collect();
        assert_eq!(chosen, first);
    }

    #[test]
    fn the_earliest_come_back_whatever_the_order_of_the_series() {
        // The last series has the first time.
        let begins = |n: usize| FROM + (2499 - n) as i64 * 60_000;
        let all: Vec<Stored> = (0..2500).map(|n| series(begins(n), daily(), 0)).collect();
        let (chosen, more) = earliest(&all).finish(BYTES, |_| 600);
        assert!(more);
        let mut every: Vec<_> = (0..2500)
            .flat_map(|n| (0..62).map(move |day| (begins(n) + day * DAY, n)))
            .collect();
        every.sort_unstable();
        every.truncate(MAX);
        assert_eq!(chosen, every);
    }

    #[test]
    fn single_dates_are_bounded_like_rules() {
        // Each series names 2,000 moments, the latest first.
        let dates = |n: i64| {
            let moments = (0..2000).rev().map(|at| {
                let at = FROM + at * 40 * 60_000 + n;
                let at = jiff::Timestamp::from_millisecond(at).unwrap();
                at.strftime("%Y%m%dT%H%M%SZ").to_string()
            });
            format!("RDATE:{}", moments.collect::<Vec<_>>().join(","))
        };
        let line = |n: usize| dates(n as i64 * 1000);
        let all: Vec<Stored> = (0..100)
            .map(|n| series(FROM - DAY, vec![line(n)], 8 * 1024))
            .collect();
        let (chosen, more) = earliest(&all).finish(usize::MAX, |_| 1);
        assert!(more);
        assert_eq!(chosen.len(), MAX);
        // 20 rounds with one time of each series.
        let last = (FROM + 19 * 40 * 60_000 + 99_000, 99);
        assert_eq!((chosen[0], chosen[MAX - 1]), ((FROM, 0), last));
    }

    #[test]
    fn a_list_that_fits_is_complete_and_a_huge_event_still_shows() {
        let all = [series(FROM, daily(), 0), series(FROM + 1, vec![], 0)];
        let (chosen, more) = earliest(&all).finish(63 * 10, |_| 10);
        assert_eq!((chosen.len(), more), (63, false));
        let (chosen, more) = earliest(&all).finish(62 * 10, |_| 10);
        assert_eq!((chosen.len(), more), (62, true));
        let (chosen, more) = earliest(&all).finish(5, |_| 10);
        assert_eq!((chosen, more), (vec![(FROM, 0)], true));
        let (chosen, more) = Earliest::new(MAX).finish(5, |_| 10);
        assert_eq!((chosen.len(), more), (0, false));
    }
}
