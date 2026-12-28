//! Ex1–Ex4 and fixtures (a), (d), (e), (h), (i) and (l): U is proven and paired,
//! and what it displaced is recovered where the evidence puts it.

mod common;

use aulora_drive_sync::LinkState;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const U: &str = "synthetic-U";

const OMISSION: &str = "G7 baseline omission not excluded";
const AMBIGUOUS: &str = "G7 ambiguous placement";
const UNORDERED: &str = "G7 order unproven";

/// U is proven and paired, and step 4 has nothing left to do.
async fn paired(world: &World, queued: i64) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert!(status.owed.is_empty(), "{status:?}");
    let attributed = "SELECT count(*) FROM drive_revisions
                      WHERE link_id=$1 AND imported IS NOT NULL AND attributed_to IS NOT NULL";
    assert_eq!(world.count(attributed).await, 1);
    let receipts = "SELECT count(*) FROM drive_imports WHERE link_id=$1 AND revision_id=";
    assert_eq!(world.count(&format!("{receipts}{queued}")).await, 1);
    world.check().await;
}

async fn pair(world: &World) -> i64 {
    world.status().await.revision
}

both!(ex1_a_window_revision_is_captured_off_p, |shared| {
    let world = World::new(shared).await;
    let p = pair(&world).await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-B");
    let queued = world.push(U).await;
    let b = world.revision_of("synthetic-B");
    let capture = world.recovered(&b, p, &[OMISSION]).await;
    assert_eq!((capture.base, capture.resolved), (p, false));
    assert_eq!(capture.author.as_deref(), Some("writer-b"));
    paired(&world, queued).await;
    let pin = Some(("unattributed".into(), Some("acked-unproven".into())));
    assert_eq!(world.pin_of(&b).await, pin);
    assert_eq!(world.fake.pin_requests(&b), 1);
    // Pushes go on from U, and what was captured stays.
    let next = world.push("synthetic-U2").await;
    assert_eq!(pair(&world).await, next);
    world.recovered(&b, p, &[OMISSION]).await;
});

both!(an_interval_blocks_pushes_until_it_is_inspected, |shared| {
    let world = World::new(shared).await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-B");
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert_eq!(status.reasons, ["interval P–U not inspected"]);
    let b = world.revision_of("synthetic-B");
    assert!(status.owed[0].2.contains(&b), "{status:?}");
    let next = world.push("synthetic-U2").await;
    assert_eq!(pair(&world).await, next, "it ended by itself");
    world.check().await;
});

/// Another user writes before each of the first head reads made while the chunk
/// is on its way.
fn edit_in_flight(world: &World, texts: &'static [&'static str]) {
    world.fake.state().final_latency_ms = 4_000;
    let file = world.drive_file.clone();
    world.fake.set_hook(move |fake, kind, side| {
        let flying = fake.state().final_in_flight;
        let made = fake.revisions_of(&file).len() - 1;
        if (kind, side) == (Kind::Head, Side::Before)
            && flying
            && let Some(text) = texts.get(made)
        {
            fake.edit(&file, &pdf(text));
        }
    });
}

both!(ex1_variant_i3_a_proven_member_has_no_gap, |shared| {
    let world = World::new(shared).await;
    let p = pair(&world).await;
    edit_in_flight(&world, &["synthetic-B"]);
    let queued = world.push(U).await;
    let b = world.revision_of("synthetic-B");
    let seen = "SELECT revision_id FROM drive_observations
                WHERE link_id=$1 AND source='in_window'";
    assert!(world.texts(seen).await.contains(&b), "E2 places B after P");
    world.recovered(&b, p, &[]).await;
    assert!(world.gaps().await.is_empty());
    paired(&world, queued).await;
});

/// Two edits in the window that no head read shows.
async fn two_siblings(shared: bool, ties: bool) {
    let world = World::new(shared).await;
    let p = pair(&world).await;
    world.fake.state().ties = ties;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::Before, move |fake| {
        fake.edit(&file, &pdf("synthetic-B1"));
        fake.edit(&file, &pdf("synthetic-B2"));
    });
    let queued = world.push(U).await;
    let mut branches = Vec::new();
    for text in ["synthetic-B1", "synthetic-B2"] {
        let b = world.revision_of(text);
        world.recovered(&b, p, &[OMISSION, UNORDERED]).await;
        branches.push(world.branch_of(&b).await);
    }
    assert_eq!(branches[0], branches[1], "one branch for the push");
    let open = world.base.files.conflicts(&world.mira, &world.file).await;
    assert_eq!(open.unwrap().len(), 2, "siblings");
    paired(&world, queued).await;
}

both!(ex2_a_i4_members_without_an_order_are_siblings, |shared| {
    two_siblings(shared, false).await;
});

both!(ex2_b_i6_a_tie_decides_nothing, |shared| {
    two_siblings(shared, true).await;
});

both!(
    ex2_c_h_a_later_client_time_does_not_exclude_a_candidate,
    |shared| {
        let world = World::new(shared).await;
        let p = pair(&world).await;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::Before, move |fake| {
            fake.edit_timed(&file, &pdf("synthetic-B"), "2099-12-31T23:59:59.999Z");
        });
        let queued = world.push(U).await;
        let b = world.revision_of("synthetic-B");
        world.recovered(&b, p, &[OMISSION]).await;
        paired(&world, queued).await;
    }
);

both!(ex2_d_i5_a_proven_order_makes_a_chain, |shared| {
    let world = World::new(shared).await;
    let p = pair(&world).await;
    edit_in_flight(&world, &["synthetic-B1", "synthetic-B2"]);
    let queued = world.push(U).await;
    let [b1, b2] = ["synthetic-B1", "synthetic-B2"].map(|t| world.revision_of(t));
    let first = world.recovered(&b1, p, &[]).await;
    world.recovered(&b2, first.revision, &[]).await;
    let open = world.base.files.conflicts(&world.mira, &world.file).await;
    assert_eq!(open.unwrap().len(), 1, "one branch, with B2 as its tip");
    assert!(world.gaps().await.is_empty());
    paired(&world, queued).await;
});

// Fixture (e): P₁ → B₁ → B₂ → U₁, the conflict left open, then P₂ = U₁ → B₃ → U₂.
both!(e_consecutive_pushes_have_a_branch_each, |shared| {
    let world = World::new(shared).await;
    let p1 = pair(&world).await;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::Before, move |fake| {
        fake.edit(&file, &pdf("synthetic-B1"));
        fake.edit(&file, &pdf("synthetic-B2"));
    });
    let p2 = world.push("synthetic-U1").await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-B3");
    let u2 = world.push("synthetic-U2").await;
    let [b1, b2, b3] =
        ["synthetic-B1", "synthetic-B2", "synthetic-B3"].map(|t| world.revision_of(t));
    world.recovered(&b1, p1, &[OMISSION, UNORDERED]).await;
    world.recovered(&b2, p1, &[OMISSION, UNORDERED]).await;
    world.recovered(&b3, p2, &[OMISSION]).await;
    assert_ne!(world.branch_of(&b1).await, world.branch_of(&b3).await);
    assert_eq!(pair(&world).await, u2);
    world.check().await;
});

// Fixture (a): ten races on each drive type, each with a distinct edit.
async fn ten_races(shared: bool, chunk: u64) {
    let base = Base::new().await;
    for seed in 1..=10 {
        base.retire_all().await;
        let shape = Shape {
            shared,
            seed,
            chunk,
            ..Shape::default()
        };
        let world = World::shaped(base.clone(), shape).await;
        let p = pair(&world).await;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::Before, move |fake| {
            fake.edit(&file, &pdf(&format!("synthetic-B-{seed}")));
        });
        let queued = world.push(&format!("synthetic-U-{seed}")).await;
        let b = world.revision_of(&format!("synthetic-B-{seed}"));
        world.recovered(&b, p, &[OMISSION]).await;
        paired(&world, queued).await;
    }
}

both!(a_ten_races_recover_ten_exact_revisions, |shared| {
    ten_races(shared, CHUNK).await;
});

// Then the whole upload waits for the last check.
both!(a_ten_races_with_a_single_chunk, |shared| {
    ten_races(shared, 4096).await;
});

/// `P → B → U → C` with C committed before the first post-check.
async fn later_head(shared: bool, b_time: Option<&'static str>) {
    let world = World::new(shared).await;
    let p = pair(&world).await;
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
    let [b, c] = ["synthetic-B", "synthetic-C"].map(|t| world.revision_of(t));
    let status = world.status().await;
    assert_eq!(status.drive_revision, c, "the pair moved on to C");
    // C is h_a: excluded by E2. Nothing puts B before U.
    world.recovered(&b, p, &[AMBIGUOUS]).await;
    assert_eq!(status.captures.len(), 1, "{status:?}");
    assert_eq!(world.fake.pin_requests(&c), 0);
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
    paired(&world, queued).await;
}

both!(ex3_d_a_later_head_is_imported_off_u, |shared| {
    later_head(shared, None).await;
});

both!(ex3_i8_a_member_later_by_time_is_still_captured, |shared| {
    later_head(shared, Some("2099-12-31T23:59:59.999Z")).await;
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
        let p = pair(&world).await;
        world.when(Kind::Final, Side::After, |fake| fake.state().hidden.clear());
        let queued = world.push(U).await;
        world.recovered(&x, p, &[OMISSION]).await;
        paired(&world, queued).await;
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
        let owed = "SELECT count(*) FROM drive_owed WHERE link_id=$1 AND kind='interval'";
        assert_eq!(world.count(owed).await, 0);
        assert!(world.gaps().await.is_empty());
        assert_eq!(world.fake.calls(Kind::Pin), 0);
    }
);

both!(i12_a_base_missing_after_the_commit_is_g7, |shared| {
    let world = World::new(shared).await;
    let p = world.fake.head_of(&world.drive_file);
    world.when(Kind::Final, Side::After, move |fake| fake.hide(&p));
    let queued = world.push(U).await;
    assert_eq!(world.gaps().await, ["G7 missing boundary"]);
    paired(&world, queued).await;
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
        status.notices,
        ["no stable baseline: the file kept changing"]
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
    paired(&world, queued).await;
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
    // The file was read once more. The gap is for good, and pushes go on.
    let next = world.push("synthetic-U2").await;
    let status = world.status().await;
    assert_eq!((status.state, status.revision), (LinkState::Active, next));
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
        assert_eq!(world.fake.calls(Kind::Pin), 0, "the log has these bytes");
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
        assert!(status.reasons.iter().any(|r| r.contains("trash")));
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
