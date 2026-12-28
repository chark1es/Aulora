//! Who may sync: grants, the holder, the audience and the session.

mod common;

use aulora_drive_sync::{Error, LinkState, Pick, Role};
use aulora_files::{Choice, revoke_grant};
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

const LINKS: &str = "SELECT count(*) FROM drive_links WHERE id=$1 OR copy_of=$1";

/// Both sides changed, and Vera gets the file while a worker stands at `step` of making the
/// copy. Nobody has agreed to Vera.
async fn read_while_copying(shared: bool, step: &'static str) -> World {
    let mut world = World::single(shared).await;
    let file = &world.drive_file;
    world.fake.allow(file, user("theo"), Role::Reader);
    world.fake.edit(file, &pdf("synthetic-B"));
    world.save(&pdf("synthetic-A")).await;
    let (worker, held) = world.held(step, 0).await;
    world.engine = worker;
    let change = async {
        held.reached().await;
        read_by_vera(&world).await;
        held.release();
    };
    tokio::join!(world.sync(), change);
    stopped(&world, "audience").await;
    assert_eq!(world.count(LINKS).await, 1, "the copy is no link");
    world
}

/// What Mira, whose account it is, was told of a copy that nobody else knows of.
fn told_of_a_copy(world: &World) -> usize {
    let told = world.base.inboxes.of("mira", "access");
    let copy = |lines: &&Vec<String>| lines[0].contains("a copy of this file in your Google Drive");
    told.iter().filter(copy).count()
}

async fn agree(world: &World) {
    let reviewed = world.status().await.audience.unwrap();
    let done = world
        .engine
        .approve_audience(&world.mira, &world.link, &reviewed);
    done.await.unwrap();
    world.sync().await;
}

// The copy is in Drive already, and only its link was missing. It would have been a link that
// looks approved, and got every later version.
both!(a_copy_is_no_way_round_the_approval, |shared| {
    let world = read_while_copying(shared, "answer send the copy").await;
    let copy = world.fake.copy().expect("Drive has it");
    assert_eq!(told_of_a_copy(&world), 1);
    world.save(&pdf("synthetic-A2")).await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert_eq!(world.count(LINKS).await, 1);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A"));
    assert!(world.fake.seen_by(&copy).is_empty(), "its holder's alone");
    world.check().await;

    // Once somebody has agreed, the same copy goes on, with what they agreed to.
    agree(&world).await;
    assert_eq!(world.fake.copy(), Some(copy.clone()));
    assert_eq!(world.count(LINKS).await, 2);
    let audiences = "SELECT DISTINCT audience FROM drive_links WHERE id=$1 OR copy_of=$1";
    assert_eq!(world.texts(audiences).await.len(), 1);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    assert_eq!(world.fake.seen_by(&copy), ["theo@example.test Reader"]);
    world.check().await;
});

both!(no_copy_is_begun_for_whom_nobody_agreed_to, |shared| {
    // Before its ID is on record there is nothing to tell of.
    let world = read_while_copying(shared, "answer generate an ID").await;
    assert_eq!((world.fake.copy(), told_of_a_copy(&world)), (None, 0));
    // From then on Aulora can't rule it out.
    let world = read_while_copying(shared, "answer start create").await;
    assert_eq!((world.fake.copy(), told_of_a_copy(&world)), (None, 1));
    assert_eq!(world.fake.calls(Kind::Create), 0, "no byte was sent");
});

// The holder may delete what was left there. That is no word about the original.
both!(a_copy_deleted_meanwhile_stops_nothing_else, |shared| {
    let world = read_while_copying(shared, "answer send the copy").await;
    world.fake.remove(&world.fake.copy().unwrap());
    agree(&world).await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert_eq!(world.count(LINKS).await, 1);
    world.resolve(Choice::Head).await;
    world.sync().await;
    assert_eq!(world.status().await.state, LinkState::Active);
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-A"));
});

// Whoever reads the file reads the copy, so nobody is asked twice, whichever link they look at.
both!(one_yes_is_for_the_conflicted_copy_too, |shared| {
    let (world, copy) = copied(shared, |_| {}).await;
    let of_copy = world.copy().await;
    let mut readers = ["vera", "sam"].into_iter();
    for link in [&world.link, &of_copy.link] {
        let reader = readers.next().unwrap();
        sqlx::query("INSERT INTO members(name,workspace) VALUES ($1,'w') ON CONFLICT DO NOTHING")
            .bind(reader)
            .execute(&world.base.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,$2,false)")
            .bind(&world.file)
            .bind(reader)
            .execute(&world.base.pool)
            .await
            .unwrap();
        let before = world.fake.head_bytes(&copy);
        let text = format!("synthetic-for-{reader}");
        assert!(!reaches_copy(&world, &copy, &text).await);
        assert_eq!(world.fake.head_bytes(&copy), before);
        stopped(&of_copy, "audience").await;
        let reviewed = world.status().await.audience.unwrap();
        let done = world.engine.approve_audience(&world.mira, link, &reviewed);
        done.await.unwrap();
        world.sync().await;
        assert_eq!(world.fake.head_bytes(&copy), pdf(&text));
        for one in [&world, &of_copy] {
            let reasons = one.status().await.reasons;
            assert!(
                !reasons.iter().any(|why| why.contains("audience")),
                "{reasons:?}"
            );
        }
    }
    world.check().await;
});
