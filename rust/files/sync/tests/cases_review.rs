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
