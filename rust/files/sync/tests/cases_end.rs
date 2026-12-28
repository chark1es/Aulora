//! Ending one link for good: who may, what they are shown first, and that nothing
//! goes between the two files afterwards (with RT6 of D17).

mod common;

use aulora_drive_sync::{Ending, LinkState, Pick, Repicked, Role};
use aulora_files::{Choice, Member};
use common::*;

const U: &str = "synthetic-U";
const B: &str = "synthetic-B";
const ENDED: &str = "the link was ended";

/// What Mira is shown as still open.
async fn open(world: &World) -> Ending {
    world.status().await.ending.expect("Mira may end it")
}

async fn end(world: &World) {
    let seen = open(world).await;
    let engine = &world.engine;
    let done = engine.end_link(&world.mira, &world.link, seen);
    done.await.unwrap();
}

/// Requests of any kind that Drive has had.
fn asked(world: &World) -> u32 {
    world.fake.state().calls.values().sum()
}

/// A week and a day, with everything that comes due by itself.
async fn a_week_later(world: &World) {
    for _ in 0..3 {
        world.sync().await;
        world.clock.advance(3 * DAY);
    }
    world.sync().await;
}

/// How often something keeps a version of the file from being cleared away.
async fn holds(world: &World) -> i64 {
    let held = "SELECT count(*) FROM file_holds h JOIN file_revisions v ON v.id=h.revision_id
                JOIN drive_links l ON l.file_id=v.file_id WHERE l.id=$1";
    world.count(held).await
}

both!(nothing_goes_between_them_after_the_end, |shared| {
    let world = World::new(shared).await;
    let sent = world.push(U).await;
    assert_eq!(open(&world).await, Ending::default());
    assert!(holds(&world).await > 0, "the version that both have");
    end(&world).await;
    let before = asked(&world);
    world.fake.edit(&world.drive_file, &pdf(B));
    world.save(&pdf("synthetic-A")).await;
    a_week_later(&world).await;
    assert_eq!(asked(&world), before, "Drive is asked nothing more");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(B));
    assert_eq!(world.head_bytes().await, pdf("synthetic-A"));
    assert_eq!(world.bytes(sent).await, pdf(U), "it stays in Aulora");
    assert_eq!(holds(&world).await, 0, "like in any other file");
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert_eq!((status.reasons, status.ending), (vec![ENDED.into()], None));
    // A repeat changes nothing, whatever it says was open.
    let ends = "SELECT ended_at::text||ended_by FROM drive_links WHERE id=$1";
    let first = world.texts(ends).await;
    let engine = &world.engine;
    let again = engine.end_link(&world.mira, &world.link, Ending::default());
    again.await.unwrap();
    assert_eq!(world.texts(ends).await, first);
});

both!(what_came_meanwhile_is_shown_before_it_ends, |shared| {
    let world = World::new(shared).await;
    let seen = open(&world).await;
    world.save(&pdf(U)).await;
    let now = open(&world).await;
    let unsent = Ending {
        unsent: true,
        ..Ending::default()
    };
    assert_eq!((seen, now), (Ending::default(), unsent));
    let engine = &world.engine;
    let early = engine.end_link(&world.mira, &world.link, seen).await;
    assert!(early.is_err(), "nobody was told of the save");
    assert_eq!(world.status().await.state, LinkState::Active);
    let done = engine.end_link(&world.mira, &world.link, now);
    done.await.unwrap();
    world.sync().await;
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert_eq!(world.head_bytes().await, pdf(U));
});

both!(what_is_done_by_now_needs_no_second_look, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    let seen = open(&world).await;
    assert!(seen.unsent);
    world.run().await;
    assert!(!open(&world).await.unsent);
    let engine = &world.engine;
    let done = engine.end_link(&world.mira, &world.link, seen);
    done.await.unwrap();
    assert_eq!(world.status().await.reasons, [ENDED]);
});

both!(a_version_that_only_drive_has_is_named, |shared| {
    let world = World::new(shared).await;
    // The push replaces B, and nobody has fetched that yet.
    world.edit_when(Kind::Final, Side::Before, B);
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    world.fake.clear_hook();
    assert_eq!(world.owed().await, ["interval"]);
    let missing = Ending {
        missing: true,
        ..Ending::default()
    };
    assert_eq!(open(&world).await, missing);
    world.run().await;
    assert_eq!(
        open(&world).await,
        Ending::default(),
        "whoever waits has it"
    );
});

both!(only_some_may_end_it, |shared| {
    let world = World::new(shared).await;
    // Theo may edit the file. That is not enough: it is neither his link nor his account.
    let theo = world.base.actor("theo").await;
    let vera = world.base.actor("vera").await;
    let engine = &world.engine;
    let shown = engine.status(&theo, &world.link).await.unwrap();
    assert_eq!(shown.ending, None);
    for other in [&theo, &vera] {
        let refused = engine.end_link(other, &world.link, Ending::default());
        assert!(refused.await.is_err(), "{}", other.member);
    }
    assert_eq!(world.status().await.state, LinkState::Active);
    world.push(U).await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
});

both!(a_conflict_ends_with_both_versions_in_aulora, |shared| {
    let (world, copy) = copied(shared, |world| {
        let file = &world.drive_file;
        world.fake.allow(file, user("theo"), Role::Reader);
    })
    .await;
    let conflict = Ending {
        conflict: true,
        copy: true,
        ..Ending::default()
    };
    assert_eq!(open(&world).await, conflict);
    let of_copy = world.copy().await;
    assert_eq!(of_copy.status().await.ending, None);
    let engine = &world.engine;
    let alone = engine.end_link(&world.mira, &of_copy.link, conflict).await;
    assert!(alone.is_err(), "it ends with its original");

    let (sees, reminded) = (
        world.fake.seen_by(&copy),
        world.base.inboxes.of("mira", "reminder").len(),
    );
    end(&world).await;
    let ended = "SELECT id FROM drive_links WHERE (id=$1 OR copy_of=$1) AND ended_at IS NOT NULL";
    assert_eq!(world.texts(ended).await.len(), 2, "the copy's link too");
    let before = asked(&world);
    world.fake.disallow(&world.drive_file, &user("theo"));
    a_week_later(&world).await;
    assert_eq!(asked(&world), before);
    assert_eq!(world.fake.seen_by(&copy), sees, "it stays as it was");
    let reminders = world.base.inboxes.of("mira", "reminder").len();
    assert_eq!(reminders, reminded, "nothing of it is owed to Drive");

    // Both versions are in Aulora, and what somebody decides stays there. The open conflict
    // keeps them, and nothing else does.
    assert_eq!(holds(&world).await, 0);
    world.resolve(Choice::Branch).await;
    assert_eq!(world.head_bytes().await, pdf(B));
    world.save(&pdf(U)).await;
    world.sync().await;
    assert_eq!(asked(&world), before);
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(B));
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A"));
});

/// The link ends while the copy is sent. Gives the copy, if Drive has one by then.
async fn ended_while_copying(mut world: World) -> Option<String> {
    let file = &world.drive_file;
    world.fake.allow(file, user("theo"), Role::Reader);
    world.fake.edit(file, &pdf(B));
    world.save(&pdf("synthetic-A")).await;
    let (worker, held) = world.held("answer send the copy", 0).await;
    let other = world.base.engine(&world, world.shape).await;
    world.engine = worker;
    let ends = async {
        held.reached().await;
        let shown = other.status(&world.mira, &world.link).await.unwrap();
        let seen = shown.ending.unwrap();
        assert!(seen.conflict && !seen.copy, "{seen:?}");
        let done = other.end_link(&world.mira, &world.link, seen);
        done.await.unwrap();
        held.release();
    };
    tokio::join!(world.sync(), ends);
    a_week_later(&world).await;
    let links = "SELECT count(*) FROM drive_links WHERE id=$1 OR copy_of=$1";
    assert_eq!(world.count(links).await, 1, "it is no link");
    let told = world.base.inboxes.of("mira", "access");
    let left = |lines: &&Vec<String>| lines[0].contains("a copy of this file in your Google Drive");
    assert_eq!(told.iter().filter(left).count(), 1, "{told:?}");
    assert_eq!(holds(&world).await, 0, "nor what the copy was made of");
    let copy = world.fake.copy();
    if let Some(copy) = &copy {
        assert!(world.fake.seen_by(copy).is_empty(), "its holder's alone");
    }
    copy
}

both!(a_copy_that_was_just_made_is_shown_to_nobody, |shared| {
    let world = World::single(shared).await;
    assert!(ended_while_copying(world).await.is_some());
});

both!(half_a_copy_is_not_finished, |shared| {
    let world = World::new(shared).await;
    assert_eq!(ended_while_copying(world).await, None);
});

both!(
    an_upload_in_the_air_is_named_and_not_asked_after,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        let lost = Effect::Lose(Failure::Transport);
        world.fake.fault(Kind::Final, 0, lost);
        world.engine.schedule().await.unwrap();
        let (worker, held) = world.held("answer final chunk", 0).await;
        let push = async { worker.run_next("worker-a").await.unwrap() };
        let other = async {
            held.reached().await;
            let seen = open(&world).await;
            assert!(seen.uncertain && seen.unsent, "{seen:?}");
            end(&world).await;
            held.release();
        };
        tokio::join!(push, other);
        a_week_later(&world).await;
        assert_eq!(world.fake.calls(Kind::Status), 0);
        assert_eq!(world.fake.calls(Kind::Final), 1, "never sent again");
        let gap = world.gap("G8 completion unknown").await;
        // Whoever saved it is told where to look. Nobody can review it any more.
        let told = world.base.inboxes.of("mira", "push").concat();
        let line = told.iter().find(|line| line.contains("G8"));
        let line = line.unwrap_or_else(|| panic!("{told:?}"));
        assert!(line.contains("before the link ended") && !line.contains("Review"));
        let review = world.engine.review(&world.mira, &world.link, gap).await;
        assert!(review.is_err());
        assert_eq!(world.head_bytes().await, pdf(U));
        assert_eq!(holds(&world).await, 0, "it was judged");
    }
);

both!(nothing_brings_an_ended_link_back, |shared| {
    let world = World::new(shared).await;
    end(&world).await;
    let (engine, mira, link) = (&world.engine, &world.mira, world.link.as_str());
    let audience = world.status().await.audience.unwrap();
    assert!(engine.retry(mira, link).await.is_err());
    assert!(engine.resume(mira, link).await.is_err());
    assert!(
        engine
            .approve_audience(mira, link, &audience)
            .await
            .is_err()
    );
    // Nor does the account: it is no file of the connection any more.
    let shown = engine.disconnect_preview(mira, &world.grant).await;
    assert!(shown.unwrap().is_empty());
    engine.disconnect(mira, &world.grant, &[]).await.unwrap();
    let again = "grant-mira-2";
    world.fake.state().grants.get_mut(GRANT).unwrap().revoked = true;
    engine.reconnect(mira, &world.grant, again).await.unwrap();
    world.fake.share(again, &world.drive_file);
    let picked = [world.drive_file.clone()];
    let answers = engine.repick(mira, &world.grant, &picked).await.unwrap();
    assert_eq!(answers[0].1, Repicked::Unexpected);
    world.fake.edit(&world.drive_file, &pdf(B));
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
    // The database refuses it too.
    let revived = sqlx::query("UPDATE drive_links SET ended_at=NULL, ended_by=NULL WHERE id=$1")
        .bind(link)
        .execute(&world.base.pool)
        .await;
    assert!(revived.is_err());
});

both!(rt6_a_file_linked_again_keeps_its_pins, |shared| {
    let world = World::new(shared).await;
    world.edit_when(Kind::Final, Side::Before, B);
    world.push(U).await;
    world.fake.clear_hook();
    let revision = world.revision_of(B);
    let pin = world.pin_of(&revision).await;
    assert_eq!(pin.as_ref().unwrap().0, "unattributed");
    let kept = world.status().await.pins.kept;
    let count = world.fake.state().pins_of(&world.drive_file);
    let sessions = "SELECT md5 FROM drive_sessions WHERE link_id=$1";
    let digests = world.texts(sessions).await;
    end(&world).await;

    let access = ["mira", "theo"].map(|m| Member {
        member: m.into(),
        editor: true,
    });
    let file = format!("{:032x}", 0xe2);
    let pick = Pick {
        grant: world.grant.clone(),
        drive_file: world.drive_file.clone(),
        file: file.clone(),
        access: access.to_vec(),
    };
    let link = world.engine.pick(&world.mira, pick).await.unwrap();
    assert_ne!(link, world.link);
    let mut again = world.beside(link, world.drive_file.clone());
    again.file = file;
    again.sync().await;
    assert_eq!(again.pin_of(&revision).await, pin);
    assert_eq!(again.status().await.pins.kept, kept);
    assert_eq!(world.fake.state().pins_of(&world.drive_file), count);
    assert_eq!(world.fake.pin_requests(&revision), 1);
    assert_eq!(world.texts(sessions).await, digests, "they are kept");
    // The new link goes both ways, and the old file has nothing of it.
    again.push("synthetic-A").await;
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-A"));
    world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
    again.sync().await;
    assert_eq!(again.head_bytes().await, pdf("synthetic-C"));
    assert_eq!(world.head_bytes().await, pdf(U));
});

/// The link counts as Theo's, and he ends it. What Mira hears, whose account it uses.
async fn told_to_the_holder(world: &World) -> Vec<String> {
    sqlx::query("UPDATE drive_links SET owner='theo' WHERE id=$1")
        .bind(&world.link)
        .execute(&world.base.pool)
        .await
        .unwrap();
    let theo = world.base.actor("theo").await;
    let shown = world.engine.status(&theo, &world.link).await.unwrap();
    let seen = shown.ending.expect("he linked it");
    let done = world.engine.end_link(&theo, &world.link, seen);
    done.await.unwrap();
    world.run().await;
    let ended = |lines: &Vec<String>| lines[0].contains("ended the link");
    assert!(!world.base.inboxes.of("theo", "access").iter().any(ended));
    let mut told = world.base.inboxes.of("mira", "access");
    told.retain(ended);
    assert_eq!(told.len(), 1, "{told:?}");
    told.remove(0)
}

both!(the_holder_hears_of_a_copy_that_stays_shared, |shared| {
    let (world, copy) = copied(shared, |world| {
        let file = &world.drive_file;
        world.fake.allow(file, user("vera"), Role::Reader);
    })
    .await;
    let told = told_to_the_holder(&world).await;
    assert_eq!(told.len(), 2, "{told:?}");
    for words in ["a copy in your Google Drive", "stays shared", "delete it"] {
        assert!(told[1].contains(words), "{words}: {told:?}");
    }
    assert_eq!(world.fake.seen_by(&copy), ["vera@example.test Reader"]);

    let plain = World::new(shared).await;
    assert_eq!(told_to_the_holder(&plain).await.len(), 1, "there is none");
});
