//! Seeded histories mixing local saves, Drive edits at every point of a push,
//! faults, crashes and time, each judged from the fake's true history.
//!
//! `SIM_HISTORIES` sets how many; `SIM_SEED` replays one.

mod common;

mod history;

use aulora_sync::Planted;
use common::*;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, atomic::AtomicBool, atomic::AtomicU64, atomic::Ordering::SeqCst},
};

/// What any full run must have been through.
const REQUIRED: [&str; 14] = [
    "Aulora committed",
    "resumed",
    "ended Active",
    "ended Blocked",
    "ended Stopped",
    "owed interval",
    "owed delivery",
    "owed inspection",
    "owed retirement",
    "G8 suspected late completion",
    "G8 U identity ambiguous",
    "G8 session completed, U unidentified",
    "G8 completion unknown",
    "session inert",
];

/// Run seeds from `first` on several threads, each with a database of its own.
/// Returns the failures, stopping early at the first one if asked.
fn run(first: u64, count: u64, bug: Option<Planted>, stop_early: bool) -> Vec<(u64, String)> {
    let next = AtomicU64::new(first);
    let stop = AtomicBool::new(false);
    let failures = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(10));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let base = runtime.block_on(Base::new());
                loop {
                    let seed = next.fetch_add(1, SeqCst);
                    if seed >= first + count || stop.load(SeqCst) {
                        break;
                    }
                    let ran = catch_unwind(AssertUnwindSafe(|| {
                        runtime.block_on(history::run(base.clone(), seed, bug))
                    }));
                    let failed = match ran {
                        Ok(Ok(())) => None,
                        Ok(Err(broken)) => Some(broken),
                        Err(panic) => Some(describe(&*panic)),
                    };
                    if let Some(why) = failed {
                        failures.lock().unwrap().push((seed, why));
                        stop.fetch_or(stop_early, SeqCst);
                    }
                    runtime.block_on(base.retire_all());
                }
            });
        }
    });
    failures.into_inner().unwrap()
}

fn describe(panic: &(dyn std::any::Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().map(|s| (*s).to_owned());
    text.or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panicked".into())
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|v| v.parse().expect(name))
}

#[test]
fn seeded_histories_keep_every_invariant() {
    let (first, count) = match setting("SIM_SEED") {
        Some(seed) => (seed, 1),
        None => (1, setting("SIM_HISTORIES").unwrap_or(1000)),
    };
    let failures = run(first, count, None, false);
    for (seed, why) in failures.iter().take(10) {
        eprintln!("SIM_SEED={seed}: {why}");
    }
    assert!(
        failures.is_empty(),
        "{} of {count} histories failed",
        failures.len()
    );
    println!("{count} histories, no invariant broken");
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

/// The simulation is only proof of anything if it fails for a broken engine.
fn caught(bug: Planted) {
    let failures = run(1, 4000, Some(bug), true);
    let first = failures.iter().min_by_key(|f| f.0);
    let (seed, why) = first.unwrap_or_else(|| panic!("{bug:?} was never caught"));
    println!("{bug:?} caught at SIM_SEED={seed}: {why}");
}

#[test]
fn catches_accepting_u_by_content() {
    caught(Planted::AcceptByContent);
}

#[test]
fn catches_resending_after_a_lost_reply() {
    caught(Planted::ResendAfterLost);
}

#[test]
fn catches_saving_the_cursor_before_the_jobs() {
    caught(Planted::CursorBeforeJobs);
}

#[test]
fn catches_trusting_the_first_read_of_a_pull() {
    caught(Planted::TrustFirstRead);
}
