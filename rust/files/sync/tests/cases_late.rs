//! R7: L1–L5, the steps of Ex8 and fixture (n). Sessions are abandoned here the
//! three ways the engine can abandon one: a newer save, a new Drive head, or a
//! fresh check that cannot be made.

mod common;

use aulora_drive_sync::LinkState;
use common::*;

const U: &str = "synthetic-U";

/// The final chunk comes back 308 and the fresh check finds B: S-77 is
/// outstanding and the pull is queued but has not run (Ex8 step 1).
async fn abandoned_over_b(shared: bool) -> (World, String) {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    world.edit_when(Kind::Final, Side::After, "synthetic-B");
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    assert_eq!(world.session_states().await, ["outstanding"]);
    let session = session_of(&world, 0).await;
    (world, session)
}

async fn session_of(world: &World, nth: usize) -> String {
    let ids = world
        .texts("SELECT id FROM drive_sessions WHERE link_id=$1 ORDER BY created_at,id")
        .await;
    ids[nth].clone()
}

/// A push whose session is left behind with nothing lost: the first one cannot
/// make its fresh check, and a retry commits the same save through a second.
async fn inert_then_committed(shared: bool) -> (World, String) {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    world.when(Kind::Final, Side::After, |fake| {
        for _ in 0..4 {
            fake.fault(Kind::Head, 0, Effect::Fail(Failure::Server));
        }
    });
    world.push(U).await;
    let first = session_of(&world, 0).await;
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    let start = world.clock.now();
    world.run().await;
    // L2: the push waited while a request could still be in flight.
    assert!(world.clock.now() - start >= 20_000);
    assert_eq!(world.session_states().await, ["inert", "reconciled"]);
    assert!(world.gaps().await.is_empty(), "no review is needed");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    (world, first)
}

fn late_detected(gaps: &[String]) -> bool {
    gaps.iter().any(|g| g == "G8 suspected late completion")
}

both!(l1_a_late_2xx_before_another_push_is_g8, |shared| {
    let world = World::single(shared).await;
    // The bytes arrive after the sender gave up, and after the fresh check.
    world
        .fake
        .fault(Kind::Final, 0, Effect::Late { ms: 45_000 });
    world.fake.set_hook(|fake, kind, side| {
        // The fresh check after the 308 cannot be made.
        if (kind, side) == (Kind::Status, Side::After) {
            for _ in 0..4 {
                fake.fault(Kind::Head, 0, Effect::Fail(Failure::Server));
            }
        }
    });
    world.push(U).await;
    world.fake.clear_hook();
    let before = world.status().await;
    world.clock.advance(60_000);
    world.fake.arrive();
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert_eq!(
        status.drive_revision, before.drive_revision,
        "the pair stays"
    );
    assert!(
        late_detected(&world.gaps().await),
        "{:?}",
        world.gaps().await
    );
    assert_eq!(world.owed().await, ["revision"], "U, until its review");
    assert_eq!(world.fake.calls(Kind::StartUpload), 1, "no second push");
    world.check().await;
});

both!(l1_a_late_completion_seen_through_changes_is_g8, |shared| {
    let (world, session) = abandoned_over_b(shared).await;
    world.fake.stale_send(&session, &pdf(U));
    world.sync().await;
    assert!(
        late_detected(&world.gaps().await),
        "{:?}",
        world.gaps().await
    );
    world.check().await;
});

both!(
    l2_the_push_waits_only_while_a_request_could_be_in_flight,
    |shared| {
        let (world, _) = inert_then_committed(shared).await;
        // An inert session wrote nothing, so its push has no window either.
        let open = "SELECT count(*) FROM drive_pushes WHERE link_id=$1 AND may_have_written";
        assert_eq!(world.count(open).await, 1, "only the one that committed");
        world.check().await;
    }
);

both!(l2_a_dead_workers_lease_holds_the_next_push, |shared| {
    let mut world = World::single(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
    world.save(&pdf(U)).await;
    assert!(world.die_at("answer final chunk", 0).await);
    let died = world.clock.now();
    // The editor saves again ten seconds later (Ex8 step 5).
    world.clock.advance(10_000);
    world.save(&pdf("synthetic-U2")).await;
    world.engine.schedule().await.unwrap();
    assert!(
        world.engine.run_next("worker-b").await.unwrap().is_none(),
        "leased"
    );
    world.run().await;
    assert!(world.clock.now() - died >= 120_000);
    // Ex8 step 6: bytes are missing, so it is inert and the push goes on.
    assert_eq!(world.session_states().await[0], "inert");
    assert_eq!(
        world.fake.head_bytes(&world.drive_file),
        pdf("synthetic-U2")
    );
    assert!(world.gaps().await.is_empty());
    world.check().await;
});

both!(l3_a_late_u_behind_c_is_found_after_a_restart, |shared| {
    let (mut world, session) = abandoned_over_b(shared).await;
    let base = world.status().await.drive_revision;
    world.restart().await;
    world.fake.stale_send(&session, &pdf(U));
    world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert_eq!(status.drive_revision, base, "the pair stays at r1701");
    assert!(
        late_detected(&world.gaps().await),
        "{:?}",
        world.gaps().await
    );
    let imports = "SELECT count(*) FROM drive_imports WHERE link_id=$1";
    assert_eq!(
        world.count(imports).await,
        1,
        "C is not imported before reconciliation"
    );
    let detail: Vec<String> = world
        .texts("SELECT detail FROM drive_owed WHERE link_id=$1 AND kind='inspection'")
        .await;
    assert!(
        detail[0].contains(&format!("\"from\":\"{base}\"")),
        "{detail:?}"
    );
    world.check().await;
});

both!(
    l4_a_stale_send_to_an_inert_session_is_g8_during_the_watch,
    |shared| {
        let (world, first) = inert_then_committed(shared).await;
        world.clock.advance(2 * DAY);
        world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
        world.fake.stale_send(&first, &pdf(U));
        world.sync().await;
        assert!(
            late_detected(&world.gaps().await),
            "{:?}",
            world.gaps().await
        );
        assert_eq!(world.status().await.state, LinkState::Stopped);
    }
);

both!(
    n_opus_stale_u1_displaces_b_which_is_captured_off_its_boundary,
    |shared| {
        let (world, first) = inert_then_committed(shared).await;
        let session = "SELECT boundary_revision::text FROM drive_sessions
                       WHERE link_id=$1 ORDER BY created_at,id";
        let boundary: i64 = world.texts(session).await[0].parse().unwrap();
        let b = world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
        world.fake.stale_send(&first, &pdf(U));
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        // Down for a while, then catch up and retire.
        world.after_the_watch().await;
        assert!(late_detected(&world.gaps().await), "U1 is G8");
        assert_eq!(world.status().await.state, LinkState::Stopped);
        world
            .recovered(&b, boundary, &["G7 ambiguous placement"])
            .await;
        let unretired = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
        assert_eq!(world.count(unretired).await, 0, "B outlives the watch");
        world.check().await;
    }
);

both!(
    ex8_step9_a_retired_digest_is_a_record_and_blocks_nothing,
    |shared| {
        let (world, first) = inert_then_committed(shared).await;
        world.fake.stale_send(&first, &pdf(U));
        // A session's URI lasts a week, so the stale bytes landed within it.
        let stale = world.fake.head_of(&world.drive_file);
        world.fake.hide(&stale);
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.after_the_watch().await;
        let unretired = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
        assert_eq!(world.count(unretired).await, 0, "{:?}", world.owed().await);
        world.fake.state().hidden.clear();
        world.clock.advance(31 * DAY);
        world.sync().await;
        let note = "SELECT annotation FROM drive_revisions
                WHERE link_id=$1 AND annotation IS NOT NULL";
        assert_eq!(
            world.texts(note).await,
            ["possible late completion (retired session)"]
        );
        // One for each session with that digest, over once the file was listed.
        let inspected = "SELECT count(*) FROM drive_owed WHERE link_id=$1
                         AND kind='retired_inspection' AND inspected AND closed_at IS NOT NULL";
        assert_eq!(world.count(inspected).await, 2);
        assert!(world.owed().await.is_empty());
        assert_eq!(world.fake.calls(Kind::Pin), 0, "the log has these bytes");
        assert_eq!(world.status().await.state, LinkState::Active);
        assert!(world.gaps().await.is_empty());
        let next = world.push("synthetic-U3").await;
        assert_eq!(world.status().await.revision, next, "pushes continue");
    }
);

both!(
    n_the_watch_outlives_reconciliation_until_retirement,
    |shared| {
        let world = World::new(shared).await;
        world.push(U).await;
        let unretired = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
        world.clock.advance(6 * DAY);
        world.sync().await;
        assert_eq!(world.count(unretired).await, 1);
        world.clock.advance(2 * DAY);
        world.sync().await;
        assert_eq!(world.count(unretired).await, 0);
        assert!(world.owed().await.is_empty(), "nothing was left unimported");
        let boundary = "SELECT count(*) FROM drive_sessions
                    WHERE link_id=$1 AND boundary_drive_revision IS NOT NULL";
        assert_eq!(
            world.count(boundary).await,
            1,
            "kept with the digest for good"
        );
        world.check().await;
    }
);

// Drive users displaced B themselves, and no pull saw it as head. Nothing says
// whether U did, so it is captured, and pushes go on.
both!(
    n_a_coalesced_revision_is_captured_and_blocks_nothing,
    |shared| {
        let world = World::new(shared).await;
        let p = world.status().await.revision;
        world.push(U).await;
        let b = world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.sync().await;
        assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
        world.after_the_watch().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Active, "{status:?}");
        assert!(status.owed.is_empty(), "{status:?}");
        world.recovered(&b, p, &["G7 ambiguous placement"]).await;
        let next = world.push("synthetic-U2").await;
        assert_eq!(world.status().await.revision, next);
        world.check().await;
    }
);

/// One worker is held at `point` while the lease runs out and another takes
/// over; then it goes on.
async fn overtaken(shared: bool, point: &'static str) -> World {
    let mut world = World::single(shared).await;
    let reached = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let (at, go) = (reached.clone(), release.clone());
    let once = std::sync::atomic::AtomicBool::new(true);
    let probe: aulora_files::Probe = std::sync::Arc::new(move |here| {
        let stop = here == point && once.swap(false, std::sync::atomic::Ordering::SeqCst);
        let (at, go) = (at.clone(), go.clone());
        Box::pin(async move {
            if stop {
                at.notify_one();
                go.notified().await;
            }
        })
    });
    let shape = world.shape;
    let engine = world.base.engine(&world, shape).await;
    let first = engine.with_probe(probe);
    world.restart().await;
    world.save(&pdf(U)).await;
    first.schedule().await.unwrap();
    let late = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        reached.notified().await;
        world.clock.advance(200_000);
        world.run().await;
        release.notify_one();
    };
    tokio::join!(late, other);
    world
}

both!(
    l5_a_worker_that_wakes_late_is_refused_by_the_fence,
    |shared| {
        let world = overtaken(shared, "recorded the pre-check").await;
        assert_eq!(world.fake.calls(Kind::Final), 1, "only the new worker sent");
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
        assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
        world.check().await;
    }
);

both!(a_stale_worker_finishing_late_commits_nothing, |shared| {
    let world = overtaken(shared, "answer final chunk").await;
    assert_eq!(world.fake.calls(Kind::Final), 1);
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    let attributed = "SELECT count(*) FROM drive_revisions
                      WHERE link_id=$1 AND attributed_to IS NOT NULL";
    assert_eq!(world.count(attributed).await, 1);
    assert_eq!(world.status().await.state, LinkState::Active);
    world.check().await;
});

both!(
    a_lease_that_ends_during_the_final_chunk_is_taken_over,
    |shared| {
        let world = World::single(shared).await;
        world.fake.state().reply_latency_ms = 5_000;
        world.save(&pdf(U)).await;
        let clock = world.clock.clone();
        let sent = std::sync::Arc::new(tokio::sync::Notify::new());
        let at = sent.clone();
        world.when(Kind::Final, Side::After, move |_| {
            clock.advance(200_000);
            at.notify_one();
        });
        world.engine.schedule().await.unwrap();
        let slow = async { world.engine.run_next("worker-a").await.unwrap() };
        let other = async {
            sent.notified().await;
            world.run().await;
        };
        tokio::join!(slow, other);
        assert_eq!(world.fake.calls(Kind::Final), 1);
        assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
        assert_eq!(
            world.status().await.drive_revision,
            world.fake.head_of(&world.drive_file)
        );
        world.check().await;
    }
);

both!(
    a_watch_that_cannot_be_retired_pauses_and_stays_open,
    |shared| {
        let world = World::new(shared).await;
        world.push(U).await;
        world.fake.remove(&world.drive_file);
        world.sync().await;
        // `run` panics if the retirement is queued again and again.
        world.clock.advance(8 * DAY);
        world.run().await;
        let paused = "SELECT kind FROM drive_jobs WHERE link_id=$1 AND state='paused'";
        assert_eq!(world.texts(paused).await, ["retire"]);
        let watched = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
        assert_eq!(world.count(watched).await, 1);
        world.check().await;
    }
);

// Jobs have no promised order: another may claim the link before the push that
// has to judge its own session.
both!(
    r8_a_takeover_leaves_the_session_for_its_own_push_to_judge,
    |shared| {
        let mut world = World::single(shared).await;
        world.save(&pdf(U)).await;
        assert!(world.die_at("answer final chunk", 0).await);
        let later = "UPDATE drive_jobs SET not_before=$1 WHERE kind='push' AND state='queued'";
        sqlx::query(later)
            .bind(world.clock.now() + 200_000)
            .execute(&world.base.pool)
            .await
            .unwrap();
        world.clock.advance(150_000);
        world.engine.poll().await.unwrap();
        // The drain, then the pull, which takes the dead worker's claim over.
        for _ in 0..2 {
            world.engine.run_next("worker-b").await.unwrap().unwrap();
        }
        assert_eq!(world.session_states().await, ["outstanding"]);
        let lease = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND prior_lease_until>0";
        assert_eq!(world.count(lease).await, 1);
        world.run().await;
        assert!(world.gaps().await.is_empty(), "{:?}", world.gaps().await);
        assert_eq!(
            world.status().await.drive_revision,
            world.fake.head_of(&world.drive_file)
        );
        world.check().await;
    }
);

// An omitted late completion first shows in a push's own baseline, with the
// head still P. Nothing more goes to Drive.
both!(
    r7_a_late_completion_found_at_the_pre_check_sends_nothing,
    |shared| {
        let (world, first) = inert_then_committed(shared).await;
        world.fake.stale_send(&first, &pdf(U));
        let stale = world.fake.head_of(&world.drive_file);
        world.fake.hide(&stale);
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.sync().await;
        assert!(world.gaps().await.is_empty(), "not seen yet");
        world.fake.state().hidden.clear();
        let sent = world.fake.calls(Kind::Final);
        world.push("synthetic-U3").await;
        assert!(
            late_detected(&world.gaps().await),
            "{:?}",
            world.gaps().await
        );
        assert_eq!(world.fake.calls(Kind::Final), sent);
        world.check().await;
    }
);

// The completion body states other bytes than the session carried, so U is known
// by a wrong digest first. The listing then shows whose it is (R20).
both!(
    r7_our_own_revision_is_known_by_any_content_drive_gave_it,
    |shared| {
        let world = World::single(shared).await;
        world
            .fake
            .fault(Kind::Final, 0, Effect::Body(Lie::OtherBytes));
        world.push(U).await;
        world.clock.advance(61 * MINUTE);
        world.run().await;
        assert_eq!(world.fake.calls(Kind::Pin), 0, "never one of our own");
        let gaps = world.gaps().await;
        let g8 = gaps.iter().filter(|g| g.starts_with("G8")).count();
        assert_eq!(g8, 1, "{gaps:?}");
        let noted = "SELECT annotation FROM drive_revisions
                     WHERE link_id=$1 AND annotation IS NOT NULL";
        assert_eq!(world.texts(noted).await, ["suspected late completion"]);
        world.check().await;
    }
);
