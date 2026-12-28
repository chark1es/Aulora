//! Counts what the bridge did, for `adb shell dumpsys activity`. The device tests
//! read them. Nothing here holds message text.

use std::{cell::Cell, fmt::Write};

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
}
