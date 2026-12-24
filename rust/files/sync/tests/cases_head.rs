//! Ex1–Ex4 and fixtures (d), (h), (i) and (l) as far as slice 3a goes: U is
//! proven, and what needs step 4 is recorded as owed. Nothing is captured.

mod common;

use aulora_sync::LinkState;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const U: &str = "synthetic-U";

async fn interval(world: &World) -> String {
    let owed = world
        .texts("SELECT detail FROM drive_owed WHERE link_id=$1 AND kind='interval'")
        .await;
    owed.into_iter().next().unwrap_or_default()
}

/// U is proven and paired, and the candidates wait for step 4.
async fn owes(world: &World, queued: i64, candidates: &[&String]) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert_eq!(status.reason.as_deref(), Some("interval P–U not inspected"));
    let detail = interval(world).await;
    for id in candidates {
        assert!(detail.contains(id.as_str()), "{id} in {detail}");
    }
    let attributed = "SELECT attributed_to FROM drive_revisions
                      WHERE link_id=$1 AND imported IS NOT NULL AND attributed_to IS NOT NULL";
    assert_eq!(world.texts(attributed).await.len(), 1);
    let receipts = "SELECT count(*) FROM drive_imports WHERE link_id=$1 AND revision_id=";
    assert!(world.count(&format!("{receipts}{queued}")).await == 1);
    world.check().await;
}

/// The other account's revision, by its content.
fn revision_of(world: &World, text: &str) -> String {
    let ids = world.fake.revisions_of(&world.drive_file);
    ids.into_iter()
        .find(|id| world.fake.bytes_of(&world.drive_file, id) == pdf(text))
        .unwrap()
}

both!(ex1_a_window_revision_is_owed_and_u_is_paired, |shared| {
    let world = World::new(shared).await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-B");
    let queued = world.push(U).await;
    owes(&world, queued, &[&revision_of(&world, "synthetic-B")]).await;
    // Nothing further is pushed until step 4 exists.
    world.push("synthetic-U2").await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 1);
});

both!(ex1_variant_an_in_window_read_sees_b_before_u, |shared| {
    let world = World::new(shared).await;
    world.fake.state().final_latency_ms = 4_000;
    let file = world.drive_file.clone();
    // B lands just before the first read made while the chunk is on its way.
    world.fake.set_hook(move |fake, kind, side| {
        let flying = fake.state().final_in_flight;
        let fresh = fake.revisions_of(&file).len() == 1;
        if (kind, side) == (Kind::Head, Side::Before) && flying && fresh {
            fake.edit(&file, &pdf("synthetic-B"));
        }
    });
    let queued = world.push(U).await;
    let b = revision_of(&world, "synthetic-B");
    let seen = "SELECT revision_id FROM drive_observations
                WHERE link_id=$1 AND source='in_window'";
    assert!(world.texts(seen).await.contains(&b), "E2 places B after P");
    owes(&world, queued, &[&b]).await;
});

both!(
    ex2_h_a_later_client_time_does_not_exclude_a_candidate,
    |shared| {
        let world = World::new(shared).await;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::Before, move |fake| {
            fake.edit_timed(&file, &pdf("synthetic-B"), "t99999999999999999999");
        });
        let queued = world.push(U).await;
        owes(&world, queued, &[&revision_of(&world, "synthetic-B")]).await;
    }
);

/// `P → B → U → C` with C committed before the first post-check.
async fn later_head(shared: bool, b_time: Option<&'static str>) {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.fake.set_hook(move |fake, kind, side| {
        match (kind, side, fake.revisions_of(&file).len()) {
            (Kind::Final, Side::Before, 1) => match b_time {
                Some(time) => drop(fake.edit_timed(&file, &pdf("synthetic-B"), time)),
                None => drop(fake.edit(&file, &pdf("synthetic-B"))),
            },
            (Kind::Final, Side::After, 3) => drop(fake.edit(&file, &pdf("synthetic-C"))),
            _ => {}
        }
    });
    let queued = world.push(U).await;
    let (b, c) = (
        revision_of(&world, "synthetic-B"),
        revision_of(&world, "synthetic-C"),
    );
    let status = world.status().await;
    assert_eq!(status.drive_revision, c, "the pair moved on to C");
    assert!(interval(&world).await.contains(&b));
    assert!(
        !interval(&world).await.contains(&c),
        "C is h_a: excluded by E2"
    );
    // C is one ordinary import off U: no echo, no copy, no divergence.
    let head = world
        .base
        .files
        .head(&world.mira, &world.file)
        .await
        .unwrap();
    assert_eq!(head.id, status.revision);
    assert_eq!(head.parents, [queued]);
    assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
    assert_eq!(world.fake.calls(Kind::StartUpload), 1);
    assert!(
        world
            .base
            .files
            .conflicts(&world.mira, &world.file)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    world.check().await;
}

both!(ex3_d_a_later_head_is_imported_off_u, |shared| {
    later_head(shared, None).await;
});

both!(ex3_i8_a_member_later_by_time_is_still_owed, |shared| {
    later_head(shared, Some("t99999999999999999999")).await;
});

both!(i1_no_candidates_leaves_nothing_owed, |shared| {
    let world = World::new(shared).await;
    world.push(U).await;
    assert_eq!(world.status().await.state, LinkState::Active);
    assert!(world.owed().await.is_empty());
});

both!(
    i9_a_revision_omitted_from_the_baseline_is_a_candidate,
    |shared| {
        let world = World::new(shared).await;
        // An older edit that no pull saw: Changes coalesced it under the next.
        let x = world.fake.edit(&world.drive_file, &pdf("synthetic-X"));
        world.fake.edit(&world.drive_file, &pdf("synthetic-P2"));
        world.fake.hide(&x);
        world.sync().await;
        world.when(Kind::Final, Side::After, |fake| fake.state().hidden.clear());
        let queued = world.push(U).await;
        owes(&world, queued, &[&x]).await;
    }
);

both!(
    i10_a_known_revision_that_reappears_is_not_a_candidate,
    |shared| {
        let world = World::new(shared).await;
        let p = world.fake.head_of(&world.drive_file);
        world.fake.edit(&world.drive_file, &pdf("synthetic-P2"));
        world.sync().await;
        world.fake.hide(&p);
        world.when(Kind::Final, Side::After, |fake| fake.state().hidden.clear());
        world.push(U).await;
        assert!(world.owed().await.is_empty(), "{}", interval(&world).await);
    }
);

both!(i12_a_base_missing_after_the_commit_is_g7, |shared| {
    let world = World::new(shared).await;
    let p = world.fake.head_of(&world.drive_file);
    world.when(Kind::Final, Side::After, move |fake| fake.hide(&p));
    let queued = world.push(U).await;
    assert_eq!(world.gaps().await, ["G7 missing boundary"]);
    owes(&world, queued, &[]).await;
});

both!(i13_no_stable_baseline_sends_no_final_chunk, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.fake.set_hook(move |fake, kind, side| {
        if (kind, side) == (Kind::List, Side::Before) {
            fake.touch(&file);
        }
    });
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    assert_eq!(
        world.fake.calls(Kind::List),
        1 + 5,
        "at linking, then five attempts"
    );
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active);
    assert_eq!(
        status.notice.as_deref(),
        Some("no stable baseline: the file kept changing")
    );
    assert!(world.gaps().await.is_empty());
    // It begins again at step 1 when asked, with the file quiet.
    world.fake.clear_hook();
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    world.check().await;
});

both!(i14_an_unstable_listing_after_the_commit_is_g7, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    let sent = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::Final, Side::After) {
            sent.store(true, SeqCst);
        }
        if (kind, side) == (Kind::List, Side::Before) && sent.load(SeqCst) {
            fake.touch(&file);
        }
    });
    let queued = world.push(U).await;
    assert_eq!(world.gaps().await, ["G7 unstable listing"]);
    let status = world.status().await;
    assert_eq!(status.drive_revision, world.fake.head_of(&world.drive_file));
    owes(&world, queued, &[]).await;
});

both!(i15_an_expired_page_token_restarts_the_traversal, |shared| {
    let world = World::new(shared).await;
    world.fake.state().page_size = 1;
    let sent = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::Final, Side::After) && !sent.swap(true, SeqCst) {
            fake.fault(Kind::List, 1, Effect::Fail(Failure::PageExpired));
        }
    });
    world.push(U).await;
    assert!(world.gaps().await.is_empty());
    assert_eq!(world.status().await.state, LinkState::Active);
    world.check().await;
});

both!(i18_an_id_with_other_bytes_is_g7, |shared| {
    let world = World::new(shared).await;
    world.push(U).await;
    let p = world.fake.revisions_of(&world.drive_file)[0].clone();
    let file = world.drive_file.clone();
    {
        let mut state = world.fake.state();
        let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
        revisions[0].bytes = pdf("synthetic-rewritten");
    }
    world.sync().await;
    let gaps = world.gaps().await;
    assert_eq!(gaps, [format!("G7 ID contradiction: {p}")]);
    assert_eq!(world.status().await.state, LinkState::Blocked);
});

both!(
    l_identical_content_from_another_writer_is_g8_never_g7,
    |shared| {
        let world = World::new(shared).await;
        world.edit_when(Kind::Final, Side::Before, U);
        world.push(U).await;
        let gaps = world.gaps().await;
        assert_eq!(gaps.len(), 1);
        assert!(gaps[0].starts_with("G8 U identity ambiguous"), "{gaps:?}");
        world.check().await;
    }
);

both!(a_halted_link_sends_no_final_chunk, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.fake.edit(&file, &pdf("synthetic-P2"));
    world.sync().await;
    // While the baseline is read, an older ID comes back with other bytes (G7).
    world.when(Kind::List, Side::Before, move |fake| {
        let mut state = fake.state();
        let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
        revisions[0].bytes = pdf("synthetic-rewritten");
    });
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    let gaps = world.gaps().await;
    assert_eq!(gaps.len(), 1);
    assert!(gaps[0].starts_with("G7 ID contradiction"), "{gaps:?}");
});

both!(
    step2_authority_is_checked_again_before_the_final_chunk,
    |shared| {
        let world = World::new(shared).await;
        let file = world.drive_file.clone();
        world.when(Kind::List, Side::Before, move |fake| fake.trash(&file));
        world.push(U).await;
        assert_eq!(world.fake.calls(Kind::Final), 0);
        let status = world.status().await;
        assert!(status.reason.unwrap().contains("trash"));
    }
);

both!(r10_a_baseline_on_another_head_sends_nothing, |shared| {
    let world = World::new(shared).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-P2"));
    world.sync().await;
    // Both reads that bracket the first baseline come from a lagging replica.
    let reads = std::sync::atomic::AtomicU32::new(0);
    let chunked = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::Chunk, Side::After) {
            chunked.store(true, SeqCst);
        }
        let baseline = chunked.load(SeqCst) && (kind, side) == (Kind::Head, Side::Before);
        if baseline && reads.fetch_add(1, SeqCst) < 2 {
            fake.fault(Kind::Head, 0, Effect::Stale(1));
        }
    });
    world.push(U).await;
    assert_eq!(
        world.fake.calls(Kind::StartUpload),
        2,
        "the first was abandoned"
    );
    assert_eq!(world.fake.calls(Kind::Final), 1);
    world.check().await;
});

// The pre-check says no by itself: the last look before the send, which would
// also refuse, is for what arrives after it.
both!(
    step2_a_head_that_moved_does_not_pass_the_pre_check,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        let file = world.drive_file.clone();
        let (listed, edited) = (AtomicBool::new(false), AtomicBool::new(false));
        world
            .fake
            .set_hook(move |fake, kind, side| match (kind, side) {
                (Kind::List, Side::After) => listed.store(true, SeqCst),
                // After the baseline and the drain, before the head read that counts.
                (Kind::Metadata, Side::Before)
                    if listed.load(SeqCst) && !edited.swap(true, SeqCst) =>
                {
                    fake.edit(&file, &pdf("synthetic-B"));
                }
                _ => {}
            });
        world.engine.schedule().await.unwrap();
        world.engine.run_next("worker-a").await.unwrap();
        let passed = "SELECT count(*) FROM drive_windows w JOIN drive_pushes p USING (operation)
                  WHERE p.link_id=$1";
        assert_eq!(world.count(passed).await, 0);
        assert_eq!(world.fake.calls(Kind::Final), 0);
        assert_eq!(world.session_states().await, ["outstanding"]);
        world.fake.clear_hook();
        world.run().await;
        world.check().await;
    }
);
