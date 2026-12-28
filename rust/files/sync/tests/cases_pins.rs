//! D17: Ex7 a–f, RT1–RT7 with RT5a–RT5e, F3 and F5. A pin is for good, so each
//! is asked for once, only with room, and never said to be Aulora's own.

mod common;

use aulora_drive_sync::LinkState;
use aulora_files::{Choice, Resolve};
use common::*;

const U: &str = "synthetic-U";
const B: &str = "synthetic-B";
const OMISSION: &str = "G7 baseline omission not excluded";
const UNPROVABLE: &str = "ineligible: ownership unprovable";

/// A push that displaced B, up to its commit. Nothing is inspected yet.
async fn displace(world: &World, u: &str, b: &'static str) -> String {
    world.edit_when(Kind::Final, Side::Before, b);
    world.save(&pdf(u)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    world.fake.clear_hook();
    let revision = world.revision_of(b);
    assert_eq!(world.owed().await, ["interval"]);
    revision
}

fn unattributed(reason: &str) -> Option<(String, Option<String>)> {
    Some(("unattributed".into(), Some(reason.into())))
}

/// A linked file with `pinned` revisions that others keep, and `loose` old ones
/// that nobody does.
async fn with_history(shared: bool, pinned: usize, loose: usize) -> (World, Vec<String>) {
    let shape = Shape {
        shared,
        chunk: 4096,
        ..Shape::default()
    };
    let ids = std::sync::Mutex::new(Vec::new());
    let world = World::prepared(Base::new().await, shape, |fake| {
        let mut state = fake.state();
        // The purge of fact C has a test of its own.
        (state.page_size, state.purge_at) = (1000, 1000);
        let file = state.files.keys().next().unwrap().clone();
        drop(state);
        let old = fake.fill_pins(&file, pinned + loose);
        let mut state = fake.state();
        let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
        for revision in revisions
            .iter_mut()
            .filter(|r| old[pinned..].contains(&r.id))
        {
            revision.pinned = false;
        }
        *ids.lock().unwrap() = old;
    })
    .await;
    assert!(world.owed().await.is_empty(), "it was there at linking");
    (world, ids.into_inner().unwrap())
}

/// Resolve the only open branch in favour of the other version, and push that.
async fn resolve(world: &World) {
    let files = &world.base.files;
    let open = files.conflicts(&world.mira, &world.file).await.unwrap();
    assert_eq!(open.len(), 1);
    let command = Resolve {
        file: world.file.clone(),
        save: format!("resolve-{}", open[0].id),
        epoch: world.mira.epoch,
        conflict: open[0].id,
        head: files.head(&world.mira, &world.file).await.unwrap().id,
        tip: open[0].tip,
        choice: Choice::Branch,
    };
    files.resolve(&world.mira, command, None).await.unwrap();
    world.run().await;
}

/// Cleanup, a restart and cleanup again: nothing is deleted, whatever is pinned
/// stays, and the audit says why.
async fn kept_for_good(world: &mut World, revision: &str) {
    let before = world.pin_of(revision).await;
    for _ in 0..2 {
        let freed = world.engine.clean_up(&world.drive_file).await.unwrap();
        assert_eq!(freed, 0);
        world.restart().await;
    }
    assert!(world.fake.state().deleted.is_empty());
    assert!(world.fake.is_pinned(&world.drive_file, revision));
    assert_eq!(world.pin_of(revision).await, before, "never promoted");
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT what FROM drive_pin_audit WHERE drive_file_id=$1 AND revision_id=$2",
    )
    .bind(&world.drive_file)
    .bind(revision)
    .fetch_all(&world.base.pool)
    .await
    .unwrap();
    assert_eq!(audit, [UNPROVABLE]);
}

/// The bytes are in the log, and the slot is taken for good.
async fn captured_and_kept(mut world: World, b: &str, p: i64, reason: &str) {
    world.recovered(b, p, &[OMISSION]).await;
    assert_eq!(world.pin_of(b).await, unattributed(reason));
    resolve(&world).await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert!(status.captures[0].resolved);
    assert_eq!(status.pins.pinned, 1);
    assert_eq!(status.pins.headroom, 179);
    assert_eq!(status.pins.kept, [(b.to_owned(), reason.to_owned())]);
    kept_for_good(&mut world, b).await;
    world.check().await;
}

both!(rt1_ex7a_an_acknowledged_pin_is_nobodys, |shared| {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    world.run().await;
    assert_eq!(world.fake.pin_requests(&b), 1);
    captured_and_kept(world, &b, p, "acked-unproven").await;
});

both!(rt2_ex7c_a_lost_acknowledgement_is_read_back, |shared| {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    let lost = Effect::Lose(Failure::Transport);
    world.fake.fault(Kind::Pin, 0, lost);
    world.run().await;
    assert_eq!(world.fake.pin_requests(&b), 1, "read before asking again");
    captured_and_kept(world, &b, p, "lost-ack").await;
});

both!(rt2_a_crash_after_the_request_asks_only_once, |shared| {
    let mut world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    assert!(world.die_at("answer pin", 0).await);
    assert_eq!(world.pin_of(&b).await, Some(("intended".into(), None)));
    world.run().await;
    assert_eq!(world.fake.pin_requests(&b), 1);
    captured_and_kept(world, &b, p, "lost-ack").await;
});

both!(
    a_crash_between_intent_and_request_asks_after_reading,
    |shared| {
        let mut world = World::new(shared).await;
        let p = world.status().await.revision;
        let b = displace(&world, U, B).await;
        assert!(world.die_at("call pin", 0).await);
        assert_eq!(world.fake.pin_requests(&b), 0);
        let reads = world.fake.calls(Kind::Revision);
        world.run().await;
        assert!(
            world.fake.calls(Kind::Revision) > reads,
            "the flag was read"
        );
        assert_eq!(world.fake.pin_requests(&b), 1);
        captured_and_kept(world, &b, p, "acked-unproven").await;
    }
);

both!(
    rt3_an_external_pin_that_wins_the_race_looks_the_same,
    |shared| {
        let world = World::new(shared).await;
        let p = world.status().await.revision;
        let b = displace(&world, U, B).await;
        let (file, id) = (world.drive_file.clone(), b.clone());
        world.when(Kind::Pin, Side::Before, move |fake| fake.pin(&file, &id));
        world.run().await;
        assert_eq!(world.fake.state().pins_of(&world.drive_file), 1, "one slot");
        captured_and_kept(world, &b, p, "acked-unproven").await;
    }
);

both!(an_error_before_the_flag_is_seen_is_noted, |shared| {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    let (file, id) = (world.drive_file.clone(), b.clone());
    world.when(Kind::Pin, Side::Before, move |fake| fake.pin(&file, &id));
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::Pin, 0, refused);
    world.run().await;
    captured_and_kept(world, &b, p, "error-then-true").await;
});

both!(rt4_ex7b_an_earlier_external_pin_is_reused, |shared| {
    let mut world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    world.fake.pin(&world.drive_file, &b);
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    assert_eq!(world.pin_of(&b).await, Some(("external".into(), None)));
    assert!(world.status().await.pins.kept.is_empty(), "not Aulora's");
    kept_for_good(&mut world, &b).await;
    world.check().await;
});

both!(rt5a_f5_the_last_slot_is_used_and_no_further, |shared| {
    let (world, _) = with_history(shared, 179, 0).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 180);
    let status = world.status().await;
    assert_eq!((status.pins.pinned, status.pins.headroom), (180, 0));
    let next = displace(&world, "synthetic-U2", "synthetic-B2").await;
    world.run().await;
    assert_eq!(world.gaps_of(&next).await, ["G5 pin-headroom"]);
    assert_eq!(world.fake.pin_requests(&next), 0);
    assert_eq!(world.pin_of(&next).await, None, "no intent either");
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "sync goes on from U");
    assert_eq!(status.captures.len(), 1);
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 180);
    world.check().await;
});

/// Two saves in Drive right after each other, long after the last one of Aulora's. Gives the
/// first, which was replaced before anybody read it. The next save from Aulora comes upon it.
async fn saved_twice(world: &World, nth: usize) -> String {
    world.clock.advance(20 * MINUTE);
    let first = format!("synthetic-first-{nth}");
    let first = world.fake.edit(&world.drive_file, &pdf(&first));
    world.clock.advance(5_000);
    let second = format!("synthetic-second-{nth}");
    world.fake.edit(&world.drive_file, &pdf(&second));
    world.sync().await;
    assert_eq!(
        world.head_bytes().await,
        pdf(&second),
        "the last one comes here"
    );
    world.clock.advance(20 * MINUTE);
    world.push(&format!("synthetic-ours-{nth}")).await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    first
}

both!(the_last_places_are_for_what_aulora_displaces, |shared| {
    let (world, _) = with_history(shared, 119, 0).await;
    world.push(U).await;
    let kept = saved_twice(&world, 0).await;
    assert!(world.fake.is_pinned(&world.drive_file, &kept));
    let told = || {
        let told = world.base.inboxes.of("mira", "access").concat();
        let of = |line: &&String| line.contains("only in Google Drive's own history");
        told.iter().filter(of).count()
    };
    assert_eq!(told(), 0);
    for nth in 1..3 {
        let left = saved_twice(&world, nth).await;
        assert_eq!(world.gaps_of(&left).await, ["G5 pin-reserve"]);
        assert_eq!(world.fake.pin_requests(&left), 0);
        assert_eq!(told(), 1, "once for the file");
    }
    let lines = world.base.inboxes.of("mira", "push").concat();
    assert!(
        !lines.iter().any(|line| line.contains("pin-reserve")),
        "{lines:?}"
    );
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    let left = status.gaps.iter().filter(|gap| gap.detail == "pin-reserve");
    assert!(left.clone().count() == 2 && left.clone().all(|gap| gap.reviewed));
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 120);

    // What a save of Aulora's goes over still gets its place.
    let p = world.status().await.revision;
    let b = displace(&world, "synthetic-U2", B).await;
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 121);
    world.check().await;
});

both!(rt5b_a_pin_beside_aulora_may_pass_the_headroom, |shared| {
    let (world, old) = with_history(shared, 179, 1).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    let (file, other) = (world.drive_file.clone(), old[179].clone());
    world.when(Kind::Pin, Side::Before, move |fake| fake.pin(&file, &other));
    world.run().await;
    world.fake.clear_hook();
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.state().pins_of(&world.drive_file), 181);
    let next = displace(&world, "synthetic-U2", "synthetic-B2").await;
    world.run().await;
    assert_eq!(world.gaps_of(&next).await, ["G5 pin-headroom"]);
    world.check().await;
});

/// What a gap says it counted before and after the refusal.
async fn counts(world: &World, revision: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (evidence::json->'seen'->>'pinned_at_least_before')::bigint,
           (evidence::json->'seen'->>'pinned_at_least_after')::bigint
         FROM drive_gaps WHERE link_id=$1 AND revision_id=$2",
    )
    .bind(&world.link)
    .bind(revision)
    .fetch_one(&world.base.pool)
    .await
    .unwrap()
}

both!(rt5c_a_refusal_at_drives_limit_is_the_limit, |shared| {
    let (world, old) = with_history(shared, 179, 21).await;
    let b = displace(&world, U, B).await;
    let (file, late) = (world.drive_file.clone(), old[179..].to_vec());
    world.when(Kind::Pin, Side::Before, move |fake| {
        for id in &late {
            fake.pin(&file, id);
        }
    });
    world.run().await;
    assert_eq!(world.gaps_of(&b).await, ["G5 pin-limit"]);
    assert_eq!(counts(&world, &b).await, (179, 200));
    assert_eq!(world.fake.pin_requests(&b), 1);
    let state = world.status().await.state;
    assert_eq!(
        (state, world.fake.state().deleted.len()),
        (LinkState::Active, 0)
    );
    world.check().await;
});

both!(rt5d_ex7e_a_pinned_revision_needs_no_slot, |shared| {
    let (world, _) = with_history(shared, 180, 0).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    world.fake.pin(&world.drive_file, &b);
    world.run().await;
    world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    assert_eq!(world.pin_of(&b).await, Some(("external".into(), None)));
    world.check().await;
});

both!(
    rt5e_ex7f_a_refusal_that_the_count_does_not_explain,
    |shared| {
        let (world, old) = with_history(shared, 200, 0).await;
        let b = displace(&world, U, B).await;
        for id in &old[179..] {
            world.fake.hide(id);
        }
        let shown = old[179..195].to_vec();
        world.when(Kind::Pin, Side::Before, move |fake| {
            fake.state().hidden.retain(|id| !shown.contains(id));
        });
        world.run().await;
        assert_eq!(world.gaps_of(&b).await, ["G3 pin denied or failed"]);
        assert_eq!(counts(&world, &b).await, (179, 195));
        assert_eq!(world.status().await.state, LinkState::Active);
        world.check().await;
    }
);

both!(f3_a_refused_pin_is_g3_and_nobodys, |shared| {
    let world = World::new(shared).await;
    let b = displace(&world, U, B).await;
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::Pin, 0, refused);
    world.run().await;
    assert_eq!(world.gaps_of(&b).await, ["G3 pin denied or failed"]);
    assert_eq!(world.fake.pin_requests(&b), 1, "a refusal is not repeated");
    assert_eq!(world.pin_of(&b).await, Some(("intended".into(), None)));
    let next = world.push("synthetic-U2").await;
    assert_eq!(world.status().await.revision, next, "pushes go on");
    // An editor may ask again. The gap stays.
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.status().await.captures.len(), 1);
    assert!(
        world
            .gaps_of(&b)
            .await
            .contains(&"G3 pin denied or failed".into())
    );
    world.check().await;
});

both!(rt6_a_new_link_to_the_file_finds_the_same_pins, |shared| {
    let world = World::new(shared).await;
    let b = displace(&world, U, B).await;
    world.run().await;
    let before = world.status().await.pins;
    let pick = aulora_drive_sync::Pick {
        grant: world.grant.clone(),
        drive_file: world.drive_file.clone(),
        file: format!("{:032x}", 0xabc),
        access: vec![aulora_files::Member {
            member: "mira".into(),
            editor: true,
        }],
    };
    let link = world.engine.pick(&world.mira, pick).await.unwrap();
    assert_ne!(link, world.link);
    let after = world.engine.status(&world.mira, &link).await.unwrap().pins;
    assert_eq!(after.kept, before.kept);
    assert_eq!((after.pinned, after.headroom), (1, 179));
    assert_eq!(world.pin_of(&b).await, unattributed("acked-unproven"));
});

both!(rt7_injected_proof_is_the_only_thing_missing, |shared| {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    let b = displace(&world, U, B).await;
    world.run().await;
    let capture = world.recovered(&b, p, &[OMISSION]).await;
    let (engine, file) = (&world.engine, &world.drive_file);
    engine.inject_ownership(file, &b).await.unwrap();
    assert_eq!(engine.clean_up(file).await.unwrap(), 0, "not resolved yet");
    resolve(&world).await;
    // Killed after Drive has done it and before that is written down.
    let (worker, held) = world.held("answer delete revision", 0).await;
    tokio::select! {
        biased;
        () = held.reached() => {}
        _ = worker.clean_up(file) => panic!("it was to stop there"),
    }
    drop(worker);
    assert_eq!(world.engine.clean_up(file).await.unwrap(), 1);
    assert_eq!(world.engine.clean_up(file).await.unwrap(), 0, "freed once");
    let deleted = world.fake.state().deleted.clone();
    assert_eq!(deleted, std::slice::from_ref(&b), "only that revision");
    assert_eq!(world.bytes(capture.revision).await, pdf(B));
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    let pins = world.status().await.pins;
    assert_eq!((pins.pinned, pins.headroom), (0, 180));
});

// Fixture (f): the warning comes with the hundredth unpinned revision.
both!(
    f_the_hundredth_unpinned_revision_warns_of_a_purge,
    |shared| {
        let (world, _) = with_history(shared, 3, 98).await;
        let pins = world.status().await.pins;
        assert_eq!((pins.listed, pins.unpinned), (102, 99));
        assert_eq!((pins.pinned, pins.headroom), (3, 177));
        assert!(!pins.early_purge);
        world.push(U).await;
        let pins = world.status().await.pins;
        assert_eq!(pins.unpinned, 100);
        assert!(pins.early_purge, "{pins:?}");
    }
);

// Whoever is about to link a file is told the same numbers, and looking costs no pin.
both!(the_history_is_counted_before_a_link, |shared| {
    let (world, _) = with_history(shared, 3, 98).await;
    let linked = world.status().await.pins;
    // In several pages, as Drive may answer.
    world.fake.state().page_size = 40;
    let file = world.drive_file.clone();
    let before = world.engine.depth(GRANT, &file).await.unwrap();
    assert_eq!(
        (before.listed, before.pinned, before.unpinned),
        (linked.listed, linked.pinned, linked.unpinned)
    );
    assert_eq!((before.headroom, before.early_purge), (177, false));
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    // A grant that never picked the file learns nothing of it.
    world.fake.share("grant-theo", "syn-nothing-yet");
    assert!(world.engine.depth("grant-theo", &file).await.is_err());
});

// With no stable listing there is no count, and with no count no pin.
both!(a_pin_is_never_asked_for_without_a_count, |shared| {
    let world = World::new(shared).await;
    let b = displace(&world, U, B).await;
    let file = world.drive_file.clone();
    world.fake.set_hook(move |fake, kind, side| {
        if (kind, side) == (Kind::List, Side::Before) {
            fake.touch(&file);
        }
    });
    world.run().await;
    assert_eq!(world.fake.calls(Kind::Pin), 0);
    assert_eq!(world.gaps_of(&b).await, ["G3 pin state unreadable"]);
    world.check().await;
});
