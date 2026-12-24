//! Two workers on one link. A link's claim serialises its jobs; a drain holds no
//! claim, so what it records arrives in the middle of another worker's push.

mod common;

use common::*;

const U: &str = "synthetic-U";
const B: &str = "someone's work in Drive";

async fn imported(world: &World, revision: &str) -> bool {
    let query = "SELECT revision_id FROM drive_revisions
                 WHERE link_id=$1 AND imported IS NOT NULL";
    world.texts(query).await.iter().any(|r| r == revision)
}

async fn covered(world: &World, revision: &str) -> bool {
    let owed = world
        .texts("SELECT detail FROM drive_owed WHERE link_id=$1")
        .await;
    imported(world, revision).await || owed.iter().any(|d| d.contains(revision))
}

/// A edit lands after Drive answered the pre-check, and another worker has
/// recorded it, but not committed, when the pre-check is written down.
both!(
    an_edit_seen_by_another_worker_during_the_pre_check,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        // The fourth head read is the pre-check's.
        let (first, a) = world.held("answer head", 3).await;
        let (second, b) = world.held("commit a changes page", 0).await;
        let pusher = async { first.run_next("worker-a").await.unwrap() };
        let other = async {
            a.reached().await;
            let edit = world.fake.edit(&world.drive_file, &pdf(B));
            second.poll().await.unwrap();
            let drain = async { second.run_next("worker-b").await.unwrap() };
            let order = async {
                b.reached().await;
                a.release();
                // A writes what it saw only after B has.
                world.blocked().await;
                b.release();
            };
            tokio::join!(drain, order);
            edit
        };
        let (_, edit) = tokio::join!(pusher, other);
        world.run().await;
        world.sync().await;
        assert!(covered(&world, &edit).await, "{:?}", world.status().await);
        world.check().await;
        world.after_the_watch().await;
        world.check().await;
    }
);

/// The edit is committed to the ledger between the pre-check and the send.
both!(
    r23_a_newer_head_recorded_before_the_send_stops_it,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (first, a) = world.held("recorded the pre-check", 0).await;
        let pusher = async { first.run_next("worker-a").await.unwrap() };
        let other = async {
            a.reached().await;
            world.fake.edit(&world.drive_file, &pdf(B));
            world.engine.poll().await.unwrap();
            world.engine.run_next("worker-b").await.unwrap();
            a.release();
        };
        tokio::join!(pusher, other);
        assert_eq!(world.fake.calls(Kind::Final), 0, "nothing left for Drive");
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(B));
        world.run().await;
        world.check().await;
    }
);

/// A pull is running when a drain finds another change and asks for a pull.
both!(a_pull_asked_for_while_one_runs_is_not_lost, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-first"));
    world.engine.poll().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    // Held with its two head reads done, about to import.
    let (first, a) = world.held("import", 0).await;
    let puller = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-second"));
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap();
        a.release();
    };
    tokio::join!(puller, other);
    world.run().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-second"));
    world.check().await;
});

/// The lock that makes `seq` order commit order: while one worker holds an
/// observation it has not committed, no other commits one for the same link.
/// Something waits either way (the pending row's foreign key stops the fence),
/// so what counts is that the second writer's row is not yet there.
both!(a_second_writer_of_a_ledger_waits_for_the_first, |shared| {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (first, a) = world.held("answer head", 3).await;
    let (second, b) = world.held("commit a changes page", 0).await;
    let push = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        world.fake.edit(&world.drive_file, &pdf(B));
        second.poll().await.unwrap();
        let drain = async { second.run_next("worker-b").await.unwrap() };
        let order = async {
            b.reached().await;
            a.release();
            world.blocked().await;
            let written = "SELECT count(*) FROM drive_observations
                           WHERE link_id=$1 AND source='precheck'";
            assert_eq!(world.count(written).await, 0, "it wrote ahead of B");
            b.release();
        };
        tokio::join!(drain, order);
    };
    tokio::join!(push, other);
});
