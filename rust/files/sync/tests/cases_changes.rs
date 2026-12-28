//! Discovery and Changes: C1–C5, Ex6 and fixture (k).

mod common;
mod history;

use aulora_drive_sync::{LinkState, Planted};
use common::*;

const U: &str = "synthetic-U";

async fn imports(world: &World) -> i64 {
    world
        .count("SELECT count(*) FROM drive_imports WHERE link_id=$1")
        .await
}

both!(c1_a_coalesced_entry_hides_nothing_that_matters, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B1"));
    world.fake.edit(&world.drive_file, &pdf("synthetic-B2"));
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-B2"));
    assert_eq!(imports(&world).await, 2, "the first and the head");
    assert!(
        world.gaps().await.is_empty(),
        "a missing entry proves nothing"
    );
    // Aulora has written nothing here, so B1 is no loss of its making. It stays
    // owed by name and costs no pin until a push has gone over something.
    assert_eq!(world.owed().await, ["revision"]);
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    world.check().await;
    let p = world.status().await.revision;
    world.push("synthetic-U").await;
    let b1 = world.revision_of("synthetic-B1");
    let capture = world.capture_of(&b1).await;
    assert_ne!(capture.base, p, "seen before the pull that made this pair");
    assert_eq!(world.gaps_of(&b1).await, ["G7 ambiguous placement"]);
    world.check().await;
});

both!(
    c2_c4_a_lower_version_is_recorded_without_moving_back,
    |shared| {
        let world = World::new(shared).await;
        let file = world.drive_file.clone();
        let older = world.fake.edit(&file, &pdf("synthetic-B1"));
        let version = world.fake.state().files[&file].version;
        world.fake.edit(&file, &pdf("synthetic-B2"));
        world.sync().await;
        let pair = world.status().await.drive_revision;
        // Reported after the newer one, and ordered by version.
        world.fake.report(&file, &older, version);
        world.sync().await;
        assert_eq!(world.status().await.drive_revision, pair);
        assert_eq!(world.status().await.state, LinkState::Active);
        let recorded = "SELECT count(*) FROM drive_observations
                    WHERE link_id=$1 AND source='changes' AND version=";
        assert_eq!(world.count(&format!("{recorded}{version}")).await, 1);
        world.check().await;
    }
);

both!(c3_one_version_with_two_heads_pauses_the_pull, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    let p = world.fake.head_of(&file);
    world.fake.edit(&file, &pdf("synthetic-B"));
    let version = world.fake.state().files[&file].version;
    // The only entry shows P at the version a direct read gives B.
    world.fake.state().logs.clear();
    world.fake.report(&file, &p, version);
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.notices, ["one version with two heads"]);
    assert_eq!(imports(&world).await, 1);
    world.check().await;
});

both!(c3_inside_an_open_push_is_g7, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    let old = world.fake.head_of(&file);
    world.fake.edit(&file, &pdf("synthetic-P2"));
    world.sync().await;
    world.when(Kind::Chunk, Side::After, move |fake| {
        let version = fake.state().files[&file].version;
        fake.report(&file, &old, version);
    });
    world.push(U).await;
    let gaps = world.gaps().await;
    assert!(
        gaps.iter().any(|g| g == "G7 one version with two heads"),
        "{gaps:?}"
    );
});

/// Every head read from the pre-check on answers from an older replica.
fn lag(world: &World, reads: u32) {
    let left = std::sync::atomic::AtomicU32::new(reads);
    let checking = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::List, Side::After) {
            checking.store(true, SeqCst);
        }
        if (kind, side) == (Kind::Changes, Side::After) && checking.load(SeqCst) {
            let take = left.try_update(SeqCst, SeqCst, |n| n.checked_sub(1));
            if take.is_ok() {
                fake.fault(Kind::Head, 0, Effect::Stale(1));
            }
        }
    });
}

/// A push with a metadata change that the baseline sees before the pre-check.
async fn touched_push(shared: bool, stale_reads: u32) -> World {
    let world = World::new(shared).await;
    world.fake.touch(&world.drive_file);
    lag(&world, stale_reads);
    world.save(&pdf(U)).await;
    world.run().await;
    world
}

both!(c5_a_lagging_pre_check_is_read_again, |shared| {
    let world = touched_push(shared, 1).await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    let reads = "SELECT count(*) FROM drive_observations WHERE link_id=$1 AND source='precheck'";
    assert_eq!(
        world.count(reads).await,
        2,
        "one lagging read, then one that passed"
    );
    world.check().await;
});

both!(c5_a_pre_check_that_never_catches_up_pauses, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.fake.touch(&file);
    let listed = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::List, Side::After) {
            listed.store(true, SeqCst);
        }
        // Once the baseline is taken, every read is a change behind.
        let checking = listed.load(SeqCst) && fake.calls(Kind::Changes) >= 2;
        if (kind, side) == (Kind::Head, Side::Before) && checking {
            fake.fault(Kind::Head, 0, Effect::Stale(1));
        }
    });
    world.save(&pdf(U)).await;
    world.run().await;
    let paused = "SELECT kind FROM drive_jobs WHERE link_id=$1 AND state='paused' ORDER BY id";
    assert!(world.texts(paused).await.contains(&"push".to_owned()));
    assert_eq!(world.fake.calls(Kind::Final), 0);
    let reads = "SELECT count(*) FROM drive_observations WHERE link_id=$1 AND source='precheck'";
    assert_eq!(world.count(reads).await, 4, "one read and three rereads");
    let spread = "SELECT max(at)-min(at) FROM drive_observations
                  WHERE link_id=$1 AND source='precheck'";
    assert!(world.count(spread).await >= 250 + 500 + 1000);
});

both!(
    k_an_expired_log_token_reconciles_every_linked_id,
    |shared| {
        let world = World::new(shared).await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
        let next = world.fake.state().next_seq;
        world.fake.state().oldest_token = next;
        world.sync().await;
        assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
        assert_eq!(world.fake.calls(Kind::StartToken), 2);
        world.check().await;
    }
);

both!(k_a_change_to_an_unlinked_file_is_ignored, |shared| {
    let world = World::new(shared).await;
    let drive = shared.then_some(SHARED);
    world
        .fake
        .create("syn-other", drive, GRANT, &pdf("synthetic-other"));
    world.sync().await;
    assert_eq!(imports(&world).await, 1);
    world.check().await;
});

/// The worker dies with a page of changes in hand, and another takes the drain up.
async fn dies_with_a_page(world: &mut World) {
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.engine.poll().await.unwrap();
    assert!(world.die_at("commit a changes page", 0).await);
    world.run().await;
}

both!(
    k_a_page_is_replayed_after_a_death_before_its_commit,
    |shared| {
        let mut world = World::new(shared).await;
        dies_with_a_page(&mut world).await;
        assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
        assert_eq!(imports(&world).await, 2);
        world.check().await;
    }
);

both!(k_changes_coalesce_so_linked_ids_are_read_again, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    // The entry never arrives.
    world.fake.state().logs.clear();
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
    world.check().await;
});

// The same history with the cursor saved before the jobs. Drive never shows the
// change again, and the link says that all is well. Only the hourly reread ends that.
#[tokio::test]
async fn catches_a_cursor_saved_before_the_jobs() {
    let shape = Shape {
        bug: Some(Planted::CursorBeforeJobs),
        ..Shape::default()
    };
    let mut world = World::shaped(Base::new().await, shape).await;
    dies_with_a_page(&mut world).await;
    let judged = history::settled(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("but Drive and Aulora differ"), "{why}");
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
}

both!(
    a_list_of_changes_without_an_end_ends_with_its_job,
    |shared| {
        let world = World::new(shared).await;
        world.endless(Kind::Changes);
        world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
        let before = world.fake.calls(Kind::Changes);
        world.sync().await;
        let asked = world.fake.calls(Kind::Changes) - before;
        assert!((2..400).contains(&asked), "{asked}");
        // Once Drive answers like itself again, all goes on.
        world.ends_again();
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.sync().await;
        assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
    }
);
