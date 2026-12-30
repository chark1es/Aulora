//! Seeded histories mixing local saves, Drive edits at every point of a push,
//! faults, crashes and time, each judged from the fake's true history.
//!
//! `SIM_HISTORIES` sets how many and `SIM_FIRST` from where; `SIM_SEED` replays
//! one.

mod common;

mod history;

use aulora_drive_sync::Planted;
use common::{runner::setting, *};

/// What any full run must have been through.
const REQUIRED: [&str; 23] = [
    "Aulora committed",
    "resumed",
    "ended Active",
    "ended Stopped",
    "owed delivery",
    "owed revision",
    "copy delivered: true",
    "resolution delivered",
    "reviewed",
    "captured",
    "pin acked-unproven",
    "G1 a listing left it out",
    "G2 Drive no longer has it",
    "G2, then asked for again",
    "G2, then seen again",
    "G3 pin denied or failed",
    "G7 ambiguous placement",
    "G7 baseline omission not excluded",
    "G8 suspected late completion",
    "G8 U identity ambiguous",
    "G8 session completed, U unidentified",
    "G8 completion unknown",
    "session inert",
];

/// Run seeds from `first`, on one database for each thread. With `looking_for`,
/// the first failure that says so ends the run.
fn run(
    first: u64,
    count: u64,
    bug: Option<Planted>,
    looking_for: Option<&str>,
) -> Vec<(u64, String)> {
    let history = move |base: Base, seed| async move {
        base.retire_all().await;
        history::run(base, seed, bug).await
    };
    runner::seeds(first, count, looking_for, 10, Base::new, history)
}

#[test]
fn seeded_histories_keep_every_invariant() {
    let (first, count) = match setting("SIM_SEED") {
        Some(seed) => (seed, 1),
        None => (
            setting("SIM_FIRST").unwrap_or(1),
            setting("SIM_HISTORIES").unwrap_or(1000),
        ),
    };
    let failures = run(first, count, None, None);
    for (seed, why) in failures.iter().take(10) {
        eprintln!("SIM_SEED={seed}: {why}");
    }
    assert!(
        failures.is_empty(),
        "{} of {count} histories failed",
        failures.len()
    );
    println!("{count} histories from {first}, no invariant broken");
    let reached = history::tally::REACHED.lock().unwrap();
    for (what, histories) in reached.iter() {
        println!("  {histories:5} {what}");
    }
    if count >= 1000 {
        for needed in REQUIRED {
            assert!(
                reached.keys().any(|k| k.starts_with(needed)),
                "never reached: {needed}"
            );
        }
    }
}

/// The simulation is only proof of anything if it fails for a broken engine. The
/// search starts at the seed that last showed the bug, and goes on from there once
/// the histories have changed. Four bugs that chance hardly ever meets have a history
/// of their own: `CursorBeforeJobs` in `cases_changes`, `GapEndsDoubt`, `StillGone` and
/// `ResumeUnchecked` in `cases_evidence`.
fn caught(bug: Planted, from: u64, looking_for: &str) {
    let failures = run(from, 4000, Some(bug), Some(looking_for));
    let first = failures.iter().min_by_key(|f| f.0);
    let (seed, why) = first.unwrap_or_else(|| panic!("{bug:?} was never caught"));
    println!("{bug:?} caught at SIM_SEED={seed}: {why}");
}

#[test]
fn catches_accepting_u_by_content() {
    caught(Planted::AcceptByContent, 96, "");
}

#[test]
fn catches_resending_after_a_lost_reply() {
    caught(Planted::ResendAfterLost, 38, "");
}

#[test]
fn catches_trusting_the_first_read_of_a_pull() {
    caught(Planted::TrustFirstRead, 171, "");
}

/// A1: the revision was in the ledger, by a listing or a slow page, while every
/// head read before the send missed it.
#[test]
fn catches_taking_an_earlier_row_for_an_older_revision() {
    caught(Planted::OlderBySeq, 115, "first seen before the send");
}

/// A2: nothing showed it until the watch had retired.
#[test]
fn catches_looking_for_nothing_after_the_watch() {
    caught(Planted::OlderBySeq, 1489, "first seen after the watch");
}

#[test]
fn catches_a_capture_that_nobody_verified() {
    caught(Planted::UnverifiedCapture, 51, "other bytes than Drive");
}

#[test]
fn catches_an_order_taken_from_the_times() {
    caught(Planted::ChainByTime, 356, "no proof of their order");
}

#[test]
fn catches_a_pin_spent_on_the_head() {
    caught(
        Planted::PinWithoutLooking,
        9,
        "though Drive had shown it as the head",
    );
}

#[test]
fn catches_a_pin_asked_for_twice_unread() {
    caught(Planted::AskAgainUnread, 164, "its flag not read since");
}
