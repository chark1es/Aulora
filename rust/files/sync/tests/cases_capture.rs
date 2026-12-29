//! F1, F2, F4, F6 and F7 (F3 and F5 are pins, F8 is K4 and K7), and what a
//! capture does beside other work: death, takeover, late evidence, lost access.

mod common;

use aulora_drive_sync::LinkState;
use common::*;

const U: &str = "synthetic-U";
const B: &str = "synthetic-B";
const OMISSION: &str = "G7 baseline omission not excluded";

/// A push that displaced B, up to its commit. Nothing is inspected yet.
async fn displaced(world: &World) -> (i64, String) {
    let p = world.status().await.revision;
    world.edit_when(Kind::Final, Side::Before, B);
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    world.fake.clear_hook();
    assert_eq!(world.owed().await, ["interval"]);
    (p, world.revision_of(B))
}

/// More failures of one kind than all attempts at a capture together make.
fn keep_failing(world: &World, kind: Kind, effect: Effect) {
    for _ in 0..30 {
        world.fake.fault(kind, 0, effect);
    }
}

/// Nothing was captured, and sync goes on from U all the same.
async fn went_on_without(world: &World, revision: &str) {
    let status = world.status().await;
    assert!(status.captures.is_empty(), "{status:?}");
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert!(status.owed.is_empty(), "{status:?}");
    let named = |r: &&aulora_drive_sync::GapNote| r.revision.as_deref() == Some(revision);
    assert_eq!(status.gaps.iter().filter(named).count(), 1, "{status:?}");
    world.fake.state().faults.clear();
    let next = world.push("synthetic-U2").await;
    assert_eq!(world.status().await.revision, next);
    world.check().await;
}

both!(
    f1_i16_an_omission_after_a_restart_is_g1_and_read_directly,
    |shared| {
        let mut world = World::new(shared).await;
        let (p, b) = displaced(&world).await;
        world.fake.hide(&b);
        world.restart().await;
        world.run().await;
        let gaps = ["G1 a listing left it out", OMISSION];
        world.recovered(&b, p, &gaps).await;
        assert_eq!(world.status().await.state, LinkState::Active);
        world.check().await;
    }
);

both!(f2_i17_a_revision_purged_before_its_pin_is_g2, |shared| {
    let world = World::new(shared).await;
    let (_, b) = displaced(&world).await;
    world.fake.purge(&world.drive_file, &b);
    world.run().await;
    assert_eq!(world.gaps_of(&b).await, ["G2 Drive no longer has it"]);
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    went_on_without(&world, &b).await;
});

// One "not found" may come from a copy that has not heard of the revision.
both!(one_not_found_is_no_proof_of_a_loss, |shared| {
    let world = World::new(shared).await;
    let (p, b) = displaced(&world).await;
    let missing = Effect::Fail(Failure::NotFound);
    for _ in 0..2 {
        world.fake.fault(Kind::Revision, 0, missing);
    }
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    world.check().await;
});

both!(f4_a_refused_download_is_g4_and_keeps_the_pin, |shared| {
    let world = World::new(shared).await;
    let (_, b) = displaced(&world).await;
    keep_failing(&world, Kind::Media, Effect::Fail(Failure::Refused));
    let start = world.clock.now();
    world.run().await;
    assert!(world.clock.now() - start >= 11 * MINUTE, "three attempts");
    assert_eq!(world.fake.calls(Kind::Media), 18, "each with five retries");
    assert_eq!(world.gaps_of(&b).await, ["G4 download denied or failed"]);
    assert!(world.fake.is_pinned(&world.drive_file, &b));
    assert_eq!(world.fake.pin_requests(&b), 1, "one pin for every attempt");
    went_on_without(&world, &b).await;
});

// Somebody brings an old text back in Drive, and the next save displaces it. An upload carried that
// text once, but retention has taken its bytes from the log since.
both!(bytes_that_retention_took_are_fetched_again, |shared| {
    let world = World::new(shared).await;
    let old = world.push(B).await;
    let base = world.push("synthetic-Y").await;
    world.after_the_watch().await;
    let expired = world.base.aged().await.expire().await.unwrap();
    assert!(expired.revisions.contains(&old), "{expired:?}");
    world.edit_when(Kind::Final, Side::Before, B);
    world.push(U).await;
    world.fake.clear_hook();
    // The newer of the two that have it.
    let ids = world.fake.revisions_of(&world.drive_file);
    let has_b = |id: &&String| world.fake.bytes_of(&world.drive_file, id) == pdf(B);
    let b = ids.iter().rev().find(has_b).unwrap();
    let capture = world.capture_of(b).await;
    assert_eq!(world.bytes(capture.revision).await, pdf(B));
    assert_eq!(world.parents_of(capture.revision).await, [base]);
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert!(status.owed.is_empty(), "{status:?}");
});

// Seed 1906 of the interleaved simulation on 29 December 2026. The last failure ends the interval,
// and with it the only thing that named B. C came by a head read alone, so its time doesn't show
// that B is older.
both!(
    a_lost_version_blocks_under_its_own_name_after_the_interval,
    |shared| {
        let world = World::new(shared).await;
        let (_, b) = displaced(&world).await;
        let c = world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.fake.hide(&c);
        keep_failing(&world, Kind::Media, Effect::Fail(Failure::Refused));
        world.sync().await;
        assert_eq!(world.gaps_of(&b).await, ["G4 download denied or failed"]);
        assert_eq!(world.owed().await, ["revision"]);
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        let doubt = "Drive lists a revision";
        assert!(status.reasons[0].starts_with(doubt), "{status:?}");
        world.check().await;
        world.push("synthetic-U2").await;
        let sent = world.fake.aulora_writes(&world.drive_file).len();
        assert_eq!(sent, 1, "U alone, and nothing over B");
    }
);

async fn unverified(shared: bool, effect: Effect) {
    let world = World::new(shared).await;
    let (_, b) = displaced(&world).await;
    keep_failing(&world, Kind::Media, effect);
    world.run().await;
    assert_eq!(world.gaps_of(&b).await, ["G6 byte verification failed"]);
    let log = "SELECT count(*) FROM file_revisions v JOIN drive_links l USING (file_id)
               WHERE l.id=$1 AND v.save_id LIKE 'capture:%'";
    assert_eq!(world.count(log).await, 0, "no unverified byte is published");
    went_on_without(&world, &b).await;
}

both!(f6_other_bytes_of_the_same_length_are_g6, |shared| {
    unverified(shared, Effect::Garble).await;
});

both!(f6_fewer_bytes_are_g6, |shared| {
    unverified(shared, Effect::Truncate).await;
});

// Fact D: an old copy may refuse, or serve what it had before.
both!(an_old_copy_costs_a_retry_and_no_gap, |shared| {
    let world = World::new(shared).await;
    let (p, b) = displaced(&world).await;
    world.fake.fault(Kind::Media, 0, Effect::Garble);
    world
        .fake
        .fault(Kind::Media, 0, Effect::Fail(Failure::Refused));
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.calls(Kind::Media), 3);
    world.check().await;
});

both!(f7_a_missing_boundary_keeps_what_was_captured, |shared| {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    let base = world.fake.head_of(&world.drive_file);
    let file = world.drive_file.clone();
    world
        .fake
        .set_hook(move |fake, kind, side| match (kind, side) {
            (Kind::Final, Side::Before) => drop(fake.edit(&file, &pdf(B))),
            (Kind::Final, Side::After) => fake.hide(&base),
            _ => {}
        });
    world.push(U).await;
    world.fake.clear_hook();
    world.recovered(&world.revision_of(B), p, &[OMISSION]).await;
    assert!(world.gaps().await.contains(&"G7 missing boundary".into()));
    assert_eq!(world.status().await.state, LinkState::Active);
    world.check().await;
});

// Each step of the inspection and the capture, and death there.
both!(
    death_in_an_inspection_repeats_nothing_that_lasts,
    |shared| {
        let base = Base::new().await;
        let steps = [
            "begin the inspection",
            "record the inspection",
            "journal the pin",
            "call pin",
            "answer pin",
            "record the pin",
            "claim the capture",
            "answer download revision",
            "capture",
            "captured",
            "finish the capture",
        ];
        for (nth, step) in steps.into_iter().enumerate() {
            base.retire_all().await;
            let shape = Shape {
                shared,
                seed: 1 + nth as u64,
                ..Shape::default()
            };
            let mut world = World::shaped(base.clone(), shape).await;
            let (p, b) = displaced(&world).await;
            assert!(world.die_at(step, 0).await, "never at {step}");
            world.run().await;
            world.recovered(&b, p, &[OMISSION]).await;
            assert_eq!(world.fake.pin_requests(&b), 1, "after death at {step}");
            assert_eq!(world.status().await.captures.len(), 1);
            assert_eq!(world.status().await.state, LinkState::Active);
            world.check().await;
        }
    }
);

// The first worker stands with the bytes in hand until its lease is over.
both!(two_workers_capture_a_revision_once, |shared| {
    let world = World::new(shared).await;
    let (p, b) = displaced(&world).await;
    let (first, held) = world.held("answer download revision", 0).await;
    let slow = async {
        loop {
            first.schedule().await.unwrap();
            if first.run_next("worker-a").await.unwrap().is_none() {
                let due = first.next_due().await.unwrap();
                let captured = !world.status().await.captures.is_empty();
                let Some(at) = due.filter(|_| !captured) else {
                    return;
                };
                let now = &world.clock.0;
                now.fetch_max(at, std::sync::atomic::Ordering::SeqCst);
            }
        }
    };
    let other = async {
        held.reached().await;
        world.clock.advance(400_000);
        world.run().await;
        world.recovered(&b, p, &[OMISSION]).await;
        held.release();
    };
    tokio::join!(slow, other);
    assert_eq!(world.fake.calls(Kind::Media), 2);
    let open = world.base.files.conflicts(&world.mira, &world.file).await;
    assert_eq!(open.unwrap().len(), 1);
    world.recovered(&b, p, &[OMISSION]).await;
    world.check().await;
});

// The first worker stands between its intent and its request.
both!(two_workers_on_one_inspection_share_the_journal, |shared| {
    let world = World::new(shared).await;
    world.fake.state().one_worker = false;
    let (p, b) = displaced(&world).await;
    // The listing that ends the interval's own inspection.
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    world.clock.advance(MINUTE);
    world.engine.schedule().await.unwrap();
    let (first, held) = world.held("call pin", 0).await;
    let slow = async { first.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        world.clock.advance(200_000);
        world.run().await;
        held.release();
    };
    tokio::join!(slow, other);
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 1);
    let pin = Some(("unattributed".into(), Some("acked-unproven".into())));
    assert_eq!(world.pin_of(&b).await, pin);
    world.check().await;
});

// Evidence is judged as the bytes commit, not as they were asked for: a late
// Changes entry shows B as head between P and U.
both!(evidence_that_comes_during_the_download_counts, |shared| {
    let world = World::new(shared).await;
    let (p, b) = displaced(&world).await;
    let past = world.fake.state().files[&world.drive_file].past.clone();
    let version = past.iter().find(|(id, _)| *id == b).unwrap().1;
    let (worker, held) = world.held("capture", 0).await;
    let capture = async {
        for _ in 0..20 {
            worker.schedule().await.unwrap();
            if worker.run_next("worker-a").await.unwrap().is_none() {
                world.clock.advance(MINUTE);
            }
        }
    };
    let drain = async {
        held.reached().await;
        world.fake.report(&world.drive_file, &b, version);
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap();
        held.release();
    };
    tokio::join!(capture, drain);
    world.recovered(&b, p, &[]).await;
    world.check().await;
});

// A pull goes on while the bytes of an older revision are on their way.
both!(a_slow_download_holds_up_no_pull, |shared| {
    let world = World::new(shared).await;
    let (p, b) = displaced(&world).await;
    let (worker, held) = world.held("call download revision", 0).await;
    let capture = async {
        for _ in 0..20 {
            worker.schedule().await.unwrap();
            if worker.run_next("worker-a").await.unwrap().is_none() {
                world.clock.advance(MINUTE);
            }
        }
    };
    let pull = async {
        held.reached().await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.engine.poll().await.unwrap();
        for _ in 0..2 {
            world.engine.run_next("worker-b").await.unwrap().unwrap();
        }
        assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
        held.release();
    };
    tokio::join!(capture, pull);
    world.recovered(&b, p, &[OMISSION]).await;
    world.check().await;
});

both!(a_disconnected_grant_pins_and_fetches_nothing, |shared| {
    let world = World::new(shared).await;
    displaced(&world).await;
    sqlx::query("UPDATE drive_grants SET revoked=true")
        .execute(&world.base.pool)
        .await
        .unwrap();
    let calls = world.fake.state().calls.clone();
    world.clock.advance(2 * DAY);
    world.run().await;
    assert_eq!(world.fake.state().calls, calls, "its credential was used");
    assert_eq!(world.owed().await, ["interval"], "still owed by name");
});

both!(
    a_changed_audience_holds_a_capture_until_it_is_approved,
    |shared| {
        let world = World::new(shared).await;
        let (p, b) = displaced(&world).await;
        sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,'vera',false)")
            .bind(&world.file)
            .execute(&world.base.pool)
            .await
            .unwrap();
        world.run().await;
        assert_eq!(world.fake.calls(Kind::Pin), 0);
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Stopped);
        let (engine, reviewed) = (&world.engine, status.audience.unwrap());
        let approved = engine.approve_audience(&world.mira, &world.link, &reviewed);
        approved.await.unwrap();
        world.run().await;
        world.recovered(&b, p, &[OMISSION]).await;
        assert_eq!(world.status().await.state, LinkState::Active);
        world.check().await;
    }
);

// Never a pin for what a pull is about to bring: it was only listed, and Drive
// is slow to show it as its head.
both!(
    a_head_that_is_slow_to_show_is_pulled_and_not_pinned,
    |shared| {
        let world = World::single(shared).await;
        world.fake.state().changes_lag_ms = 30 * MINUTE;
        let file = world.drive_file.clone();
        world.when(Kind::List, Side::Before, move |fake| {
            fake.edit(&file, &pdf(B));
            for _ in 0..4 {
                fake.fault(Kind::Head, 0, Effect::Stale(1));
            }
        });
        world.push(U).await;
        let b = world.revision_of(B);
        let imported = "SELECT remote_revision_id FROM drive_imports WHERE link_id=$1";
        assert!(world.texts(imported).await.contains(&b));
        assert_eq!(world.fake.calls(Kind::Pin), 0);
        world.check().await;
    }
);

/// Pushes that may have written, whatever became of them.
const OPEN: &str = "SELECT count(*) FROM drive_pushes WHERE link_id=$1 AND may_have_written";

// Scope 8: only the worker that recorded the chunk could have sent it.
both!(a_chunk_recorded_and_not_sent_leaves_no_window, |shared| {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (worker, held) = world.held("record a payload send", 0).await;
    let push = async { worker.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        // R24's window passes, and Drive's head moves.
        world.clock.advance(3_000);
        world.fake.edit(&world.drive_file, &pdf(B));
        held.release();
    };
    tokio::join!(push, other);
    assert_eq!(world.fake.calls(Kind::Final), 0);
    assert_eq!(world.count(OPEN).await, 0);
    world.run().await;
    world.check().await;
});

// Scope 8: whether the grant may be used is asked before the pre-check drains.
both!(
    a_disconnected_grant_reads_no_changes_at_the_pre_check,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (worker, held) = world.held("answer list revisions", 0).await;
        let push = async { worker.run_next("worker-a").await.unwrap() };
        let other = async {
            held.reached().await;
            sqlx::query("UPDATE drive_grants SET revoked=true")
                .execute(&world.base.pool)
                .await
                .unwrap();
            let drained = world.fake.calls(Kind::Changes);
            held.release();
            drained
        };
        let (_, drained) = tokio::join!(push, other);
        assert_eq!(world.fake.calls(Kind::Changes), drained);
        assert_eq!(world.fake.calls(Kind::Final), 0);
    }
);

/// The revisions whose bytes an inspection or a branch keeps.
async fn held_for_gaps(world: &World) -> i64 {
    let held = "SELECT count(*) FROM file_holds h JOIN file_revisions v ON v.id=h.revision_id
                JOIN drive_links l USING (file_id) WHERE l.id=$1 AND h.reason='open_gap'";
    world.count(held).await
}

both!(p_and_u_are_kept_until_the_branch_is_resolved, |shared| {
    let world = World::new(shared).await;
    displaced(&world).await;
    assert_eq!(held_for_gaps(&world).await, 2);
    world.run().await;
    assert_eq!(held_for_gaps(&world).await, 2, "the branch is open");
    let files = &world.base.files;
    let open = files.conflicts(&world.mira, &world.file).await.unwrap();
    let keep = aulora_files::Resolve {
        file: world.file.clone(),
        save: "resolve".into(),
        epoch: world.mira.epoch,
        conflict: open[0].id,
        head: files.head(&world.mira, &world.file).await.unwrap().id,
        tip: open[0].tip,
        choice: aulora_files::Choice::Head,
    };
    files.resolve(&world.mira, keep, None).await.unwrap();
    world.run().await;
    assert_eq!(held_for_gaps(&world).await, 0);
});
