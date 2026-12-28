//! Counts what the bridge did, for `adb shell dumpsys activity`. The device tests
//! read them. Nothing here holds message text.

use std::{cell::Cell, fmt::Write, time::Instant};

use jni::sys::jint;

#[derive(Default)]
pub struct Counts {
    /// Activities that started, over the life of the process.
    pub sessions: Cell<u64>,
    /// Row views that were built, filled and given back for reuse.
    pub rows_made: Cell<u64>,
    pub rows_bound: Cell<u64>,
    pub rows_recycled: Cell<u64>,
    /// Pages of older messages that went in above the reader.
    pub pages: Cell<u64>,
    /// Callbacks from views that were being taken down.
    pub closing: Cell<u64>,
    pub back_started: Cell<u64>,
    pub back_moved: Cell<u64>,
    pub back_cancelled: Cell<u64>,
    pub back_taken: Cell<u64>,
    /// Where a new activity last put the cursor back, counted as Android counts.
    pub caret: Cell<u64>,
    /// How often a change of a text or work that was put off called back, and how many
    /// microseconds that took in all.
    works: Cell<u64>,
    work_micros: Cell<u64>,
    is_working: Cell<bool>,
    screens: Cell<u64>,
}

thread_local! {
    /// Android calls back on its main thread only.
    static COUNTS: Counts = Counts::default();
}

pub fn count(what: impl Fn(&Counts) -> &Cell<u64>) {
    COUNTS.with(|counts| {
        let counter = what(counts);
        counter.set(counter.get() + 1);
    });
}

/// Does what a callback asks for, and counts how long that takes. If it causes another one, such as
/// by putting a text into a field, that is a part of it and isn't counted twice.
pub fn timed<T>(work: impl FnOnce() -> T) -> T {
    let is_inside = COUNTS.with(|counts| counts.is_working.replace(true));
    let begun = Instant::now();
    let done = work();
    if !is_inside {
        let micros = u64::try_from(begun.elapsed().as_micros()).unwrap_or(u64::MAX);
        COUNTS.with(|counts| {
            counts.is_working.set(false);
            counts.works.set(counts.works.get() + 1);
            let all = counts.work_micros.get().saturating_add(micros);
            counts.work_micros.set(all);
        });
    }
    done
}

/// Notes where the cursor went. A place says nothing about the text.
pub fn caret_at(place: jint) {
    COUNTS.with(|counts| counts.caret.set(place.max(0).unsigned_abs().into()));
}

/// Every screen holds one, so that a screen nobody released can be counted.
pub struct Alive(());

impl Alive {
    pub fn new() -> Self {
        count(|counts| &counts.screens);
        Self(())
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        // The counter is gone if the whole thread is ending.
        let _ = COUNTS.try_with(|counts| counts.screens.set(counts.screens.get() - 1));
    }
}

/// `name=value` pairs on one line.
pub fn report(more: &[(&str, u64)]) -> String {
    COUNTS.with(|counts| {
        let mut out = String::from("aulora");
        let known = [
            ("sessions", &counts.sessions),
            ("screens", &counts.screens),
            ("rows_made", &counts.rows_made),
            ("rows_bound", &counts.rows_bound),
            ("rows_recycled", &counts.rows_recycled),
            ("pages", &counts.pages),
            ("closing", &counts.closing),
            ("back_started", &counts.back_started),
            ("back_moved", &counts.back_moved),
            ("back_cancelled", &counts.back_cancelled),
            ("back_taken", &counts.back_taken),
            ("caret", &counts.caret),
            ("works", &counts.works),
            ("work_micros", &counts.work_micros),
        ];
        let known = known.map(|(name, value)| (name, value.get()));
        for (name, value) in known.iter().chain(more) {
            let _ = write!(out, " {name}={value}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_released_screen_is_no_longer_counted() {
        let first = Alive::new();
        let second = Alive::new();
        assert!(report(&[]).contains(" screens=2 "));
        drop(first);
        count(|counts| &counts.pages);
        let report = report(&[("rows", 4)]);
        assert!(report.starts_with("aulora ") && report.ends_with(" rows=4"));
        assert!(report.contains(" screens=1 ") && report.contains(" pages=1 "));
        drop(second);
    }

    #[test]
    fn work_that_causes_more_work_is_counted_once() {
        let wait = || std::thread::sleep(std::time::Duration::from_millis(2));
        let done = timed(|| {
            timed(wait);
            7
        });
        assert_eq!(done, 7);
        timed(wait);
        let report = report(&[]);
        assert!(report.contains(" works=2 "), "{report}");
        let micros = report.split("work_micros=").nth(1).unwrap();
        let micros = micros.split(' ').next().unwrap();
        assert!(micros.parse::<u64>().unwrap() >= 4_000, "{report}");
    }
}
