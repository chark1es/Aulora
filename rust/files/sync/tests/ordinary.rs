//! Everyday two-way use: saves on both sides, a passing Drive error, a write
//! that takes a moment to show, and now and then two people at once. A rule
//! that is safe because nothing ever syncs is no use, so this counts how often
//! a link ends blocked or stopped. It also counts what that costs for good: the
//! revisions pinned in Drive.
//!
//! `SIM_ORDINARY` sets how many; `SIM_PROMPT=1` has Drive show everything at
//! once.

mod common;

use common::{
    runner::{seeds, setting},
    *,
};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::{collections::BTreeMap, sync::Mutex};

static ENDS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

fn count(what: String) {
    *ENDS.lock().unwrap().entry(what).or_default() += 1;
}

/// What each history spent: pins after its day and after nine, revisions pinned
/// that a write of Aulora's had displaced, other users' writes, and the pins that may go into
/// the last places.
static COSTS: Mutex<Vec<[u64; 5]>> = Mutex::new(Vec::new());

/// Pins on the file so far, those that went to what Aulora itself displaced, and
/// other users' writes. The rest were displaced by those users' own next save.
fn cost(world: &World) -> [u64; 3] {
    let state = world.fake.state();
    let revisions = &state.files[&world.drive_file].revisions;
    let ours = |id: &String| {
        let over = |w: &&Write| w.displaced.as_ref() == Some(id);
        let next = state.history.iter().find(over);
        next.is_some_and(|w| matches!(w.writer, Writer::Aulora(_)))
    };
    let pinned: Vec<&String> = revisions
        .iter()
        .filter(|r| r.pinned)
        .map(|r| &r.id)
        .collect();
    let others = state.history.iter().filter(|w| w.file == world.drive_file);
    let others = others.filter(|w| matches!(w.writer, Writer::Other(_)));
    [
        pinned.len() as u64,
        pinned.iter().filter(|id| ours(id)).count() as u64,
        others.count() as u64 - 1,
    ]
}

/// The pins a file costs, over all histories.
fn report_costs() {
    let costs = COSTS.lock().unwrap();
    let total = |nth: usize| costs.iter().map(|c| c[nth]).sum::<u64>();
    let mut days: Vec<u64> = costs.iter().map(|c| c[0]).collect();
    days.sort_unstable();
    let at = |percent: usize| days[(days.len() - 1) * percent / 100];
    let histories = costs.len() as f64;
    println!(
        "  pins: {:.2} a file on its busy day, median {}, p95 {}, most {}; {:.2} after nine days",
        total(0) as f64 / histories,
        at(50),
        at(95),
        at(100),
        total(1) as f64 / histories,
    );
    println!(
        "  pins: {} of {} went to a revision that Aulora had displaced; {} writes by others",
        total(2),
        total(1),
        total(3)
    );
    println!(
        "  pins: {} of {} were for a candidate of a push, which the reserve is for",
        total(4),
        total(1)
    );
    let most = at(95).max(1);
    println!("  pins: 180 last {} such days at the p95", 180 / most);
}

async fn linked(base: Base, seed: u64, rng: &mut ChaCha8Rng) -> World {
    base.retire_all().await;
    let shape = Shape {
        shared: rng.random_bool(0.5),
        chunk: 4096,
        seed,
        bug: None,
    };
    let world = World::shaped(base, shape).await;
    let mut state = world.fake.state();
    state.page_size = 100;
    state.order = rng.random_range(0..3);
    state.coalesce = rng.random_bool(0.8);
    state.final_latency_ms = [0, 1_500][rng.random_range(0..2)];
    if setting("SIM_PROMPT").is_none() {
        state.changes_lag_ms = [0, 5_000, MINUTE][rng.random_range(0..3)];
        state.stale_reads = rng.random_range(0..4);
    }
    drop(state);
    world
}

/// Something one of them does, and the sync after it. `race`: somebody saves in
/// Drive just while Aulora's save is on its way.
async fn step(world: &World, rng: &mut ChaCha8Rng, text: &str, race: bool) {
    // Drive is asked for changes far more often than people save.
    world.clock.advance(rng.random_range(MINUTE..15 * MINUTE));
    world.sync().await;
    if race {
        world.edit_when(Kind::Final, Side::Before, &format!("race-{text}"));
    }
    if race || rng.random_bool(0.5) {
        world.save(&pdf(&format!("aulora-{text}"))).await;
    } else {
        for again in 0..rng.random_range(1..4) {
            let bytes = pdf(&format!("drive-{text}-{again}"));
            world.fake.edit(&world.drive_file, &bytes);
            world.clock.advance(rng.random_range(1_000..20_000));
        }
    }
    if rng.random_bool(0.1) {
        let kinds = [Kind::Head, Kind::List, Kind::Changes, Kind::Final];
        let kind = kinds[rng.random_range(0..kinds.len())];
        let fails = Effect::Fail(Failure::Server);
        world.fake.fault(kind, 0, fails);
    }
    world.sync().await;
    world.fake.clear_hook();
}

/// A day of it, then a week in which the watches end.
async fn week(base: Base, seed: u64) -> Result<(), String> {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let world = linked(base, seed, &mut rng).await;
    let steps = rng.random_range(10..20);
    // One history in ten has two people at the file in the same second.
    let race = rng.random_bool(0.1).then(|| rng.random_range(0..steps));
    let kind = if race.is_some() { "a race" } else { "no race" };
    for at in 0..steps {
        step(&world, &mut rng, &format!("{seed}-{at}"), race == Some(at)).await;
    }
    world.fake.state().faults.clear();
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    count(format!(
        "{kind}: {:?} after a day",
        world.status().await.state
    ));
    let [day, ..] = cost(&world);
    world.clock.advance(8 * DAY);
    world.sync().await;
    let [nine, ours, others] = cost(&world);
    let reserved = world
        .count(
            "SELECT count(*) FROM drive_pins p JOIN drive_revisions r ON r.link_id=p.link_id
               AND r.revision_id=p.revision_id
             WHERE p.link_id=$1 AND p.state='unattributed' AND r.candidate_of IS NOT NULL",
        )
        .await;
    let reserved = u64::try_from(reserved).unwrap();
    COSTS
        .lock()
        .unwrap()
        .push([day, nine, ours, others, reserved]);
    let status = world.status().await;
    count(format!("{kind}: {:?} after nine", status.state));
    for reason in status.reasons {
        count(format!("{kind}: {reason}"));
    }
    if !status.notices.is_empty() {
        count(format!("{kind}: with a notice after nine"));
    }
    check::invariants(&world).await
}

#[test]
fn everyday_use_keeps_syncing() {
    let histories = setting("SIM_ORDINARY").unwrap_or(60);
    let failures = seeds(1, histories, None, 10, Base::new, week);
    let ends = ENDS.lock().unwrap();
    for (what, n) in ends.iter() {
        println!("  {n:5} {what}");
    }
    report_costs();
    assert!(
        failures.is_empty(),
        "{:?}",
        &failures[..failures.len().min(5)]
    );
    let of = |what: &str| ends.get(what).copied().unwrap_or(0);
    let (alive, blocked, stopped) = (
        of("no race: Active after nine"),
        of("no race: Blocked after nine"),
        of("no race: Stopped after nine"),
    );
    let halted = blocked + stopped;
    assert!(
        halted * 20 <= alive + halted,
        "{halted} of {} links with no race stopped syncing",
        alive + halted
    );
}
