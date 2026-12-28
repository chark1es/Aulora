//! Faults on any call, and another user writing in the middle of a push.

use super::{pick, save, text};
use crate::common::*;
use rand::Rng;
use rand_chacha::ChaCha8Rng;

const KINDS: [Kind; 20] = [
    Kind::Metadata,
    Kind::Head,
    Kind::Download,
    Kind::List,
    Kind::StartToken,
    Kind::Changes,
    Kind::StartUpload,
    Kind::Chunk,
    Kind::Final,
    Kind::Status,
    Kind::Revision,
    Kind::Pin,
    Kind::Media,
    Kind::GenerateId,
    Kind::StartCreate,
    Kind::Create,
    Kind::Rename,
    Kind::Permissions,
    Kind::Give,
    Kind::Take,
];

const FAILURES: [Failure; 7] = [
    Failure::RateLimited,
    Failure::Server,
    Failure::Transport,
    Failure::Timeout,
    Failure::Unreadable,
    Failure::PageExpired,
    Failure::Refused,
];

fn effect(kind: Kind, rng: &mut ChaCha8Rng) -> Effect {
    let failure = *pick(rng, &FAILURES);
    let lie = *pick(rng, &[Lie::OtherFile, Lie::OldHead, Lie::OtherBytes]);
    match (kind, rng.random_range(0..10)) {
        (Kind::Final, 0) => Effect::Late {
            ms: rng.random_range(1_000..300_000),
        },
        (Kind::Final, 1) => Effect::Hold,
        (Kind::Final | Kind::Chunk, 2 | 3) => Effect::Accept(rng.random_range(0..3) * 16),
        (Kind::Final | Kind::Status, 4) => Effect::NoBody,
        (Kind::Final | Kind::Status, 5) if rng.random_bool(0.4) => Effect::Body(lie),
        (Kind::Head | Kind::Download, 0 | 1) => Effect::Stale(rng.random_range(1..3)),
        (Kind::Media, 0) => Effect::Garble,
        (Kind::Media, 1) => Effect::Truncate,
        (_, 0..=6) => Effect::Fail(failure),
        _ => Effect::Lose(failure),
    }
}

/// Faults, mostly around the final chunk and what follows it.
pub fn arm(world: &World, rng: &mut ChaCha8Rng) {
    for _ in 0..rng.random_range(1..4) {
        let kind = match rng.random_range(0..13) {
            0..4 => Kind::Final,
            4..6 => Kind::Status,
            6..9 => *pick(rng, &[Kind::Revision, Kind::Pin, Kind::Media]),
            _ => *pick(rng, &KINDS),
        };
        let skip = match kind {
            // Step 4 asks these seldom: one that lets many through is never met.
            Kind::Final | Kind::Status | Kind::Revision | Kind::Pin | Kind::Media => {
                rng.random_range(0..2)
            }
            _ => rng.random_range(0..6),
        };
        let effect = effect(kind, rng);
        world.fake.fault(kind, skip, effect);
    }
}

/// Queue a save and run its push while another user writes at one or two of
/// its points, above all between the final pre-check and the commit.
pub async fn race(world: &mut World, rng: &mut ChaCha8Rng) {
    save(world, rng).await;
    if rng.random_bool(0.4) {
        arm(world, rng);
    }
    let queued = world.head_bytes().await;
    let mut edits = Vec::new();
    for _ in 0..rng.random_range(0..3) {
        let kind = match rng.random_range(0..10) {
            0..5 => Kind::Final,
            5 => Kind::Status,
            6 => Kind::List,
            7 => Kind::Head,
            _ => *pick(rng, &KINDS),
        };
        let side = if rng.random_bool(0.5) {
            Side::Before
        } else {
            Side::After
        };
        let bytes = match rng.random_range(0..5) {
            0 => queued.clone(),
            _ => pdf(&text(rng)),
        };
        edits.push((kind, side, rng.random_range(0..3_u32), bytes));
    }
    let file = world.drive_file.clone();
    let edits = std::sync::Mutex::new(edits);
    world.fake.set_hook(move |fake, kind, side| {
        let mut edits = edits.lock().unwrap();
        edits.retain_mut(|(at, when, skip, bytes)| {
            if (*at, *when) != (kind, side) {
                return true;
            }
            if *skip > 0 {
                *skip -= 1;
                return true;
            }
            fake.edit(&file, bytes);
            false
        });
    });
    if rng.random_bool(0.25) {
        let index = rng.random_range(0..90);
        world.die_at_index(index).await;
    }
    world.sync().await;
    world.fake.clear_hook();
}
