//! Linking, pulling, classification, access and budgets.

mod common;

use aulora_files::{Member, revoke_grant};
use aulora_sync::{LinkState, Pick};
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
    assert!(
        status.reason.as_deref().unwrap().contains(why),
        "{status:?}"
    );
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
        let held = "SELECT count(*) FROM holds WHERE holder=$1 AND reason='common_base'";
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
    assert_eq!(
        status.notice.as_deref(),
        Some("the Drive file kept changing")
    );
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
    stopped(&world, "diverged").await;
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

both!(a_disconnected_grant_stops_the_link, |shared| {
    let world = World::new(shared).await;
    sqlx::query("UPDATE drive_grants SET revoked=true")
        .execute(&world.base.pool)
        .await
        .unwrap();
    world.push(U).await;
    stopped(&world, "disconnected").await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
});

both!(a_holder_who_may_no_longer_edit_stops_the_link, |shared| {
    let world = World::new(shared).await;
    let theo = world.base.actor("theo").await;
    let head = world.base.files.head(&theo, &world.file).await.unwrap();
    let save = aulora_files::Save {
        file: world.file.clone(),
        save: "theo-1".into(),
        epoch: theo.epoch,
        base: head.id,
    };
    world.base.files.save(&theo, save, &pdf(U)).await.unwrap();
    revoke_grant(&world.base.pool, &world.file, "mira")
        .await
        .unwrap();
    world.run().await;
    let reason: String = world
        .texts("SELECT reason FROM drive_links WHERE id=$1")
        .await
        .remove(0);
    assert!(reason.contains("no longer edit"), "{reason}");
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
});

both!(a_changed_audience_waits_for_review, |shared| {
    let world = World::new(shared).await;
    sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,'vera',false)")
        .bind(&world.file)
        .execute(&world.base.pool)
        .await
        .unwrap();
    let queued = world.push(U).await;
    stopped(&world, "audience").await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
    let vera = world.base.actor("vera").await;
    assert!(
        world
            .engine
            .approve_audience(&vera, &world.link)
            .await
            .is_err(),
        "a viewer"
    );
    world
        .engine
        .approve_audience(&world.mira, &world.link)
        .await
        .unwrap();
    world.run().await;
    assert_eq!(world.status().await.revision, queued);
    world.check().await;
});

both!(an_outsider_learns_nothing_of_a_link, |shared| {
    let world = World::new(shared).await;
    let vera = world.base.actor("vera").await;
    assert!(world.engine.status(&vera, &world.link).await.is_err());
    assert!(world.engine.retry(&vera, &world.link).await.is_err());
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
    assert!(status.notice.is_some(), "{status:?}");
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

both!(a_push_that_cannot_start_in_time_pauses, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.clock.advance(11 * MINUTE);
    world.run().await;
    let status = world.status().await;
    assert!(status.notice.unwrap().contains("deadline"));
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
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
    let engine = world
        .base
        .engine(&world.fake, &world.clock, world.shape)
        .await;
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
    assert!(world.status().await.notice.unwrap().contains("window"));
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

/// The push dies with its final chunk sent, and the holder loses access before
/// it is judged. What Drive did is still recorded, and no job is left looping.
async fn revoked_mid_push(shared: bool, effect: Option<Effect>) -> World {
    let mut world = World::single(shared).await;
    if let Some(effect) = effect {
        world.fake.fault(Kind::Final, 0, effect);
    }
    world.save(&pdf(U)).await;
    assert!(world.die_at("answer final chunk", 0).await);
    revoke_grant(&world.base.pool, &world.file, "mira")
        .await
        .unwrap();
    world.mira = world.base.actor("theo").await;
    world.run().await;
    world
}

both!(access_lost_after_a_commit_still_records_it, |shared| {
    let world = revoked_mid_push(shared, None).await;
    assert_eq!(
        world.status().await.drive_revision,
        world.fake.head_of(&world.drive_file)
    );
    world.sync().await;
    world.clock.advance(61 * MINUTE);
    world.run().await;
    stopped(&world, "no longer edit").await;
});

both!(access_lost_before_a_resume_stops_the_link, |shared| {
    let world = revoked_mid_push(shared, Some(Effect::Accept(8))).await;
    assert_eq!(world.fake.calls(Kind::Final), 1, "nothing more is sent");
    assert_eq!(world.session_states().await, ["outstanding"]);
    stopped(&world, "no longer").await;
});
