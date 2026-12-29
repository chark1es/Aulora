//! One seeded history: what a world does, and what must hold after it.
// The interleaved simulation shares only parts of it.
#![allow(dead_code)]

pub mod faults;
pub mod tally;

use crate::common::*;
use aulora_drive_sync::{Grantee, LinkState, Planted, Role};
use aulora_files::Choice;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

/// Texts shared by both sides, so that identical content happens.
const TEXTS: u32 = 6;

pub fn text(rng: &mut ChaCha8Rng) -> String {
    if rng.random_bool(0.4) {
        format!("shared-{}", rng.random_range(0..TEXTS))
    } else {
        format!("fresh-{}", rng.random::<u32>())
    }
}

async fn start(base: Base, seed: u64, bug: Option<Planted>, rng: &mut ChaCha8Rng) -> World {
    let shape = Shape {
        shared: rng.random_bool(0.5),
        chunk: if rng.random_bool(0.6) { 16 } else { 4096 },
        seed,
        bug,
    };
    let world = World::shaped(base, shape).await;
    let mut state = world.fake.state();
    state.page_size = rng.random_range(1..4);
    state.order = rng.random_range(0..3);
    state.coalesce = rng.random_bool(0.8);
    state.changes_show_past = rng.random_bool(0.2);
    state.body_names_latest = rng.random_bool(0.1);
    state.final_latency_ms = *pick(rng, &[0, 0, 2_500, 8_000]);
    state.reply_latency_ms = *pick(rng, &[0, 0, 2_500]);
    lag(&mut state, rng);
    drop(state);
    world
}

/// Drive promises nothing about how soon a write shows. By seed, the Changes
/// log lags, several head reads in a row miss it, and listings leave it out for
/// a while, even past the watch. `SIM_PROMPT=1` has it show everything at once.
pub fn lag(state: &mut State, rng: &mut ChaCha8Rng) {
    if runner::setting("SIM_PROMPT").is_some() {
        return;
    }
    state.changes_lag_ms = *pick(rng, &[0, 0, 20_000, 3 * MINUTE, 20 * MINUTE]);
    state.stale_reads = *pick(rng, &[0, 0, 1, 4, 9]);
    state.listing_lag_ms = *pick(rng, &[0, 0, 0, MINUTE, 9 * DAY]);
    state.ties = rng.random_bool(0.1);
    // What replies about one revision and its pin may not show yet, and what an
    // upload may take away.
    state.pin_lag_ms = *pick(rng, &[0, 0, 2_000, 90_000]);
    state.unknown_reads = *pick(rng, &[0, 0, 1, 4]);
    state.old_copies = *pick(rng, &[0, 0, 1, 3]);
    state.stale_downloads = rng.random_bool(0.3);
    state.pins_touch = rng.random_bool(0.3);
    state.purge_at = *pick(rng, &[100, 100, 100, 7]);
}

pub fn pick<'a, T>(rng: &mut ChaCha8Rng, of: &'a [T]) -> &'a T {
    &of[rng.random_range(0..of.len())]
}

/// Save text, or what Drive holds now, over the head.
pub async fn save(world: &World, rng: &mut ChaCha8Rng) {
    let bytes = match rng.random_range(0..8) {
        0 => world.fake.head_bytes(&world.drive_file),
        _ => pdf(&text(rng)),
    };
    world.save(&bytes).await;
}

async fn edit(world: &World, rng: &mut ChaCha8Rng) {
    let bytes = match rng.random_range(0..6) {
        0 => world.head_bytes().await,
        _ => pdf(&text(rng)),
    };
    world.fake.edit(&world.drive_file, &bytes);
}

/// Someone in Drive pins a revision, or deletes one that is not the head.
fn keep_or_purge(world: &World, rng: &mut ChaCha8Rng) {
    let file = &world.drive_file;
    let head = world.fake.head_of(file);
    let revision = pick(rng, &world.fake.revisions_of(file)).clone();
    if world.fake.state().files[file].rev(&revision).gone {
        return;
    }
    if rng.random_bool(0.6) {
        world.fake.pin(file, &revision);
    } else if revision != head {
        world.fake.purge(file, &revision);
    }
}

/// The bytes a stale worker of an inert session would still hold (L5).
async fn stale_send(world: &World, rng: &mut ChaCha8Rng) {
    let inert: Vec<(String, i64)> = sqlx::query_as(
        "SELECT s.id, p.queued_revision FROM drive_sessions s JOIN drive_pushes p
         USING (operation) WHERE s.link_id=$1 AND s.state='inert' ORDER BY s.created_at, s.id",
    )
    .bind(&world.link)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    if inert.is_empty() {
        return;
    }
    let (session, queued) = pick(rng, &inert);
    let bytes = world.bytes(*queued).await;
    let known = world
        .fake
        .state()
        .sessions
        .values()
        .any(|s| s.tag.as_ref() == Some(session));
    if known {
        world.fake.stale_send(session, &bytes);
    }
}

/// Another user writes and the engine dies early in discovering it, where the
/// next jobs and the cursor are saved.
async fn die_discovering(world: &mut World, rng: &mut ChaCha8Rng) {
    edit(world, rng).await;
    world.engine.poll().await.unwrap();
    let index = rng.random_range(0..24);
    world.die_at_index(index).await;
    world.run().await;
}

/// The holder, the file or its capability goes away, as happens in passing.
async fn lose_access(world: &mut World, rng: &mut ChaCha8Rng) {
    let file = world.drive_file.clone();
    match rng.random_range(0..4) {
        0 => {
            let pool = &world.base.pool;
            // Already revoked earlier in this history: nothing to do.
            if aulora_files::revoke_grant(pool, &world.file, "mira")
                .await
                .is_ok()
            {
                world.mira = world.base.actor("theo").await;
            }
        }
        1 => world.fake.trash(&file),
        2 => world.fake.remove(&file),
        _ => world.fake.state().files.get_mut(&file).unwrap().can_modify = false,
    }
}

/// Lose access while a push is between its journal and its proof.
async fn lose_access_mid_push(world: &mut World, rng: &mut ChaCha8Rng) {
    save(world, rng).await;
    if rng.random_bool(0.5) {
        faults::arm(world, rng);
    }
    let point = *pick(
        rng,
        &[
            "call final chunk",
            "answer final chunk",
            "call status query",
        ],
    );
    if world.die_at(point, 0).await {
        lose_access(world, rng).await;
        world.run().await;
    }
}

/// A person reviews a G8 or resolves the newest conflict, if there is any.
async fn decide(world: &World, rng: &mut ChaCha8Rng) {
    let gaps = world.status().await.gaps;
    let doubt = gaps.iter().find(|g| g.reason == "G8" && !g.reviewed);
    if let Some(gap) = doubt.filter(|_| rng.random_bool(0.6)) {
        let engine = &world.engine;
        // Refused while something is still being recovered.
        let _ = engine.review(&world.mira, &world.link, gap.id).await;
        return;
    }
    let files = &world.base.files;
    let open = files.conflicts(&world.mira, &world.file).await.unwrap();
    if !open.is_empty() {
        let choice = match rng.random_range(0..3) {
            0 => Choice::Head,
            1 => Choice::Branch,
            _ => Choice::Merged,
        };
        world.resolve(choice).await;
    }
}

/// Somebody in Drive changes who may see the original.
fn share(world: &World, rng: &mut ChaCha8Rng) {
    let name = *pick(rng, &["theo", "vera", "nadia"]);
    let who = Grantee::User(format!("{name}@example.test"));
    let file = &world.drive_file;
    match rng.random_range(0..4) {
        0 | 1 => {
            let role = *pick(rng, &[Role::Reader, Role::Commenter, Role::Writer]);
            world.fake.allow(file, who, role);
        }
        2 => {
            let end = rfc3339(world.clock.now() + rng.random_range(MINUTE..DAY));
            let _ = world.fake.allow_until(file, who, Role::Reader, Some(&end));
        }
        _ => world.fake.disallow(file, &who),
    }
}

/// A copy that is said to be delivered is seen by exactly those who may see the
/// original, each as there.
async fn copies_match(world: &World) -> Result<(), String> {
    let Some(copy) = world.status().await.copy.filter(|c| c.delivered) else {
        return Ok(());
    };
    let now = rfc3339(world.clock.now());
    let wanted = world.fake.seen_until(&world.drive_file, &now);
    let has = world.fake.seen_until(&copy.drive_file, &now);
    if wanted == has {
        return Ok(());
    }
    Err(format!(
        "the copy is seen by {has:?}, the original by {wanted:?}"
    ))
}

async fn step(world: &mut World, rng: &mut ChaCha8Rng) {
    if rng.random_bool(0.12) {
        runner::tell(|| "decide".into());
        return decide(world, rng).await;
    }
    if rng.random_bool(0.06) {
        runner::tell(|| "share".into());
        return share(world, rng);
    }
    let what = rng.random_range(0..100);
    runner::tell(|| format!("step {what} at {}", world.clock.now()));
    match what {
        0..18 => save(world, rng).await,
        18..24 => edit(world, rng).await,
        24..28 => die_discovering(world, rng).await,
        28..30 => world.fake.touch(&world.drive_file),
        30..42 => faults::arm(world, rng),
        42..54 => faults::race(world, rng).await,
        54..74 => drop(world.sync().await),
        74..83 => {
            let index = rng.random_range(0..90);
            world.die_at_index(index).await;
        }
        83..88 => {
            let wait = *pick(rng, &[MINUTE, 3 * MINUTE, 70 * MINUTE, 2 * DAY, 8 * DAY]);
            world.clock.advance(wait);
        }
        88..91 => drop(world.engine.retry(&world.mira, &world.link).await),
        91..93 => {
            let revisions = world.fake.revisions_of(&world.drive_file);
            world.fake.hide(pick(rng, &revisions));
        }
        93..94 => world.fake.state().hidden.clear(),
        94 => keep_or_purge(world, rng),
        95 => stale_send(world, rng).await,
        96..97 => world.fake.release_held(),
        97 => lose_access(world, rng).await,
        98 => lose_access_mid_push(world, rng).await,
        _ => world.fake.expire_sessions(),
    }
}

/// With no more faults or edits, a link that is active and says nothing has
/// both sides equal.
pub async fn settled(world: &World) -> Result<(), String> {
    runner::tell(|| "no more faults or edits".into());
    world.fake.state().faults.clear();
    world.fake.clear_hook();
    world.fake.settle();
    world.clock.advance(5 * MINUTE);
    world.run().await;
    world.sync().await;
    check::invariants(world).await?;
    let status = world.status().await;
    if status.state == LinkState::Active && status.notices.is_empty() {
        let drive = world.fake.head_bytes(&world.drive_file);
        let aulora = world.head_bytes().await;
        if drive != aulora || world.bytes(status.revision).await != aulora {
            if std::env::var("SIM_SEED").is_ok() {
                check::dump(world).await;
            }
            return Err(format!(
                "idle, active and silent, but Drive and Aulora differ: {status:?}"
            ));
        }
    }
    Ok(())
}

/// The watches retire, and only then does Drive list the last of what it left
/// out. An ordinary reread finds it (R12).
pub async fn after_the_watches(world: &World) -> Result<(), String> {
    world.clock.advance(8 * DAY);
    world.sync().await;
    check::invariants(world).await?;
    world.fake.list_everything();
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    check::invariants(world).await?;
    // What is only put off, such as by a head that could not be pulled, has its
    // turn again within the hour.
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    copies_match(world).await?;
    check::recovered(world).await?;
    check::matched(world).await
}

/// An editor tries once more for what Drive said was gone. Says whether there was such a version.
async fn ask_again(world: &World) -> Result<bool, String> {
    let gaps = world.status().await.gaps;
    if !gaps.iter().any(|g| g.reason == "G2") {
        return Ok(false);
    }
    runner::tell(|| "ask again for what is gone".into());
    // Refused if this editor has lost their access.
    let asked = world.engine.retry(&world.mira, &world.link).await.is_ok();
    world.run().await;
    check::invariants(world).await?;
    Ok(asked)
}

pub async fn run(base: Base, seed: u64, bug: Option<Planted>) -> Result<(), String> {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    // Of its own, so that a history goes as it would without, up to where this befalls it.
    let mut fates = ChaCha8Rng::seed_from_u64(seed);
    fates.set_stream(1);
    let mut world = start(base, seed, bug, &mut rng).await;
    world.fake.state().fate = match fates.random_range(0..9) {
        0 => Some(Fate::Purged),
        1 => Some(Fate::Unheard),
        2 => Some(Fate::Unpinned),
        _ => None,
    };
    for _ in 0..rng.random_range(6..16) {
        step(&mut world, &mut rng).await;
        if rng.random_bool(0.1) {
            check::invariants(&world).await?;
        }
    }
    // Most histories end by pushing through whatever was set up.
    if rng.random_bool(0.5) {
        runner::tell(|| "a last race".into());
        faults::race(&mut world, &mut rng).await;
    }
    settled(&world).await?;
    let again = fates.random_bool(0.5) && ask_again(&world).await?;
    after_the_watches(&world).await?;
    if bug.is_none() {
        tally::count(&world, again).await;
    }
    Ok(())
}
