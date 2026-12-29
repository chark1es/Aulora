//! Fixture 4: who may see the conflicted copy. After every step of every test the
//! fake holds each permission on the copy against the original's.

mod common;

use aulora_drive_sync::{
    Call, Chunk, Drive, DriveError, Grantee, LinkState, NewFile, Planted, Role,
};
use aulora_files::Choice;
use common::*;

both!(direct_inherited_and_group_readers_all_get_it, |shared| {
    let group = Grantee::Group("team@example.test".into());
    let (world, copy) = copied(shared, |world| {
        let file = &world.drive_file;
        world.fake.allow(file, user("theo"), Role::Commenter);
        world.fake.inherit(file, user("vera"), Role::Organizer);
        world.fake.allow(file, group.clone(), Role::Reader);
    })
    .await;
    assert_eq!(
        world.fake.seen_by(&copy),
        [
            "team@example.test Reader",
            "theo@example.test Commenter",
            "vera@example.test Writer"
        ]
    );
    assert!(delivered(&world).await);
    // It was never made beside the original, where a folder would share it.
    assert_eq!(world.fake.state().files[&copy].drive, None);
    world.check().await;
});

// Drive says no address of two readers, one on each file. They are two people.
both!(a_reader_without_an_address_withholds_the_copy, |shared| {
    let (world, copy) = copied(shared, |world| {
        let file = &world.drive_file;
        world
            .fake
            .allow(file, Grantee::Unnamed("1".into()), Role::Reader);
    })
    .await;
    assert!(!delivered(&world).await, "nobody can say that it is equal");
    world
        .fake
        .allow(&copy, Grantee::Unnamed("2".into()), Role::Reader);
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert!(!delivered(&world).await, "that is somebody else");
    let sent = world.fake.aulora_writes(&copy).len();
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    assert_eq!(world.fake.aulora_writes(&copy).len(), sent);
    // The first one loses the original, and the holder ends the other's access.
    let gone = Grantee::Unnamed("1".into());
    world.fake.disallow(&world.drive_file, &gone);
    world.fake.disallow(&copy, &Grantee::Unnamed("2".into()));
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert!(delivered(&world).await);
    world.check().await;
});

both!(
    access_ends_on_the_copy_when_it_ends_on_the_original,
    |shared| {
        let end = rfc3339(START + 3 * 60 * MINUTE);
        let (world, copy) = copied(shared, |world| {
            let file = &world.drive_file;
            world
                .fake
                .allow_until(file, user("theo"), Role::Reader, Some(&end));
        })
        .await;
        let expires = |world: &World| {
            let state = world.fake.state();
            let permissions = &state.files[&copy].permissions;
            let theirs = permissions.iter().find(|p| p.who == user("theo"));
            theirs.map(|p| p.expires.clone())
        };
        assert_eq!(expires(&world), Some(Some(end.clone())));
        world.clock.advance(4 * 60 * MINUTE);
        world.run().await;
        assert_eq!(expires(&world), None, "looked at again when it ended");
        assert!(delivered(&world).await);
        world.check().await;
    }
);

both!(
    access_taken_from_the_original_is_taken_from_the_copy,
    |shared| {
        let (world, copy) = copied(shared, |world| {
            let file = &world.drive_file;
            world.fake.allow(file, user("theo"), Role::Reader);
            world.fake.allow(file, user("vera"), Role::Writer);
        })
        .await;
        world.fake.disallow(&world.drive_file, &user("vera"));
        world
            .fake
            .allow(&world.drive_file, user("nadia"), Role::Reader);
        world
            .fake
            .allow(&world.drive_file, user("theo"), Role::Commenter);
        // Drive's log shows that the file changed.
        world.sync().await;
        assert_eq!(
            world.fake.seen_by(&copy),
            ["nadia@example.test Reader", "theo@example.test Commenter"]
        );
        world.check().await;
    }
);

// Independent access goes on being looked after when the conflict is over.
both!(a_resolved_copy_is_still_looked_after, |shared| {
    let (world, copy) = copied(shared, |world| {
        world
            .fake
            .allow(&world.drive_file, user("theo"), Role::Reader);
    })
    .await;
    world.resolve(Choice::Head).await;
    world.run().await;
    assert_eq!(world.status().await.state, LinkState::Active);
    world.fake.disallow(&world.drive_file, &user("theo"));
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert!(world.fake.seen_by(&copy).is_empty());
});

both!(a_refused_share_withholds_the_copy_and_says_so, |shared| {
    let (world, copy) = copied(shared, |world| {
        let file = &world.drive_file;
        world.fake.allow(file, user("theo"), Role::Reader);
        world.fake.allow(file, user("vera"), Role::Reader);
        let refused = "vera@example.test".into();
        world.fake.state().unshareable.insert(refused);
    })
    .await;
    let status = world.status().await.copy.unwrap();
    assert!(!status.delivered, "{status:?}");
    assert!(status.withheld.unwrap().contains("did not share"));
    let told = world.base.inboxes.of("mira", "access");
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(!reaches_copy(&world, &copy, "synthetic-A2").await);
    // Repaired in Drive, it goes on by itself.
    world.fake.state().unshareable.clear();
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert!(delivered(&world).await);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    world.check().await;
});

both!(
    a_stranger_s_access_is_reported_and_holds_the_copy_back,
    |shared| {
        let (world, copy) = copied(shared, |_| {}).await;
        assert!(delivered(&world).await, "nobody else may see either");
        world.fake.allow(&copy, user("stranger"), Role::Reader);
        assert!(!reaches_copy(&world, &copy, "synthetic-A2").await);
        assert_eq!(
            world.fake.seen_by(&copy),
            ["stranger@example.test Reader"],
            "a person gave it, and a person ends it"
        );
        let told = world.base.inboxes.of("mira", "access");
        assert!(told[0][1].contains("not made by Aulora"), "{told:?}");
        world.fake.disallow(&copy, &user("stranger"));
        world.sync().await;
        assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
        world.check().await;
    }
);

// With no way to know who may see the original, nobody else sees the copy.
both!(
    an_original_that_cannot_be_read_restricts_the_copy,
    |shared| {
        let (world, copy) = copied(shared, |world| {
            world
                .fake
                .allow(&world.drive_file, user("theo"), Role::Reader);
        })
        .await;
        let file = world.drive_file.clone();
        world.fake.state().files.get_mut(&file).unwrap().can_share = false;
        world.clock.advance(61 * MINUTE);
        world.run().await;
        assert!(world.fake.seen_by(&copy).is_empty());
        assert!(!delivered(&world).await);
        let withheld = world.status().await.copy.unwrap().withheld.unwrap();
        assert!(withheld.contains("cannot be read"), "{withheld}");
    }
);

both!(a_lost_answer_gives_nobody_access_twice, |shared| {
    let (world, copy) = copied(shared, |world| {
        world
            .fake
            .allow(&world.drive_file, user("theo"), Role::Reader);
        let lost = Effect::Lose(Failure::Transport);
        world.fake.fault(Kind::Give, 0, lost);
    })
    .await;
    assert_eq!(world.fake.calls(Kind::Give), 1, "the listing showed it");
    assert!(delivered(&world).await);
    // It is known as Aulora's own, so it can be ended.
    world.fake.disallow(&world.drive_file, &user("theo"));
    world.sync().await;
    assert!(world.fake.seen_by(&copy).is_empty());
    world.check().await;
});

/// The original goes away in Drive, and `back` brings it back.
async fn away(shared: bool, gone: fn(&World), back: fn(&World), why: &str) {
    let (world, copy) = copied(shared, |world| {
        world
            .fake
            .allow(&world.drive_file, user("theo"), Role::Reader);
    })
    .await;
    let revisions = world.base.files.history(&world.mira, &world.file, 0).await;
    gone(&world);
    world.sync().await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped, "{status:?}");
    assert!(status.reasons.iter().any(|r| r.contains(why)), "{status:?}");
    assert!(
        world.fake.seen_by(&copy).is_empty(),
        "nobody keeps the copy"
    );
    assert_eq!(
        world.fake.calls(Kind::StartCreate),
        1,
        "nothing is made again"
    );
    let kept = world.base.files.history(&world.mira, &world.file, 0).await;
    assert_eq!(kept.unwrap(), revisions.unwrap());
    // Nothing goes on by itself.
    let engine = &world.engine;
    let early = engine.resume(&world.mira, &world.link).await;
    assert!(early.is_err(), "still away");
    back(&world);
    world.sync().await;
    assert_eq!(world.status().await.state, LinkState::Stopped);
    engine.resume(&world.mira, &world.link).await.unwrap();
    world.sync().await;
    assert_eq!(world.status().await.state, LinkState::Blocked, "diverged");
    assert!(delivered(&world).await);
    assert_eq!(world.fake.seen_by(&copy), ["theo@example.test Reader"]);
    world.check().await;
}

both!(a_trashed_original_waits_for_a_person, |shared| {
    let back = |world: &World| {
        let mut state = world.fake.state();
        let file = state.files.get_mut(&world.drive_file).unwrap();
        file.trashed = false;
    };
    away(shared, |w| w.fake.trash(&w.drive_file), back, "trash").await;
});

both!(an_unshared_original_waits_for_a_person, |shared| {
    away(
        shared,
        |w| w.fake.remove(&w.drive_file),
        |w| w.fake.share(GRANT, &w.drive_file),
        "no longer shared",
    )
    .await;
});

both!(
    an_editor_goes_on_with_a_file_that_is_where_it_was,
    |shared| {
        let world = World::new(shared).await;
        world.fake.trash(&world.drive_file);
        world.push("synthetic-U").await;
        assert_eq!(world.status().await.state, LinkState::Stopped);
        let trash = |is: bool| {
            let mut state = world.fake.state();
            state.files.get_mut(&world.drive_file).unwrap().trashed = is;
        };
        trash(false);
        let theo = world.base.actor("theo").await;
        world.engine.resume(&theo, &world.link).await.unwrap();
        world.run().await;
        assert_eq!(world.status().await.state, LinkState::Active);
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-U"));
    }
);

both!(a_moved_file_is_followed_only_when_asked, |shared| {
    let world = World::new(shared).await;
    let elsewhere = (!shared).then(|| SHARED.to_owned());
    {
        let mut state = world.fake.state();
        let file = state.files.get_mut(&world.drive_file).unwrap();
        file.drive = elsewhere;
    }
    world.push("synthetic-U").await;
    let status = world.status().await;
    assert_eq!(status.reasons, ["the Drive file moved"]);
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    let engine = &world.engine;
    // Theo can edit it. But others may see it there, and it goes there in Mira's name.
    let theo = world.base.actor("theo").await;
    let refused = engine.resume(&theo, &world.link).await.unwrap_err();
    assert!(refused.to_string().contains("only the person"), "{refused}");
    world.run().await;
    assert_eq!(world.status().await.reasons, ["the Drive file moved"]);
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    engine.resume(&world.mira, &world.link).await.unwrap();
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-U"));
    // Its changes come through the other log from now on.
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
    world.check().await;
});

both!(a_copy_that_is_deleted_is_not_made_again, |shared| {
    let (world, copy) = copied(shared, |_| {}).await;
    world.fake.remove(&copy);
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert_eq!(world.fake.calls(Kind::StartCreate), 1);
    // The conflict can be resolved all the same.
    world.resolve(Choice::Merged).await;
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(
        world.fake.head_bytes(&world.drive_file),
        pdf("synthetic-merged")
    );
    world.check().await;
});

/// The rule that the fake itself keeps about files the app makes, asked directly.
#[tokio::test]
async fn an_app_made_file_is_the_grants_that_made_it_once_it_is_made() {
    let world = World::new(false).await;
    let fake = &world.fake;
    fake.share("grant-theo", "syn-theirs");
    let call = |grant: &str| Call {
        grant: grant.into(),
        timeout_ms: 1_000,
        shared_drive: None,
    };
    let (mine, theirs) = (call(GRANT), call("grant-theo"));
    let id = fake.generate_id(&mine).await.unwrap();
    let outside = |what: &str, before: usize| {
        let violations = fake.violations();
        assert_eq!(violations.len(), before + 1, "{what}: {violations:?}");
    };
    // Before it is made: this grant may ask whether it is there, and nothing else.
    let missing = fake.metadata(&mine, &id, false).await;
    assert_eq!(missing.unwrap_err(), DriveError::NotFound);
    assert!(fake.violations().is_empty());
    fake.metadata(&theirs, &id, false).await.unwrap_err();
    outside("another grant asks whether it is there", 0);
    fake.head(&mine, &id, false).await.unwrap_err();
    outside("a read of what nobody has made", 1);
    fake.metadata(&mine, "made-99999", false).await.unwrap_err();
    outside("an ID that Drive never gave", 2);
    let file = NewFile {
        id: &id,
        name: "a copy.pdf",
    };
    fake.start_create(&theirs, &file, 11).await.unwrap_err();
    outside("another grant uses the ID", 3);
    // Made, though the answer is lost: from here on it is this grant's.
    let uri = fake.start_create(&mine, &file, 11).await.unwrap();
    fake.fault(Kind::Create, 0, Effect::Lose(Failure::Transport));
    let chunk = Chunk {
        offset: 0,
        total: 11,
        bytes: b"synthetic-U",
        leave_ms: None,
    };
    let lost = fake.send_chunk(&mine, &id, &uri, chunk).await;
    assert_eq!(lost, Err(DriveError::Transport));
    fake.head(&mine, &id, false).await.unwrap();
    assert_eq!(fake.violations().len(), 4);
    fake.head(&theirs, &id, false).await.unwrap_err();
    outside("another grant reads it", 4);
}

/// A conflict with a planted bug in how the copy is made. The judge has to see it.
async fn caught(bug: Planted) {
    let shape = Shape {
        bug: Some(bug),
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    let borrowed = format!("{GRANT}-borrowed");
    world.fake.share(&borrowed, "syn-something-else");
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.save(&pdf("synthetic-A")).await;
    world.sync().await;
    let judged = check::invariants(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("never picked: made-"), "{why}");
}

#[tokio::test]
async fn catches_a_copy_read_before_it_is_made() {
    caught(Planted::ReadUnmadeCopy).await;
}

#[tokio::test]
async fn catches_a_copy_made_with_another_grant() {
    caught(Planted::BorrowedGrant).await;
}

both!(
    a_list_of_people_without_an_end_shows_the_copy_to_nobody,
    |shared| {
        let world = World::new(shared).await;
        let file = &world.drive_file;
        world.fake.allow(file, user("theo"), Role::Reader);
        world.fake.edit(file, &pdf("synthetic-B"));
        world.save(&pdf("synthetic-A")).await;
        world.endless(Kind::Permissions);
        world.sync().await;
        let copy = world.fake.copy().expect("a copy");
        assert!(world.fake.seen_by(&copy).is_empty());
        assert!(!delivered(&world).await);
        let asked = world.fake.calls(Kind::Permissions);
        assert!((2..400).contains(&asked), "{asked}");
        world.ends_again();
        world.clock.advance(61 * MINUTE);
        world.sync().await;
        assert_eq!(world.fake.seen_by(&copy), ["theo@example.test Reader"]);
        assert!(delivered(&world).await);
    }
);
