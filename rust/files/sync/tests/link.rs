//! Linking, pulling, classification, access and budgets.

mod common;

use aulora_drive_sync::{Error, LinkState, Pick};
use aulora_files::Member;
use common::*;

const U: &str = "synthetic-U";

async fn imports(world: &World) -> i64 {
    world
        .count("SELECT count(*) FROM drive_imports WHERE link_id=$1")
        .await
}

fn again(world: &World, file: &str) -> Pick {
    Pick {
        grant: world.grant.clone(),
        drive_file: world.drive_file.clone(),
        file: file.into(),
        access: vec![Member {
            member: "mira".into(),
            editor: true,
        }],
    }
}

async fn stopped(world: &World, why: &str) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped, "{status:?}");
    assert!(status.reasons.iter().any(|r| r.contains(why)), "{status:?}");
}

both!(
    linking_imports_the_verified_original_as_revision_one,
    |shared| {
        let world = World::new(shared).await;
        let history = world
            .base
            .files
            .history(&world.mira, &world.file, 0)
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
        let held = "SELECT count(*) FROM file_holds WHERE holder=$1 AND reason='common_base'";
        assert_eq!(world.count(held).await, 1);
        // Its history is in the ledger before the pair's head read (R12).
        world.check().await;
    }
);

both!(two_grants_of_one_pair_share_one_authority, |shared| {
    let world = World::new(shared).await;
    let theo = world.base.actor("theo").await;
    world.fake.share("grant-theo", &world.drive_file);
    let grant = world.engine.add_grant(&theo, "grant-theo").await.unwrap();
    let pick = Pick {
        grant,
        ..again(&world, &world.file)
    };
    assert_eq!(world.engine.pick(&theo, pick).await.unwrap(), world.link);
    // A replayed pick links nothing twice either.
    let replay = again(&world, &world.file);
    assert_eq!(
        world.engine.pick(&world.mira, replay).await.unwrap(),
        world.link
    );
    let links = "SELECT count(*) FROM drive_links WHERE file_id=
                 (SELECT file_id FROM drive_links WHERE id=$1)";
    assert_eq!(world.count(links).await, 1);
    let writer = "SELECT g.reference FROM drive_links l JOIN drive_grants g ON g.id=l.grant_id
                  WHERE l.id=$1";
    assert_eq!(world.texts(writer).await, [GRANT]);
    world.push(U).await;
    world.check().await;
});

both!(a_grant_reaches_only_what_it_picked, |shared| {
    let world = World::new(shared).await;
    let theo = world.base.actor("theo").await;
    let grant = world.engine.add_grant(&theo, "grant-theo").await.unwrap();
    world.fake.share("grant-theo", "syn-nothing-yet");
    let pick = Pick {
        grant,
        ..again(&world, &"0".repeat(32))
    };
    assert!(world.engine.pick(&theo, pick).await.is_err());
});

both!(a_history_without_an_end_is_not_read_for_ever, |shared| {
    let world = World::new(shared).await;
    {
        // Drive deletes old versions at 100 of them. This one keeps more, one on each page.
        let mut state = world.fake.state();
        (state.page_size, state.purge_at) = (1, 1000);
    }
    let edit = |at: usize| {
        let bytes = pdf(&format!("synthetic-{at}"));
        world.fake.edit(&world.drive_file, &bytes);
    };
    // With the one from the beginning.
    (0..99).for_each(edit);
    let before = world.fake.calls(Kind::List);
    let pick = again(&world, &"0".repeat(32));
    world.engine.pick(&world.mira, pick).await.unwrap();
    assert_eq!(world.fake.calls(Kind::List) - before, 100, "all of it");

    edit(99);
    let before = world.fake.calls(Kind::List);
    let pick = again(&world, &"1".repeat(32));
    let refused = world.engine.pick(&world.mira, pick).await.unwrap_err();
    assert!(
        matches!(refused, Error::Invalid(why) if why.contains("too long")),
        "{refused:?}"
    );
    assert_eq!(world.fake.calls(Kind::List) - before, 100);
});

both!(another_members_grant_cannot_be_borrowed, |shared| {
    let world = World::new(shared).await;
    let theo = world.base.actor("theo").await;
    let pick = again(&world, &"0".repeat(32));
    assert!(world.engine.pick(&theo, pick).await.is_err());
});

both!(a_head_that_moves_during_download_is_read_again, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.edit_when(Kind::Download, Side::Before, "synthetic-C");
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
    assert_eq!(imports(&world).await, 2, "nothing misattributed to B");
    world.check().await;
});

both!(a_head_that_never_holds_still_pauses_the_pull, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    let file = world.drive_file.clone();
    let n = std::sync::atomic::AtomicU32::new(0);
    world.fake.set_hook(move |fake, kind, side| {
        if (kind, side) == (Kind::Download, Side::After) {
            let n = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            fake.edit(&file, &pdf(&format!("synthetic-{n}")));
        }
    });
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.notices, ["the Drive file kept changing"]);
    assert_eq!(imports(&world).await, 1);
    world.check().await;
});

both!(a_torn_download_is_never_imported, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    // The bytes are replaced between the two head reads, unseen by them.
    let file = world.drive_file.clone();
    world.fake.set_hook(move |fake, kind, side| {
        if kind == Kind::Download {
            let mut state = fake.state();
            let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
            let last = revisions.last_mut().unwrap();
            last.bytes = match side {
                Side::Before => pdf("synthetic-torn"),
                Side::After => pdf("synthetic-B"),
            };
        }
    });
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
});

both!(independent_changes_keep_both_and_push_nothing, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    let queued = world.save(&pdf(U)).await;
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
    assert_eq!(world.owed().await, ["delivery"]);
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-B"));
    assert_eq!(world.head_bytes().await, pdf(U), "the save stays head");
    let conflicts = world
        .base
        .files
        .conflicts(&world.mira, &world.file)
        .await
        .unwrap();
    assert_eq!(world.bytes(conflicts[0].tip).await, pdf("synthetic-B"));
    assert_ne!(world.status().await.revision, queued, "the pair is frozen");
    world.check().await;
});

both!(
    the_same_bytes_on_both_sides_converge_without_an_import,
    |shared| {
        let world = World::new(shared).await;
        world.fake.edit(&world.drive_file, &pdf(U));
        let queued = world.save(&pdf(U)).await;
        world.sync().await;
        assert_eq!(world.status().await.revision, queued);
        let history = world
            .base
            .files
            .history(&world.mira, &world.file, 0)
            .await
            .unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(world.fake.calls(Kind::StartUpload), 0);
        world.check().await;
    }
);

both!(an_import_never_goes_back_to_drive, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.sync().await;
    world.sync().await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
    assert_eq!(imports(&world).await, 2);
});

both!(a_head_that_goes_back_stops_the_link, |shared| {
    let world = World::new(shared).await;
    let b = world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.sync().await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
    world.sync().await;
    let file = world.drive_file.clone();
    let head = world.fake.head_of(&file);
    {
        let mut state = world.fake.state();
        let entry = state.files.get_mut(&file).unwrap();
        entry.revisions.retain(|r| r.id != head);
        entry.version += 1;
    }
    assert_eq!(world.fake.head_of(&file), b);
    world.clock.advance(61 * MINUTE);
    world.run().await;
    stopped(&world, "went back").await;
});

both!(content_the_log_refuses_stops_the_link, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, b"not a PDF at all");
    world.sync().await;
    stopped(&world, "refused").await;
});

both!(a_removed_file_stops_the_link_and_keeps_history, |shared| {
    let world = World::new(shared).await;
    world.fake.remove(&world.drive_file);
    world.sync().await;
    stopped(&world, "gone or no longer shared").await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
});

both!(a_trashed_file_stops_the_link, |shared| {
    let world = World::new(shared).await;
    world.fake.trash(&world.drive_file);
    world.sync().await;
    stopped(&world, "trash").await;
});

both!(a_file_drive_will_not_change_is_not_pushed, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.fake.state().files.get_mut(&file).unwrap().can_modify = false;
    world.push(U).await;
    stopped(&world, "does not allow changes").await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
});

both!(a_push_draws_three_retries_before_the_commit, |shared| {
    let world = World::new(shared).await;
    for _ in 0..9 {
        world
            .fake
            .fault(Kind::StartUpload, 0, Effect::Fail(Failure::Server));
    }
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 4);
    let status = world.status().await;
    assert!(!status.notices.is_empty(), "{status:?}");
    // The pause holds until someone asks again or a newer save arrives.
    world.run().await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 4);
    world.check().await;
});

both!(a_pull_draws_five_retries, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    for _ in 0..9 {
        world
            .fake
            .fault(Kind::Download, 0, Effect::Fail(Failure::RateLimited));
    }
    let waited = world.clock.now();
    world.sync().await;
    assert_eq!(
        world.fake.calls(Kind::Download),
        1 + 6,
        "linking, then one and five retries"
    );
    assert!(world.clock.now() > waited, "backed off");
    assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
    world.check().await;
});

/// A save that is queued while no worker comes, such as with the server off.
async fn queued(world: &World, text: &str) {
    world.save(&pdf(text)).await;
    world.engine.schedule().await.unwrap();
}

both!(
    a_push_that_waited_for_its_turn_says_so_and_is_sent,
    |shared| {
        let world = World::single(shared).await;
        let since = world.clock.now();
        queued(&world, U).await;
        world.clock.advance(9 * MINUTE);
        assert_eq!(world.status().await.waiting_since, None);
        world.clock.advance(6 * MINUTE);
        assert_eq!(world.status().await.waiting_since, Some(since));
        // The ten minutes begin now.
        world.run().await;
        let status = world.status().await;
        assert_eq!(
            (status.state, status.waiting_since),
            (LinkState::Active, None)
        );
        assert!(status.notices.is_empty(), "{status:?}");
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
        assert_eq!(world.fake.calls(Kind::Final), 1);
        world.check().await;
    }
);

both!(what_changed_during_the_wait_stops_the_push, |shared| {
    let changes = [
        (
            "INSERT INTO file_grants(file_id,member,editor) SELECT id,'vera',false FROM files",
            "audience",
        ),
        (
            "UPDATE file_grants SET revoked_at=now() WHERE member='mira'",
            "no longer edit",
        ),
        ("UPDATE drive_grants SET revoked=true", "disconnected"),
    ];
    for (change, why) in changes {
        let world = World::single(shared).await;
        queued(&world, U).await;
        world.clock.advance(15 * MINUTE);
        let pool = &world.base.pool;
        sqlx::query(change).execute(pool).await.unwrap();
        world.run().await;
        let reasons = "SELECT reason FROM drive_halts WHERE link_id=$1 AND closed_at IS NULL";
        let reasons = world.texts(reasons).await;
        assert!(reasons.iter().any(|r| r.contains(why)), "{reasons:?}");
        assert_eq!(world.fake.calls(Kind::StartUpload), 0, "{why}");
    }
});

both!(an_edit_in_drive_during_the_wait_is_a_conflict, |shared| {
    let world = World::single(shared).await;
    queued(&world, U).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.clock.advance(15 * MINUTE);
    world.run().await;
    let status = world.status().await;
    assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-B"));
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert_eq!(world.head_bytes().await, pdf(U));
    world.check().await;
});

both!(of_saves_that_waited_only_the_newest_is_sent, |shared| {
    let world = World::single(shared).await;
    for text in ["synthetic-1", "synthetic-2", U] {
        queued(&world, text).await;
        world.clock.advance(5 * MINUTE);
    }
    world.run().await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    let files = &world.base.files;
    let history = files.history(&world.mira, &world.file, 0).await.unwrap();
    assert_eq!(history.len(), 4, "the log has each of them");
    world.check().await;
});

both!(a_push_goes_on_after_a_death_and_a_long_outage, |shared| {
    let mut world = World::single(shared).await;
    world.save(&pdf(U)).await;
    assert!(world.die_at("answer start upload", 0).await);
    world.clock.advance(15 * MINUTE);
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    world.check().await;
});

both!(a_failed_earlier_chunk_ends_that_session_only, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Chunk, 0, Effect::Fail(Failure::Transport));
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    assert_eq!(world.session_states().await, ["outstanding"]);
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.session_states().await, ["inert", "reconciled"]);
    world.check().await;
});

/// Delay the engine between a journalled send and the send itself.
async fn slow_scheduler(world: &mut World, times: usize) {
    let clock = world.clock.clone();
    let left = std::sync::atomic::AtomicUsize::new(times);
    let marked = std::sync::atomic::AtomicBool::new(false);
    let probe: aulora_files::Probe = std::sync::Arc::new(move |here| {
        use std::sync::atomic::Ordering::SeqCst;
        if here == "recorded the pre-check" {
            marked.store(true, SeqCst);
        }
        if here == "record a payload send"
            && marked.swap(false, SeqCst)
            && left
                .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
                .is_ok()
        {
            clock.advance(3_000);
        }
        Box::pin(async {})
    });
    let engine = world.base.engine(world, world.shape).await;
    world.engine = engine.with_probe(probe);
}

both!(r24_a_late_send_checks_again_first, |shared| {
    let mut world = World::single(shared).await;
    slow_scheduler(&mut world, 1).await;
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 1);
    let checks = "SELECT count(*) FROM drive_windows w JOIN drive_pushes p USING (operation)
                  WHERE p.link_id=$1";
    assert_eq!(world.count(checks).await, 2);
    world.check().await;
});

both!(r24_a_window_that_keeps_passing_sends_nothing, |shared| {
    let mut world = World::single(shared).await;
    slow_scheduler(&mut world, 9).await;
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    assert!(
        world
            .status()
            .await
            .notices
            .iter()
            .any(|n| n.contains("window"))
    );
});

both!(
    r13_reads_are_skipped_while_drive_asks_to_slow_down,
    |shared| {
        let world = World::single(shared).await;
        world.fake.state().final_latency_ms = 6_000;
        world
            .fake
            .fault(Kind::StartUpload, 0, Effect::Fail(Failure::RateLimited));
        world.push(U).await;
        let seen =
            "SELECT count(*) FROM drive_observations WHERE link_id=$1 AND source='in_window'";
        assert_eq!(world.count(seen).await, 0);
        let drawn = "SELECT max(retries+post_retries) FROM drive_jobs WHERE link_id=$1";
        let drawn: i32 = sqlx::query_scalar(drawn)
            .bind(&world.link)
            .fetch_one(&world.base.pool)
            .await
            .unwrap();
        assert_eq!(drawn, 1, "only the start was retried");
    }
);

both!(a_file_over_the_logs_limit_is_never_downloaded, |shared| {
    let world = World::new(shared).await;
    let mut large = pdf("synthetic-large");
    large.resize(100 * 1024 * 1024 + 1, b' ');
    let before = world.fake.calls(Kind::Download);
    world.fake.edit(&world.drive_file, &large);
    world.sync().await;
    stopped(&world, "too large").await;
    assert_eq!(world.fake.calls(Kind::Download), before);
});

both!(a_picked_file_can_be_copied_without_a_link, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    let seen = world.engine.look(GRANT, &file).await.unwrap();
    assert_eq!(seen.name, format!("{file}.pdf"));
    assert_eq!(seen.drive_id.is_some(), shared);
    let (meta, bytes) = world.engine.fetch(GRANT, &file).await.unwrap();
    assert_eq!((meta.name, bytes), (seen.name, pdf("synthetic-P")));
    // Somebody else's grant doesn't reach it.
    world.fake.share("grant-theo", "syn-nothing-yet");
    assert!(world.engine.look("grant-theo", &file).await.is_err());
    assert!(world.engine.fetch("grant-theo", &file).await.is_err());
    // It changes while it is read, and is read again.
    world.edit_when(Kind::Download, Side::After, "synthetic-Q");
    let (_, bytes) = world.engine.fetch(GRANT, &file).await.unwrap();
    assert_eq!(bytes, pdf("synthetic-Q"));
    let changing = file.clone();
    let n = std::sync::atomic::AtomicU32::new(0);
    world.fake.set_hook(move |fake, kind, side| {
        if (kind, side) == (Kind::Download, Side::After) {
            let n = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            fake.edit(&changing, &pdf(&format!("synthetic-{n}")));
        }
    });
    let restless = world.engine.fetch(GRANT, &file).await;
    assert!(matches!(
        restless,
        Err(aulora_drive_sync::Error::Invalid(
            "the Drive file kept changing"
        ))
    ));
    world.fake.set_hook(|_, _, _| {});
    // Docs, Sheets and Slides have no bytes, and what is in the trash stays there.
    for google in [true, false] {
        {
            let mut state = world.fake.state();
            let found = state.files.get_mut(&file).unwrap();
            (found.google, found.trashed) = (google, !google);
        }
        assert!(world.engine.fetch(GRANT, &file).await.is_err());
    }
    // Only reads: nothing was written to Drive, and nothing pinned.
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
});

both!(
    what_is_no_document_stays_in_drive_until_it_is_put_right,
    |shared| {
        let world = World::new(shared).await;
        let mut good = pdf("synthetic-P");
        for (at, wrong) in ["", "synthetic, but no PDF"].into_iter().enumerate() {
            world.fake.edit(&world.drive_file, wrong.as_bytes());
            world.sync().await;
            stopped(&world, "was refused").await;
            assert_eq!(world.head_bytes().await, good);
            // Asking to go on helps only once there is something else.
            let engine = &world.engine;
            engine.resume(&world.mira, &world.link).await.unwrap();
            world.run().await;
            stopped(&world, "was refused").await;
            good = pdf(&format!("synthetic-{at}"));
            world.fake.edit(&world.drive_file, &good);
            engine.resume(&world.mira, &world.link).await.unwrap();
            world.run().await;
            let status = world.status().await;
            assert_ne!(status.state, LinkState::Stopped, "{status:?}");
            assert_eq!(world.head_bytes().await, good);
        }
    }
);

both!(
    what_is_too_large_is_refused_before_its_bytes_come,
    |shared| {
        let mut world = World::new(shared).await;
        let small = world.base.at_most(64).await;
        let engine = small.engine(&world, world.shape).await;
        let large = pdf(&"synthetic-".repeat(10));
        world.fake.edit(&world.drive_file, &large);
        let before = world.fake.calls(Kind::Download);
        let pick = again(&world, &"0".repeat(32));
        let linked = engine.pick(&world.mira, pick).await.map(drop);
        let copied = engine.fetch(GRANT, &world.drive_file).await.map(drop);
        for refused in [linked, copied] {
            let refused = refused.unwrap_err();
            assert!(
                matches!(refused, Error::Invalid(why) if why.contains("too large")),
                "{refused:?}"
            );
        }
        world.engine = engine;
        world.sync().await;
        stopped(&world, "too large").await;
        assert_eq!(world.fake.calls(Kind::Download), before);
    }
);

/// Links a file of this name, and gives its name in Aulora.
async fn linked_as(shared: bool, name: &str) -> String {
    let shape = Shape {
        shared,
        ..Shape::default()
    };
    let world = World::prepared(Base::new().await, shape, |fake| {
        for file in fake.state().files.values_mut() {
            file.name = name.into();
        }
    })
    .await;
    world.push(U).await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    let theirs = world.fake.state().files[&world.drive_file].name.clone();
    assert_eq!(theirs, name, "Drive's stays as it is");
    let ours = "SELECT f.name FROM files f JOIN drive_links l ON l.file_id=f.id WHERE l.id=$1";
    world.texts(ours).await.remove(0)
}

both!(a_name_that_only_drive_takes_is_made_to_fit, |shared| {
    let name = linked_as(shared, "Synthetic\n plan.pdf\n").await;
    assert_eq!(name, "Synthetic plan.pdf");
    let name = linked_as(shared, &format!("{}.pdf", "é".repeat(200))).await;
    assert!(name.len() <= 255 && name.ends_with("é.pdf"), "{name}");
});

both!(
    a_head_that_went_back_waits_until_there_is_a_new_one,
    |shared| {
        let world = World::new(shared).await;
        let file = &world.drive_file;
        world.fake.edit(file, &pdf("synthetic-B"));
        world.sync().await;
        {
            let mut state = world.fake.state();
            let revisions = &mut state.files.get_mut(file).unwrap().revisions;
            revisions.last_mut().unwrap().gone = true;
        }
        world.fake.touch(file);
        world.sync().await;
        stopped(&world, "went back").await;
        let engine = &world.engine;
        engine.resume(&world.mira, &world.link).await.unwrap();
        world.run().await;
        stopped(&world, "went back").await;
        assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
        world.fake.edit(file, &pdf("synthetic-C"));
        engine.resume(&world.mira, &world.link).await.unwrap();
        world.run().await;
        assert_ne!(world.status().await.state, LinkState::Stopped);
        assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
    }
);

both!(a_google_document_in_its_place_can_be_put_right, |shared| {
    let world = World::new(shared).await;
    let google = |is: bool| {
        let mut state = world.fake.state();
        state.files.get_mut(&world.drive_file).unwrap().google = is;
    };
    google(true);
    world.push(U).await;
    stopped(&world, "Google document").await;
    let engine = &world.engine;
    let early = engine.resume(&world.mira, &world.link).await;
    assert!(early.is_err(), "it still is one");
    google(false);
    engine.resume(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.status().await.state, LinkState::Active);
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
});
