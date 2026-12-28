//! Who may sync: grants, the holder, the audience and the session.

mod common;

use aulora_drive_sync::{Error, LinkState, Pick};
use aulora_files::revoke_grant;
use common::*;

const U: &str = "synthetic-U";

fn again(world: &World, file: &str) -> Pick {
    Pick {
        grant: world.grant.clone(),
        drive_file: world.drive_file.clone(),
        file: file.into(),
        access: vec![aulora_files::Member {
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

/// Somebody else saves, and by then the holder may no longer edit the file.
async fn without_the_holder(shared: bool, change: &[&'static str]) {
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
    for sql in change {
        sqlx::query(*sql).execute(&world.base.pool).await.unwrap();
    }
    world.run().await;
    let reason: String = world
        .texts("SELECT reason FROM drive_halts WHERE link_id=$1")
        .await
        .remove(0);
    assert!(reason.contains("no longer edit"), "{reason}");
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
}

both!(a_holder_who_may_no_longer_edit_stops_the_link, |shared| {
    let change = "UPDATE file_grants SET revoked_at=now() WHERE member='mira'";
    without_the_holder(shared, &[change]).await;
});

both!(a_holder_who_moved_away_stops_the_link, |shared| {
    let change = [
        "INSERT INTO workspaces VALUES ('elsewhere')",
        "UPDATE members SET workspace='elsewhere' WHERE name='mira'",
    ];
    without_the_holder(shared, &change).await;
});

both!(a_changed_audience_waits_for_review, |shared| {
    let world = World::new(shared).await;
    read_by_vera(&world).await;
    let queued = world.push(U).await;
    stopped(&world, "audience").await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 0);
    let reviewed = world.status().await.audience.unwrap();
    let vera = world.base.actor("vera").await;
    let seen = world.engine.status(&vera, &world.link).await.unwrap();
    assert_eq!(
        seen.audience, None,
        "a viewer is not told who else reads it"
    );
    let by_viewer = world
        .engine
        .approve_audience(&vera, &world.link, &reviewed)
        .await;
    assert!(by_viewer.is_err(), "a viewer");
    // It changes again after the editor looked: what they saw is refused.
    sqlx::query("UPDATE file_grants SET editor=true WHERE file_id=$1 AND member='vera'")
        .bind(&world.file)
        .execute(&world.base.pool)
        .await
        .unwrap();
    let stale = world
        .engine
        .approve_audience(&world.mira, &world.link, &reviewed)
        .await;
    assert!(stale.is_err(), "not the audience that was reviewed");
    stopped(&world, "audience").await;
    let reviewed = world.status().await.audience.unwrap();
    world
        .engine
        .approve_audience(&world.mira, &world.link, &reviewed)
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

// Member names may hold any character: two audiences never read alike.
both!(audiences_that_would_join_alike_are_told_apart, |shared| {
    let world = World::new(shared).await;
    let grant = |member: &'static str| {
        let (pool, file) = (world.base.pool.clone(), world.file.clone());
        async move {
            sqlx::query(
                "INSERT INTO members(name,workspace) VALUES ($1,'w') ON CONFLICT DO NOTHING",
            )
            .bind(member)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,$2,false)")
                .bind(file)
                .bind(member)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    grant("viewer:false,x").await;
    let both = world.status().await.audience;
    sqlx::query("DELETE FROM file_grants WHERE file_id=$1 AND member='viewer:false,x'")
        .bind(&world.file)
        .execute(&world.base.pool)
        .await
        .unwrap();
    grant("viewer").await;
    grant("x").await;
    assert_ne!(world.status().await.audience, both);
});

// The session is checked before a row is written or Drive is asked.
both!(
    a_dead_session_adds_no_grant_and_asks_drive_nothing,
    |shared| {
        let world = World::new(shared).await;
        let theo = world.base.actor("theo").await;
        world.fake.share("grant-theo", &world.drive_file);
        let grant = world.engine.add_grant(&theo, "grant-theo").await.unwrap();
        sqlx::query("UPDATE sessions SET revoked_at=now() WHERE member='theo'")
            .execute(&world.base.pool)
            .await
            .unwrap();
        assert!(world.engine.add_grant(&theo, "grant-theo-2").await.is_err());
        let asked = world.fake.calls(Kind::Metadata);
        let pick = Pick {
            grant,
            ..again(&world, &"0".repeat(32))
        };
        assert!(world.engine.pick(&theo, pick).await.is_err());
        assert_eq!(world.fake.calls(Kind::Metadata), asked);
    }
);

// A chunk that does not suit Drive is a mistake to hear about when the engine
// is made, not one to correct in silence.
both!(a_chunk_that_does_not_suit_drive_is_refused, |shared| {
    let world = World::new(shared).await;
    let accepts = |multiple, chunk| {
        world.fake.state().chunk_multiple = multiple;
        world.base.accepts(&world.fake, &world.clock, chunk)
    };
    let quarter = 256 * 1024;
    assert!(accepts(quarter, quarter));
    assert!(accepts(quarter, 64 * 1024 * 1024));
    assert!(!accepts(quarter, 0));
    assert!(!accepts(quarter, quarter - 1), "below one multiple");
    assert!(!accepts(quarter, quarter + 1), "between two");
    assert!(
        !accepts(quarter, 64 * 1024 * 1024 + quarter),
        "over the most"
    );
    assert!(!accepts(0, quarter), "no multiple stated");
});

async fn read_by_vera(world: &World) {
    sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,'vera',false)")
        .bind(&world.file)
        .execute(&world.base.pool)
        .await
        .unwrap();
}

// Approving the audience answers for the audience only.
both!(an_approved_audience_does_not_lift_another_block, |shared| {
    let world = World::single(shared).await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-B");
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    let why = world.status().await.reasons;
    assert_eq!(world.status().await.state, LinkState::Blocked, "{why:?}");
    read_by_vera(&world).await;
    world.clock.advance(61 * MINUTE);
    world.run().await;
    stopped(&world, "audience").await;
    let reviewed = world.status().await.audience.unwrap();
    let engine = &world.engine;
    let link = &world.link;
    engine
        .approve_audience(&world.mira, link, &reviewed)
        .await
        .unwrap();
    let status = world.status().await;
    assert_eq!(
        status.state,
        LinkState::Blocked,
        "the interval is still owed"
    );
    assert_eq!(status.reasons, why);
    let again = engine.approve_audience(&world.mira, link, &reviewed).await;
    assert!(again.is_err(), "nothing waits for review");
});

both!(a_reader_sets_no_link_going, |shared| {
    let world = World::new(shared).await;
    read_by_vera(&world).await;
    world.push(U).await;
    let (engine, link) = (&world.engine, world.link.as_str());
    let audience = world.status().await.audience.unwrap();
    let approved = engine.approve_audience(&world.mira, link, &audience);
    approved.await.unwrap();
    world.run().await;
    let trash = |away: bool| {
        let mut state = world.fake.state();
        state.files.get_mut(&world.drive_file).unwrap().trashed = away;
    };
    trash(true);
    world.push("synthetic-U2").await;
    stopped(&world, "trash").await;
    trash(false);

    let vera = world.base.actor("vera").await;
    let asked = world.fake.calls(Kind::Metadata);
    for refused in [
        engine.resume(&vera, link).await,
        engine.retry(&vera, link).await,
    ] {
        let denied = matches!(refused, Err(Error::Files(aulora_files::Error::Denied)));
        assert!(denied, "{refused:?}");
    }
    assert_eq!(world.fake.calls(Kind::Metadata), asked, "Drive isn't asked");
    stopped(&world, "trash").await;
    engine.resume(&world.mira, link).await.unwrap();
    world.run().await;
    assert_eq!(world.status().await.state, LinkState::Active);
});
