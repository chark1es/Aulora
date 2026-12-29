//! Two workers on one link. A link's claim serialises its jobs; a drain holds no
//! claim, so what it records arrives in the middle of another worker's push.

mod common;

use aulora_drive_sync::Pick;
use aulora_files::Member;
use common::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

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

// An edit lands after Drive answered the pre-check, and another worker has
// recorded it, but not committed, when the pre-check is written down.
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

// The edit is committed to the ledger between the pre-check and the send.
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

// A pull is running when a drain finds another change and asks for a pull.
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

// The lock that makes `seq` order commit order: while one worker holds an
// observation it has not committed, no other commits one for the same link.
// Something waits either way (the pending row's foreign key stops the fence),
// so what counts is that the second writer's row is not yet there.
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

// Drains hold no claim, so two workers may run one drain job. The second to
// finish must not open it again over the one queued since.
both!(two_workers_on_one_drain_job_leave_one_queued, |shared| {
    let world = World::new(shared).await;
    world.engine.poll().await.unwrap();
    let (first, a) = world.held("call list changes", 0).await;
    let slow = async { first.run_next("worker-a").await };
    let other = async {
        a.reached().await;
        // Asked again while queued, run and finished by another, asked anew.
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap().unwrap();
        world.engine.poll().await.unwrap();
        a.release();
    };
    let (ran, ()) = tokio::join!(slow, other);
    ran.unwrap();
    world.run().await;
    world.check().await;
});

// What a worker found is not what it claims: another may have run the job and
// put it off in between.
both!(a_claim_acts_on_the_job_as_it_is_then, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    world.fake.edit(&world.drive_file, &pdf(B));
    world.engine.schedule().await.unwrap();
    let (first, a) = world.held("found a job", 0).await;
    let slow = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        // Finds another head, queues a pull and puts the push off.
        world.engine.run_next("worker-b").await.unwrap().unwrap();
        a.release();
    };
    let (ran, ()) = tokio::join!(slow, other);
    assert_eq!(ran, None, "not due any more");
});

// Queueing a job checks its link by foreign key. It must not wait for a worker
// that holds the link's lock: that worker may be about to queue the same job,
// and each would then wait for the other.
both!(queueing_a_job_never_waits_for_a_links_lock, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (first, a) = world.held("claim the link", 0).await;
    let push = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        // A periodic reread falls due, so this inserts a pull for the link.
        world.clock.advance(61 * MINUTE);
        let queued = tokio::time::timeout(Duration::from_secs(5), world.engine.schedule()).await;
        a.release();
        queued.expect("waited for the claim's lock").unwrap();
    };
    tokio::join!(push, other);
});

/// Count the queued jobs of a kind.
async fn queued(world: &World, kind: &str) -> i64 {
    let query = "SELECT count(*) FROM drive_jobs WHERE kind=$1 AND state='queued'";
    sqlx::query_scalar(query)
        .bind(kind)
        .fetch_one(&world.base.pool)
        .await
        .unwrap()
}

// Asked again in a transaction that commits while the finishing worker waits
// for the job's row.
both!(an_ask_that_commits_as_the_job_ends_is_not_lost, |shared| {
    let world = World::new(shared).await;
    world.engine.poll().await.unwrap();
    let (first, a) = world.held("committed", 0).await;
    let drain = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        let mut ask = world.base.pool.begin().await.unwrap();
        sqlx::query("UPDATE drive_jobs SET asked=asked+1 WHERE kind='drain' AND state='queued'")
            .execute(&mut *ask)
            .await
            .unwrap();
        a.release();
        world.blocked().await;
        ask.commit().await.unwrap();
    };
    tokio::join!(drain, other);
    assert_eq!(queued(&world, "drain").await, 1);
});

// A pull that pauses has not answered whoever asked while it ran, and a new
// request does not inherit a spent budget.
both!(a_pull_asked_for_while_one_fails_runs_afresh, |shared| {
    let world = World::new(shared).await;
    let start = world.clock.now();
    world.fake.edit(&world.drive_file, &pdf(B));
    world.engine.poll().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    for _ in 0..6 {
        let effect = Effect::Fail(Failure::Server);
        world.fake.fault(Kind::Download, 0, effect);
    }
    let (first, a) = world.held("answer download", 5).await;
    let pull = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap();
        a.release();
    };
    tokio::join!(pull, other);
    world.run().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-later"));
    assert!(world.clock.now() - start < 30 * MINUTE, "not by the reread");
    world.check().await;
});

// Two drains read one page, the later one with a newer head. Its cursor loses,
// but what Drive told it is evidence that a pre-check has to hold against.
both!(a_drain_that_loses_its_cursor_keeps_what_it_saw, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf(B));
    world.engine.poll().await.unwrap();
    let (first, a) = world.held("commit a changes page", 0).await;
    let (second, b) = world.held("answer list changes", 0).await;
    let winner = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
        // The cursor has not moved yet, so this reads the same page again.
        let loser = async { second.run_next("worker-b").await.unwrap() };
        let order = async {
            b.reached().await;
            b.release();
            world.blocked().await;
            a.release();
        };
        tokio::join!(loser, order);
    };
    tokio::join!(winner, other);
    let head = world.fake.head_of(&world.drive_file);
    let seen = "SELECT revision_id FROM drive_observations WHERE link_id=$1 AND source='changes'";
    assert!(world.texts(seen).await.contains(&head));
});

// A copy of the queued bytes is recorded, but not committed, when R2 is judged,
// and commits before the pair moves (R2, K10).
both!(a_copy_recorded_as_the_push_commits_is_still_g8, |shared| {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (first, a) = world.held("stored a traversal", 0).await;
    let (second, b) = world.held("commit a changes page", 0).await;
    let push = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        world.fake.edit(&world.drive_file, &pdf(U));
        second.poll().await.unwrap();
        let drain = async { second.run_next("worker-b").await.unwrap() };
        let order = async {
            b.reached().await;
            a.release();
            world.blocked().await;
            b.release();
        };
        tokio::join!(drain, order);
    };
    tokio::join!(push, other);
    let gaps = world.gaps().await;
    assert!(
        gaps.iter()
            .any(|g| g.starts_with("G8 U identity ambiguous")),
        "{gaps:?}"
    );
    world.check().await;
});

// Another worker halts the link between the pre-check and the send.
both!(a_link_halted_after_the_pre_check_sends_nothing, |shared| {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (first, a) = world.held("recorded the pre-check", 0).await;
    let push = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        a.reached().await;
        // As a stale worker's ID contradiction does.
        sqlx::query(
            "INSERT INTO drive_halts(link_id,state,reason,at) VALUES ($1,'blocked','G7',0)",
        )
        .bind(&world.link)
        .execute(&world.base.pool)
        .await
        .unwrap();
        a.release();
    };
    tokio::join!(push, other);
    assert_eq!(world.fake.calls(Kind::Final), 0);
});

/// No row lock is held while Drive is asked for anything. Whatever takes one has
/// a transaction ID; the log's read-only snapshots, which linger, have none. Autovacuum has one
/// too while it writes down what it counted in a table, and is nobody's lock.
#[tokio::test]
async fn no_lock_is_held_across_a_provider_call() {
    let mut world = World::new(false).await;
    world.fake.state().final_latency_ms = 3_000;
    let pool = world.base.pool.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let asked = calls.clone();
    let probe: aulora_files::Probe = Arc::new(move |point| {
        let (pool, asked) = (pool.clone(), asked.clone());
        Box::pin(async move {
            if !point.starts_with("call ") {
                return;
            }
            asked.fetch_add(1, SeqCst);
            let open: Vec<String> = sqlx::query_scalar(
                "SELECT concat_ws(': ', application_name, state, query) FROM pg_stat_activity
                 WHERE datname=current_database() AND backend_xid IS NOT NULL
                 AND backend_type='client backend'",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            assert!(open.is_empty(), "{point}: {open:?}");
        })
    });
    let engine = world.base.engine(&world, world.shape).await;
    world.engine = engine.with_probe(probe);
    // A resume, a lost reply, a pull, a restarted log and a retirement.
    world.fake.fault(Kind::Final, 0, Effect::Accept(4));
    world.push(U).await;
    let lost = Effect::Lose(Failure::Transport);
    world.fake.fault(Kind::Final, 0, lost);
    world.push("synthetic-U2").await;
    world.fake.edit(&world.drive_file, &pdf(B));
    let expired = Effect::Fail(Failure::PageExpired);
    world.fake.fault(Kind::Changes, 0, expired);
    world.sync().await;
    world.after_the_watch().await;
    assert_eq!(world.head_bytes().await, pdf(B));
    assert!(calls.load(SeqCst) > 40, "{}", calls.load(SeqCst));
}

// A worker stalls between recording its final send and making it, for longer
// than the lease. Another takes over, is told that nothing arrived, and resumes;
// then the old bytes land first (I19, L5). Drive commits once, and it is judged.
both!(
    a_stalled_send_that_lands_during_a_resume_commits_once,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (first, a) = world.held("call final chunk", 0).await;
        let (second, b) = world.held("call final chunk", 0).await;
        let stalled = async { first.run_next("worker-a").await.unwrap() };
        let other = async {
            a.reached().await;
            world.clock.advance(200_000);
            let resume = async { second.run_next("worker-b").await.unwrap() };
            let order = async {
                b.reached().await;
                a.release();
                while world.fake.aulora_writes(&world.drive_file).is_empty() {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                world.clock.advance(1);
                b.release();
            };
            tokio::join!(resume, order);
        };
        tokio::join!(stalled, other);
        world.run().await;
        assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
        world.check().await;
        world.after_the_watch().await;
        world.check().await;
    }
);

/// One person's 200 files don't keep another one's from their turn.
#[tokio::test]
async fn whoever_has_one_save_goes_between_those_of_another() {
    let world = World::single(false).await;
    let mut hers = vec![];
    for _ in 0..199 {
        hers.push(world.sibling().await);
    }
    let theo = world.base.actor("theo").await;
    let drive_file = "syn-theo-s".to_owned();
    world
        .fake
        .create(&drive_file, None, "grant-theo", &pdf("synthetic-theo"));
    let grant = world.engine.add_grant(&theo, "grant-theo").await.unwrap();
    let pick = Pick {
        grant: grant.clone(),
        drive_file: drive_file.clone(),
        file: format!("{:032x}", 0xabc_u32),
        access: vec![Member {
            member: "theo".into(),
            editor: true,
        }],
    };
    let file = pick.file.clone();
    let link = world.engine.pick(&theo, pick).await.unwrap();
    let mut his = world.beside(link, drive_file);
    (his.mira, his.file, his.grant) = (theo, file, grant);

    world.save(&pdf(U)).await;
    for link in &hers {
        link.save(&pdf(U)).await;
    }
    world.engine.schedule().await.unwrap();
    world.clock.advance(MINUTE);
    his.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let is_sent = |link: &World| world.fake.head_bytes(&link.drive_file) == pdf(U);
    let sent = || hers.iter().filter(|link| is_sent(link)).count();
    let mut turns = 0;
    while !is_sent(&his) {
        world.engine.run_next("worker-a").await.unwrap().unwrap();
        turns += 1;
        assert!(turns <= 4, "{} of hers went first", sent());
    }
    // And hers go on meanwhile.
    for _ in 0..8 {
        world.engine.run_next("worker-a").await.unwrap().unwrap();
    }
    assert!(sent() >= 3, "{}", sent());
}
