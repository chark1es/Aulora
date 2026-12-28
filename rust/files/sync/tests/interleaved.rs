//! Two or three workers at once, on two links that share a Changes log, with a
//! seeded choice of who goes on at every provider call and commit. The same
//! judge as the other simulation decides.
//!
//! `SIM_INTERLEAVED` sets how many; `SIM_SEED` replays one.

mod common;
mod history;
mod interleave;

use aulora_drive_sync::Planted;
use common::runner::{seeds, setting};

/// What a run of any size worth the name must have been through.
const REQUIRED: [&str; 11] = [
    "several workers were inside a job",
    "a worker waited on another's lock",
    "a page was uncommitted beside an upload",
    "a pre-check passed",
    "a send was refused at the last look",
    "a final chunk was sent",
    "a push committed",
    "a push ended in G8",
    "a push found another head",
    "an import ran",
    "a worker died",
];

/// Threads for each test here. All five run at once, one of them two histories
/// to a thread, and each history holds up to 20 of the server's 500 connections.
const THREADS: u64 = 3;

fn run(
    first: u64,
    count: u64,
    bug: Option<Planted>,
    looking_for: Option<&str>,
) -> Vec<(u64, String)> {
    let history = move |(), seed| async move { interleave::run(seed, bug).await.1 };
    seeds(first, count, looking_for, THREADS, || async {}, history)
}

#[test]
fn interleaved_histories_keep_every_invariant() {
    let (first, count) = match setting("SIM_SEED") {
        Some(seed) => (seed, 1),
        None => (
            setting("SIM_FIRST").unwrap_or(1),
            setting("SIM_INTERLEAVED").unwrap_or(100),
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
    println!("{count} interleaved histories from {first}, no invariant broken");
    let reached = interleave::REACHED.lock().unwrap();
    for (what, times) in reached.iter() {
        println!("  {times:7} {what}");
    }
    if count >= 100 {
        for needed in REQUIRED {
            assert!(reached.contains_key(needed), "never reached: {needed}");
        }
    }
}

/// Only the loss itself counts: a planted bug may break other things too. The
/// search starts not far below the first seed that shows it.
fn caught(bug: Planted, from: u64, looking_for: &str) {
    let failures = run(from, 4000, Some(bug), Some(looking_for));
    let first = failures.iter().min_by_key(|f| f.0);
    let (seed, why) = first.expect("the lost edit was never found");
    println!("{bug:?} caught at SIM_SEED={seed}: {why}");
}

#[test]
fn catches_a_ledger_that_two_workers_can_misorder() {
    caught(Planted::UnorderedLedger, 1, "with no record");
}

/// A1, as in the other simulation.
#[test]
fn catches_taking_an_earlier_row_for_an_older_revision() {
    caught(Planted::OlderBySeq, 61, "first seen before the send");
}

/// A2.
#[test]
fn catches_looking_for_nothing_after_the_watch() {
    caught(Planted::OlderBySeq, 1, "first seen after the watch");
}

/// Each seed twice at once, on several threads: the same choices and the same
/// end, though the runs slow each other down.
#[test]
fn an_interleaving_repeats_from_its_seed() {
    let history = |(), seed| async move {
        let (one, two) = tokio::join!(interleave::run(seed, None), interleave::run(seed, None));
        let (a, b) = (&one.0, &two.0);
        let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
        if one == two && same > 100 {
            return Ok(());
        }
        let near = |t: &[_]| format!("{:?}", &t[same.saturating_sub(8)..t.len().min(same + 3)]);
        Err(format!(
            "parts at step {same}:\n{}\n{}\n{:?} {:?}",
            near(a),
            near(b),
            one.1,
            two.1
        ))
    };
    let parted = seeds(1, 12, None, THREADS, || async {}, history);
    assert!(parted.is_empty(), "{parted:#?}");
}
