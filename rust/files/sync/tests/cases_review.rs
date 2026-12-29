//! What a person decides about a gap: the review of a G8, bytes supplied for a
//! lost version, and a loss that is accepted. Each stays beside the gap.

mod common;

use aulora_drive_sync::LinkState;
use common::*;

const U: &str = "synthetic-U";
const B: &str = "synthetic-B";

async fn review(world: &World) {
    let gap = world.gap("G8").await;
    let engine = &world.engine;
    engine.review(&world.mira, &world.link, gap).await.unwrap();
    world.run().await;
}

both!(a_reviewed_upload_that_landed_converges, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::NoBody);
    let queued = world.push(U).await;
    assert_eq!(world.status().await.state, LinkState::Stopped);
    review(&world).await;
    let status = world.status().await;
    assert_eq!((status.state, status.revision), (LinkState::Active, queued));
    assert!(status.gaps[0].reviewed, "{status:?}");
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    world.check().await;
});

both!(
    a_reviewed_upload_that_never_landed_is_sent_again,
    |shared| {
        let world = World::single(shared).await;
        world.fake.fault(Kind::Final, 0, Effect::Hold);
        let queued = world.push(U).await;
        assert_eq!(world.status().await.state, LinkState::Stopped);
        world.fake.expire_sessions();
        review(&world).await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, queued));
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
        world.check().await;
    }
);

// P → B → late U → C: what U displaced comes first, then the review.
both!(
    what_a_late_completion_replaced_is_kept_before_its_review,
    |shared| {
        let world = World::single(shared).await;
        let p = world.status().await.revision;
        world.save(&pdf(U)).await;
        world.fake.fault(Kind::Final, 0, Effect::Accept(8));
        world.edit_when(Kind::Final, Side::After, B);
        world.engine.schedule().await.unwrap();
        world.engine.run_next("worker-a").await.unwrap();
        world.fake.clear_hook();
        let session = "SELECT id FROM drive_sessions WHERE link_id=$1";
        let session = world.texts(session).await.remove(0);
        world.fake.stale_send(&session, &pdf(U));
        world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
        world.engine.poll().await.unwrap();
        // The drain and the pull that finds the match.
        for _ in 0..2 {
            world.engine.run_next("worker-a").await.unwrap();
        }
        let gap = world.gap("G8 suspected").await;
        let engine = &world.engine;
        let early = engine.review(&world.mira, &world.link, gap).await;
        assert!(early.is_err(), "B is not in the log yet");
        world.run().await;
        let b = world.revision_of(B);
        world.recovered(&b, p, &["G7 ambiguous placement"]).await;
        review(&world).await;
        // C is a change of its own, beside the save that U carried.
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
        world.check().await;
    }
);

both!(a_viewer_reviews_nothing, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::NoBody);
    world.push(U).await;
    let gap = world.gap("G8").await;
    let vera = world.base.actor("vera").await;
    let engine = &world.engine;
    assert!(engine.review(&vera, &world.link, gap).await.is_err());
    assert!(engine.acknowledge(&vera, &world.link, gap).await.is_err());
    let bytes = pdf(B);
    assert!(
        engine
            .supply(&vera, &world.link, gap, &bytes)
            .await
            .is_err()
    );
    assert_eq!(world.status().await.state, LinkState::Stopped);
    let loss = engine.acknowledge(&world.mira, &world.link, gap).await;
    assert!(loss.is_err(), "an uncertain write is no loss");
});

/// B was displaced and could not be fetched.
async fn lost(shared: bool) -> (World, i64, String, i64) {
    let world = World::new(shared).await;
    let p = world.status().await.revision;
    world.edit_when(Kind::Final, Side::Before, B);
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::Pin, 0, refused);
    world.push(U).await;
    let gap = world.gap("G3").await;
    let b = world.revision_of(B);
    (world, p, b, gap)
}

both!(supplied_bytes_go_where_the_capture_would_have, |shared| {
    let (world, p, _, gap) = lost(shared).await;
    let engine = &world.engine;
    let other = pdf("synthetic-X");
    let wrong = engine.supply(&world.mira, &world.link, gap, &other).await;
    assert!(wrong.is_err(), "not that version's bytes");
    let head = world.head_bytes().await;
    let kept = engine
        .supply(&world.mira, &world.link, gap, &pdf(B))
        .await
        .unwrap();
    assert_eq!(world.parents_of(kept.revision).await, [p]);
    assert_eq!(world.bytes(kept.revision).await, pdf(B));
    assert_eq!(world.head_bytes().await, head, "the head stays");
    let status = world.status().await;
    let gaps = status.gaps.iter().filter(|g| g.id == gap);
    assert!(gaps.clone().count() == 1 && gaps.clone().all(|g| g.reviewed));
    let again = engine.supply(&world.mira, &world.link, gap, &pdf(B)).await;
    assert!(again.is_err(), "it is not missing any more");
    world.check().await;
});

/// Somebody writes B between the last look and the commit, and the answer to the upload names B
/// with the upload's bytes, though the upload displaced it. Gives the common revision.
async fn misnamed(shared: bool, listed: bool) -> (World, i64) {
    let world = World::single(shared).await;
    let p = world.status().await.revision;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::Before, move |fake| {
        let b = fake.edit(&file, &pdf(B));
        if !listed {
            fake.hide(&b);
        }
    });
    let wrong = Effect::Body(Lie::OldHead);
    world.fake.fault(Kind::Final, 0, wrong);
    (world, p)
}

/// B is in the log as what it is.
async fn has_b(world: &World, p: i64) {
    let capture = world.capture_of(&world.revision_of(B)).await;
    assert_eq!(world.bytes(capture.revision).await, pdf(B));
    assert_eq!(world.parents_of(capture.revision).await, [p]);
    world.check().await;
}

// Seed 2206 of the simulation on 29 December 2026. B was taken for the upload, whose bytes the log
// has.
both!(
    a_reply_that_names_what_it_displaced_costs_no_version,
    |shared| {
        let (world, p) = misnamed(shared, true).await;
        let queued = world.push(U).await;
        has_b(&world, p).await;
        review(&world).await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, queued));
        // The reply named B at the version that has the upload as its head.
        let next = world.push("synthetic-U2").await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, next));
        world.check().await;
    }
);

both!(
    a_version_that_only_a_wrong_reply_names_is_asked_about,
    |shared| {
        let (world, p) = misnamed(shared, false).await;
        world.push(U).await;
        has_b(&world, p).await;
        let left_out = "G1 a listing left it out".to_owned();
        let gaps = world.gaps_of(&world.revision_of(B)).await;
        assert!(gaps.contains(&left_out), "{gaps:?}");
    }
);

// Which bytes are missing is what was read of the version, not what the reply said.
both!(
    a_version_with_a_wrong_reply_is_supplied_by_its_own_bytes,
    |shared| {
        let (world, p) = misnamed(shared, true).await;
        let refused = Effect::Fail(Failure::Refused);
        world.fake.fault(Kind::Pin, 0, refused);
        world.push(U).await;
        let (engine, gap) = (&world.engine, world.gap("G3").await);
        let supply = async |text| {
            let bytes = pdf(text);
            engine.supply(&world.mira, &world.link, gap, &bytes).await
        };
        assert!(supply(U).await.is_err(), "the upload's bytes are not B's");
        let kept = supply(B).await.unwrap();
        assert_eq!(world.parents_of(kept.revision).await, [p]);
        world.check().await;
    }
);

// B has the bytes of an upload that went well long ago, so no review of that one can come. The
// reply matched it to the new upload as well, and the review of that is not what B waits for.
both!(
    the_bytes_of_an_old_upload_wait_for_no_review_of_it,
    |shared| {
        let world = World::single(shared).await;
        for text in ["synthetic-X", "synthetic-Y"] {
            world.push(text).await;
        }
        world.after_the_watch().await;
        // Equal times, so nothing shows that B is the older one.
        world.fake.state().ties = true;
        world.edit_when(Kind::Final, Side::Before, "synthetic-X");
        let wrong = Effect::Body(Lie::OldHead);
        world.fake.fault(Kind::Final, 0, wrong);
        let queued = world.push(U).await;
        review(&world).await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, queued));
        assert!(status.owed.is_empty(), "{status:?}");
        assert_eq!(world.fake.calls(Kind::Pin), 0, "the log has these bytes");
        world.check().await;
    }
);

// Without any reading of B there is only the reply, which gives it the upload's bytes.
both!(
    a_version_that_was_never_read_cannot_be_supplied_yet,
    |shared| {
        let (world, p) = misnamed(shared, false).await;
        for _ in 0..30 {
            let failed = Effect::Fail(Failure::Server);
            world.fake.fault(Kind::Revision, 0, failed);
        }
        world.push(U).await;
        let (engine, gap) = (&world.engine, world.gap("G3").await);
        for text in [U, B] {
            let bytes = pdf(text);
            let supplied = engine.supply(&world.mira, &world.link, gap, &bytes).await;
            assert!(supplied.is_err(), "nothing says that {text} is it");
        }
        // Now the listing has it, and says which bytes are missing.
        world.fake.state().faults.clear();
        world.fake.list_everything();
        world.clock.advance(61 * MINUTE);
        world.engine.poll().await.unwrap();
        review(&world).await;
        let kept = engine.supply(&world.mira, &world.link, gap, &pdf(B)).await;
        assert_eq!(world.parents_of(kept.unwrap().revision).await, [p]);
        world.check().await;
    }
);

// Drive shows the version again while the bytes that an editor supplied are on their way.
both!(supplied_bytes_are_compared_once_more, |shared| {
    let (world, _, b, gap) = lost(shared).await;
    let pool = world.base.pool.clone();
    let (link, seen) = (world.link.clone(), b);
    let probe: aulora_files::Probe = std::sync::Arc::new(move |here| {
        let (pool, link, seen) = (pool.clone(), link.clone(), seen.clone());
        Box::pin(async move {
            if here == "staged" {
                let found = "UPDATE drive_revisions SET lost=NULL
                             WHERE link_id=$1 AND revision_id=$2";
                let found = sqlx::query(found).bind(link).bind(seen);
                assert_eq!(found.execute(&pool).await.unwrap().rows_affected(), 1);
            }
        })
    });
    let mut base = world.base.clone();
    base.files = base.files.clone().with_probe(probe);
    let engine = base.engine(&world, world.shape).await;
    let late = engine.supply(&world.mira, &world.link, gap, &pdf(B)).await;
    let why = late.expect_err("it is not missing any more").to_string();
    assert!(why.contains("not missing any more"), "{why}");
    let held = "SELECT count(*) FROM drive_revisions WHERE link_id=$1 AND held IS NOT NULL";
    assert_eq!(world.count(held).await, 0);
});

both!(an_accepted_loss_stays_on_record, |shared| {
    let (world, _, b, gap) = lost(shared).await;
    let engine = &world.engine;
    engine
        .acknowledge(&world.mira, &world.link, gap)
        .await
        .unwrap();
    assert_eq!(world.gaps_of(&b).await, ["G3 pin denied or failed"]);
    let status = world.status().await;
    assert!(status.gaps.iter().any(|g| g.id == gap && g.reviewed));
    let by = "SELECT r.member || ' ' || r.decision FROM drive_reviews r
              JOIN drive_gaps g ON g.id=r.gap_id WHERE g.link_id=$1";
    assert_eq!(world.texts(by).await, ["mira acknowledged"]);
});

// The review was of one write. Its bytes a second time are a doubt of their own.
both!(a_review_covers_the_upload_once, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::NoBody);
    world.push(U).await;
    review(&world).await;
    let noted = "SELECT annotation FROM drive_revisions
                 WHERE link_id=$1 AND annotation IS NOT NULL";
    assert_eq!(world.texts(noted).await, ["a reviewed upload"]);
    world.fake.edit(&world.drive_file, &pdf(U));
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped, "{status:?}");
    assert_eq!(status.gaps.len(), 2, "{status:?}");
    review(&world).await;
    assert_eq!(world.status().await.state, LinkState::Active);
    world.check().await;
});
