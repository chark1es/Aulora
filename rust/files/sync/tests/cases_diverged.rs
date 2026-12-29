//! Fixture 3: both sides changed before the push. One copy, a frozen pair, and a
//! resolution that reaches Drive over exactly what was reviewed.

mod common;

use aulora_drive_sync::{Grantee, LinkState, Planted, Role};
use aulora_files::{Choice, Fork, Member, Side as Keep};
use common::*;

const A: &str = "synthetic-A";
const B: &str = "synthetic-B";

fn theo() -> Grantee {
    Grantee::User("theo@example.test".into())
}

/// Both sides changed, and Theo may read the original.
async fn diverged(shared: bool) -> World {
    let world = World::new(shared).await;
    world.fake.allow(&world.drive_file, theo(), Role::Reader);
    world.fake.edit(&world.drive_file, &pdf(B));
    world.save(&pdf(A)).await;
    world.sync().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
    world
}

/// Both sides hold `text`, the pair names it, and nothing is left to do.
async fn converged(world: &World, text: &str) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert!(status.owed.is_empty(), "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(text));
    assert_eq!(world.head_bytes().await, pdf(text));
    assert_eq!(world.bytes(status.revision).await, pdf(text));
    assert_eq!(status.drive_revision, world.fake.head_of(&world.drive_file));
    world.check().await;
}

both!(
    one_copy_has_aulora_s_branch_and_the_original_s_readers,
    |shared| {
        let world = diverged(shared).await;
        let copy = world.status().await.copy.expect("a copy");
        assert!(copy.delivered, "{copy:?}");
        assert!(copy.name.contains("(Aulora conflict)"), "{copy:?}");
        assert_eq!(world.fake.copy().as_ref(), Some(&copy.drive_file));
        assert_eq!(world.fake.head_bytes(&copy.drive_file), pdf(A));
        assert_eq!(
            world.fake.seen_by(&copy.drive_file),
            ["theo@example.test Reader"]
        );
        assert_eq!(
            world.fake.head_bytes(&world.drive_file),
            pdf(B),
            "untouched"
        );
        assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
        world.check().await;
        world.copy().await.check().await;
    }
);

both!(each_side_goes_on_along_its_own_branch, |shared| {
    let world = diverged(shared).await;
    let pair = world.status().await.revision;
    let copy = world.fake.copy().unwrap();
    let open = |world: &World| {
        let (files, mira, file) = (
            world.base.files.clone(),
            world.mira.clone(),
            world.file.clone(),
        );
        async move { files.conflicts(&mira, &file).await.unwrap() }
    };
    let mut tip = open(&world).await[0].tip;
    for n in 0..2 {
        world
            .fake
            .edit(&world.drive_file, &pdf(&format!("drive-{n}")));
        world.save(&pdf(&format!("aulora-{n}"))).await;
        world.sync().await;
        let conflicts = open(&world).await;
        assert_eq!(conflicts.len(), 1, "one branch for Drive's side");
        assert_eq!(world.parents_of(conflicts[0].tip).await, [tip]);
        tip = conflicts[0].tip;
        assert_eq!(world.fake.head_bytes(&copy), pdf(&format!("aulora-{n}")));
    }
    assert_eq!(world.fake.copy().unwrap(), copy, "the same copy");
    assert_eq!(world.status().await.revision, pair, "the pair is frozen");
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert_eq!(world.fake.calls(Kind::StartCreate), 1);
    world.check().await;
    world.copy().await.check().await;
});

both!(
    a_merge_reaches_the_original_and_the_copy_is_renamed,
    |shared| {
        let world = diverged(shared).await;
        let copy = world.fake.copy().unwrap();
        let merged = world.resolve(Choice::Merged).await;
        world.run().await;
        converged(&world, "synthetic-merged").await;
        assert_eq!(world.status().await.revision, merged);
        assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
        let name = world.fake.state().files[&copy].name.clone();
        assert!(name.contains("(Aulora conflict, resolved)"), "{name}");
        assert_eq!(world.fake.head_bytes(&copy), pdf(A), "kept as it was");
        // Neither echo is taken for an edit.
        world.clock.advance(61 * MINUTE);
        world.sync().await;
        converged(&world, "synthetic-merged").await;
        // And everyday sync goes on, both ways.
        let next = world.push("synthetic-next").await;
        assert_eq!(world.status().await.revision, next);
        world.fake.edit(&world.drive_file, &pdf("synthetic-last"));
        world.sync().await;
        converged(&world, "synthetic-last").await;
    }
);

both!(aulora_s_side_can_win_too, |shared| {
    let world = diverged(shared).await;
    world.resolve(Choice::Head).await;
    world.run().await;
    converged(&world, A).await;
});

both!(choosing_what_drive_has_sends_nothing, |shared| {
    let world = diverged(shared).await;
    let sent = world.fake.calls(Kind::StartUpload);
    world.resolve(Choice::Branch).await;
    world.run().await;
    converged(&world, B).await;
    assert_eq!(world.fake.calls(Kind::StartUpload), sent);
});

/// The links that somebody who opens the file is shown.
async fn shown(world: &World) -> Vec<String> {
    let mut db = world.base.pool.acquire().await.unwrap();
    let links = aulora_drive_sync::links_of(&mut db, &world.file);
    links.await.unwrap()
}

// A finished copy is stopped for good. Shown with the file, it would ask for something that
// nobody can do.
both!(
    a_copy_is_out_of_the_way_once_somebody_has_decided,
    |shared| {
        let world = diverged(shared).await;
        let copy = world.copy().await;
        assert!(copy.status().await.is_copy && !world.status().await.is_copy);
        let both = [world.link.clone(), copy.link.clone()];
        assert_eq!(shown(&world).await, both);
        assert!(!world.status().await.copy.unwrap().over);
        world.resolve(Choice::Head).await;
        world.run().await;
        converged(&world, A).await;
        assert_eq!(shown(&world).await, both[..1]);
        assert!(world.status().await.copy.unwrap().over);
        // The next conflict takes the same one up again.
        world.fake.edit(&world.drive_file, &pdf("synthetic-B2"));
        world.save(&pdf("synthetic-A2")).await;
        world.sync().await;
        assert_eq!(shown(&world).await, both);
        assert!(!world.status().await.copy.unwrap().over);
    }
);

both!(keeping_both_forks_a_file_with_no_link, |shared| {
    let world = diverged(shared).await;
    let fork = format!("{:032x}", 0xf0_u32);
    let access = vec![Member {
        member: "mira".into(),
        editor: true,
    }];
    let keep = Fork {
        keep: Keep::Head,
        file: fork.clone(),
        name: "The other one.pdf".into(),
        access,
    };
    world.resolve(Choice::KeepBoth(keep)).await;
    world.run().await;
    converged(&world, A).await;
    let head = world.base.files.head(&world.mira, &fork).await.unwrap();
    assert_eq!(head.length, pdf(B).len() as i64);
    let links: i64 = sqlx::query_scalar("SELECT count(*) FROM drive_links WHERE file_id=$1")
        .bind(&fork)
        .fetch_one(&world.base.pool)
        .await
        .unwrap();
    assert_eq!(links, 0);
});

// Somebody saves in Drive between the review and the delivery.
both!(
    a_newer_edit_before_the_delivery_needs_a_new_review,
    |shared| {
        let world = diverged(shared).await;
        world.resolve(Choice::Head).await;
        world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
        world.run().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        assert_eq!(
            world.fake.head_bytes(&world.drive_file),
            pdf("synthetic-later"),
            "never gone over"
        );
        world.check().await;
        world.resolve(Choice::Merged).await;
        world.run().await;
        converged(&world, "synthetic-merged").await;
        assert_eq!(world.fake.calls(Kind::StartCreate), 1, "the same copy");
    }
);

// Seed 3390 of the simulation on 29 December 2026. Somebody in Drive writes what was decided, and
// saves once more: the list has that already, and the head is slow to show it. So the resolution is
// on Drive, and something may be newer. Only a pull brings that, and it comes after the end of the
// delivery.
const LATER: &str = "synthetic-later";

/// The resolutions that Drive has, with the rest of their delivery still to come.
const DELIVERED: &str = "SELECT delivered_drive FROM drive_divergences
    WHERE link_id=$1 AND closed_at IS NULL AND delivered IS NOT NULL";

/// With `paused`, Aulora's own upload of the resolution has failed for good before that.
async fn delivered_under_a_newer_edit(shared: bool, paused: bool) -> World {
    let world = diverged(shared).await;
    // On My Drive the copy is in the same log, and would have the first pull.
    world.sync().await;
    world.resolve(Choice::Head).await;
    if paused {
        for _ in 0..30 {
            let failed = Effect::Fail(Failure::Server);
            world.fake.fault(Kind::StartUpload, 0, failed);
        }
        world.run().await;
        world.fake.state().faults.clear();
        let waits = "SELECT kind FROM drive_jobs WHERE link_id=$1 AND state='paused'";
        assert_eq!(world.texts(waits).await, ["deliver"]);
    }
    world.fake.edit(&world.drive_file, &pdf(A));
    let file = world.drive_file.clone();
    world.when(Kind::List, Side::Before, move |fake| {
        fake.edit(&file, &pdf(LATER));
        for kind in [Kind::Head, Kind::Download] {
            fake.fault(kind, 0, Effect::Stale(1));
        }
    });
    world.engine.poll().await.unwrap();
    // Without the schedule, so that no delivery comes before the pull.
    while world.texts(DELIVERED).await.is_empty() {
        let ran = world.engine.run_next("worker-a").await.unwrap();
        ran.expect("the pull that finds the resolution");
    }
    world.fake.clear_hook();
    assert_eq!(world.texts(DELIVERED).await, [world.revision_of(A)]);
    let reasons = world.status().await.reasons;
    let newer = reasons.iter().any(|r| r.contains("may be newer"));
    assert!(newer, "{reasons:?}");
    world
}

both!(
    a_newer_edit_waits_for_the_end_of_a_delivery_and_not_the_other_way,
    |shared| {
        let world = delivered_under_a_newer_edit(shared, false).await;
        let loaded = world.fake.calls(Kind::Download);
        world.run().await;
        converged(&world, LATER).await;
        assert_eq!(
            world.fake.calls(Kind::Download),
            loaded + 1,
            "once it could be taken in"
        );
        let files = &world.base.files;
        let open = files.conflicts(&world.mira, &world.file).await.unwrap();
        assert!(open.is_empty(), "nobody has to decide again: {open:?}");
    }
);

// The delivery's own job failed for good, until somebody tries again, and then somebody in Drive
// wrote what was decided. Nothing asks Drive about the newer edit meanwhile: no pull could bring it.
both!(a_paused_delivery_asks_drive_nothing, |shared| {
    let world = delivered_under_a_newer_edit(shared, true).await;
    world.run().await;
    assert_eq!(world.texts(DELIVERED).await, [world.revision_of(A)]);
    let asked = |world: &World| {
        let kinds = [Kind::Metadata, Kind::Head, Kind::List, Kind::Download];
        kinds.map(|kind| world.fake.calls(kind))
    };
    let before = asked(&world);
    world.clock.advance(10 * MINUTE);
    world.run().await;
    assert_eq!(asked(&world), before, "ten quiet minutes");
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    converged(&world, LATER).await;
});

/// The original's conflict is resolved. While one worker stands at `point` of the delivery, with the
/// link in its hands, somebody edits the copy, and another worker takes that in. The first point that
/// it commits at is its claim of the job.
async fn copy_edited_at(shared: bool, point: &'static str) -> (World, World) {
    let world = diverged(shared).await;
    let copy = world.copy().await;
    world.sync().await;
    world.resolve(Choice::Merged).await;
    world.engine.schedule().await.unwrap();
    let queued = "SELECT kind FROM drive_jobs WHERE link_id=$1 AND state='queued'";
    assert_eq!(world.texts(queued).await, ["deliver"]);
    let (first, held) = world.held(point, 0).await;
    let one = async { while first.run_next("worker-a").await.unwrap().is_some() {} };
    let other = async {
        held.reached().await;
        world
            .fake
            .edit(&copy.drive_file, &pdf("synthetic-in-the-copy"));
        world.engine.poll().await.unwrap();
        let taken_in = "SELECT id::text FROM drive_divergences
                        WHERE link_id=$1 AND closed_at IS NULL";
        for _ in 0..50 {
            world.engine.run_next("worker-b").await.unwrap();
            if !copy.texts(taken_in).await.is_empty() {
                break;
            }
        }
        assert_eq!(copy.texts(taken_in).await.len(), 1);
        held.release();
    };
    tokio::join!(one, other);
    world.run().await;
    let status = copy.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert!(status.reasons[0].contains("review it"), "{status:?}");
    assert_ne!(world.status().await.state, LinkState::Active);
    (world, copy)
}

both!(
    an_edit_of_the_copy_stops_a_delivery_that_was_queued,
    |shared| {
        let (world, copy) = copy_edited_at(shared, "committed").await;
        assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
        world.resolve(Choice::Head).await;
        world.run().await;
        converged(&world, "synthetic-merged").await;
        copy.check().await;
    }
);

both!(
    an_edit_of_the_copy_keeps_a_delivery_from_its_end,
    |shared| {
        let (world, copy) = copy_edited_at(shared, "end the delivery").await;
        let name = || {
            let state = world.fake.state();
            state.files[&copy.drive_file].name.clone()
        };
        assert!(name().contains("(Aulora conflict)"), "{}", name());
        // Drive has the resolution, and the rest waits for the decision about the copy.
        let head = world.fake.head_bytes(&world.drive_file);
        assert_eq!(head, pdf("synthetic-merged"));
        assert_eq!(world.texts(DELIVERED).await.len(), 1);
        world.resolve(Choice::Head).await;
        world.run().await;
        converged(&world, "synthetic-merged").await;
        assert!(name().contains("conflict, resolved)"), "{}", name());
        copy.check().await;
    }
);

both!(a_name_that_drive_refuses_for_now_comes_later, |shared| {
    let world = diverged(shared).await;
    let copy = world.fake.copy().unwrap();
    let name = || world.fake.state().files[&copy].name.clone();
    for _ in 0..30 {
        let failed = Effect::Fail(Failure::Server);
        world.fake.fault(Kind::Rename, 0, failed);
    }
    world.resolve(Choice::Merged).await;
    world.run().await;
    converged(&world, "synthetic-merged").await;
    assert!(name().contains("(Aulora conflict)"), "{}", name());
    world.fake.state().faults.clear();
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert!(name().contains("conflict, resolved)"), "{}", name());
    let asked = world.fake.calls(Kind::Rename);
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert_eq!(world.fake.calls(Kind::Rename), asked, "once is enough");
    world.check().await;
});

// The same between the pre-check and the commit: D16 recovers it.
both!(an_edit_during_the_delivery_is_captured, |shared| {
    let world = diverged(shared).await;
    world.resolve(Choice::Merged).await;
    world.edit_when(Kind::Final, Side::Before, "synthetic-raced");
    world.run().await;
    world.fake.clear_hook();
    let raced = world.revision_of("synthetic-raced");
    let b = world.revision_of(B);
    let side = "SELECT imported::text FROM drive_revisions WHERE link_id=$1 AND revision_id=";
    let side = world.texts(&format!("{side}'{b}'")).await[0]
        .parse()
        .unwrap();
    world
        .recovered(&raced, side, &["G7 baseline omission not excluded"])
        .await;
    converged(&world, "synthetic-merged").await;
});

both!(an_edit_of_the_copy_stops_it_for_review, |shared| {
    let world = diverged(shared).await;
    let copy = world.copy().await;
    world
        .fake
        .edit(&copy.drive_file, &pdf("synthetic-in-the-copy"));
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    let status = copy.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert!(status.reasons[0].contains("review it"), "{status:?}");
    assert_eq!(
        world.fake.head_bytes(&copy.drive_file),
        pdf("synthetic-in-the-copy"),
        "nothing went over it"
    );
    assert_eq!(
        world.head_bytes().await,
        pdf("synthetic-A2"),
        "nor into Aulora's head"
    );
    assert!(world.fake.aulora_writes(&copy.drive_file).is_empty());
    copy.check().await;
    // The original waits for that decision as well.
    let open = world.base.files.conflicts(&world.mira, &world.file).await;
    assert_eq!(open.unwrap().len(), 2);
    world.resolve(Choice::Merged).await;
    world.run().await;
    assert_eq!(
        world.fake.head_bytes(&copy.drive_file),
        pdf("synthetic-merged"),
        "the reviewed copy goes on"
    );
    world.resolve(Choice::Head).await;
    world.run().await;
    converged(&world, "synthetic-merged").await;
    copy.check().await;
});

// The original and its copy are two links of one Aulora file. Drive has an edit of each,
// and somebody saves while one worker holds the file and another waits for it.
both!(both_links_of_a_file_take_in_an_edit_at_once, |shared| {
    let world = diverged(shared).await;
    let copy = world.copy().await;
    let edits = ["synthetic-B2", "synthetic-in-the-copy"];
    world.fake.edit(&world.drive_file, &pdf(edits[0]));
    world.fake.edit(&copy.drive_file, &pdf(edits[1]));
    world.engine.poll().await.unwrap();
    let (first, held) = world.held_in_the_log("before_commit").await;
    let second = world.base.engine(&world, world.shape).await;
    let one = async { while first.run_next("worker-a").await.unwrap().is_some() {} };
    let other = async {
        held.reached().await;
        while second.run_next("worker-b").await.unwrap().is_some() {}
    };
    let save = async {
        world.blocked().await;
        held.release();
        world.save(&pdf("synthetic-A2")).await;
    };
    tokio::join!(one, other, save);
    world.run().await;

    assert_eq!(world.head_bytes().await, pdf("synthetic-A2"));
    let files = &world.base.files;
    // Each edit is there once, at the end of a branch of its own.
    let history = files.history(&world.mira, &world.file, 0).await.unwrap();
    let mut all = vec![];
    for revision in &history {
        all.push(world.bytes(revision.id).await);
    }
    let open = files.conflicts(&world.mira, &world.file).await.unwrap();
    assert_eq!(open.len(), 2, "{open:?}");
    for edit in edits.map(pdf) {
        assert_eq!(all.iter().filter(|bytes| **bytes == edit).count(), 1);
        let at = all.iter().position(|bytes| *bytes == edit).unwrap();
        assert!(open.iter().any(|it| it.tip == history[at].id), "{open:?}");
    }
    let status = copy.status().await;
    assert!(status.reasons[0].contains("review it"), "{status:?}");
    world.check().await;
    copy.check().await;
});

both!(
    an_edit_of_the_copy_during_its_upload_is_captured,
    |shared| {
        let world = diverged(shared).await;
        let copy = world.copy().await;
        let base = copy.status().await.revision;
        copy.edit_when(Kind::Final, Side::Before, "synthetic-in-the-copy");
        world.save(&pdf("synthetic-A2")).await;
        world.run().await;
        world.fake.clear_hook();
        let edit = copy.revision_of("synthetic-in-the-copy");
        copy.recovered(&edit, base, &["G7 baseline omission not excluded"])
            .await;
        assert_eq!(copy.status().await.state, LinkState::Active);
        copy.check().await;
        world.check().await;
    }
);

// F4 on the copy: the same gap, no category of its own.
both!(f4_on_the_copy_is_g4, |shared| {
    let world = diverged(shared).await;
    let copy = world.copy().await;
    copy.edit_when(Kind::Final, Side::Before, "synthetic-in-the-copy");
    for _ in 0..30 {
        let refused = Effect::Fail(Failure::Refused);
        world.fake.fault(Kind::Media, 0, refused);
    }
    world.save(&pdf("synthetic-A2")).await;
    world.run().await;
    let edit = copy.revision_of("synthetic-in-the-copy");
    assert_eq!(copy.gaps_of(&edit).await, ["G4 download denied or failed"]);
    let state = copy.status().await.state;
    assert_eq!(state, LinkState::Active, "the copy goes on");
    copy.check().await;
});

both!(a_lost_answer_makes_no_second_copy, |shared| {
    let world = World::new(shared).await;
    for kind in [Kind::Create, Kind::GenerateId, Kind::StartCreate] {
        let lost = Effect::Lose(Failure::Transport);
        world.fake.fault(kind, 0, lost);
    }
    world.fake.edit(&world.drive_file, &pdf(B));
    world.save(&pdf(A)).await;
    world.sync().await;
    let copy = world.fake.copy().expect("one copy");
    assert_eq!(world.fake.head_bytes(&copy), pdf(A));
    assert!(world.status().await.copy.unwrap().delivered);
    world.check().await;
});

// A later conflict uses the same file again.
both!(a_second_conflict_takes_the_copy_up_again, |shared| {
    let world = diverged(shared).await;
    let copy = world.fake.copy().unwrap();
    world.resolve(Choice::Head).await;
    world.run().await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B2"));
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    assert_eq!(world.fake.copy().unwrap(), copy);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    let name = world.fake.state().files[&copy].name.clone();
    assert!(name.contains("(Aulora conflict)"), "{name}");
    world.resolve(Choice::Merged).await;
    world.run().await;
    converged(&world, "synthetic-merged").await;
});

// A G8 on the way stops the delivery, and its review lets it go on.
both!(
    a_delivery_whose_upload_is_uncertain_waits_for_review,
    |shared| {
        let world = diverged(shared).await;
        world.fake.fault(Kind::Final, 0, Effect::NoBody);
        world.resolve(Choice::Merged).await;
        world.run().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Stopped, "{status:?}");
        let pair = status.revision;
        assert_eq!(world.bytes(pair).await, pdf("synthetic-P"), "not advanced");
        let gap = world.gap("G8").await;
        let engine = &world.engine;
        engine.review(&world.mira, &world.link, gap).await.unwrap();
        world.run().await;
        // A pull finds the resolution's bytes as Drive's head: both sides have them.
        converged(&world, "synthetic-merged").await;
    }
);

both!(reminders_come_until_somebody_resolves_it, |shared| {
    let world = diverged(shared).await;
    let reminders = |world: &World| world.base.inboxes.of("mira", "reminder").len();
    assert_eq!(reminders(&world), 0);
    for day in 1..=2 {
        world.clock.advance(DAY);
        world.run().await;
        assert_eq!(reminders(&world), day);
    }
    world.resolve(Choice::Head).await;
    world.run().await;
    world.clock.advance(3 * DAY);
    world.run().await;
    assert_eq!(reminders(&world), 2);
});

/// The ID on record for the link's copy.
async fn journalled(world: &World) -> Option<String> {
    let rows = world
        .texts("SELECT drive_file FROM drive_copies WHERE link_id=$1")
        .await;
    assert!(rows.len() <= 1, "{rows:?}");
    rows.into_iter().next()
}

// Whoever takes over goes on with the ID that is on record. A second row, or a
// second file, would leave the conflict stuck or the copy doubled.
both!(
    death_while_the_copy_is_made_takes_up_its_own_row,
    |shared| {
        let base = Base::new().await;
        // Each step, and whether the ID is on record by then.
        let steps = [
            ("call generate an ID", false),
            ("answer generate an ID", false),
            ("journal the copy", false),
            ("call start create", true),
            ("answer start create", true),
            ("call send the copy", true),
            ("answer send the copy", true),
            ("record the copy", true),
            ("link the copy", true),
            ("journal the copy's access", true),
            ("call give access", true),
            ("answer give access", true),
            ("record the copy's access", true),
        ];
        let mut made = std::collections::BTreeSet::new();
        for (nth, (step, recorded)) in steps.into_iter().enumerate() {
            base.retire_all().await;
            let shape = Shape {
                shared,
                seed: 1 + nth as u64,
                ..Shape::default()
            };
            let mut world = World::shaped(base.clone(), shape).await;
            world.fake.allow(&world.drive_file, theo(), Role::Reader);
            world.fake.edit(&world.drive_file, &pdf(B));
            world.save(&pdf(A)).await;
            world.engine.poll().await.unwrap();
            assert!(world.die_at(step, 0).await, "never at {step}");
            let before = journalled(&world).await;
            assert_eq!(before.is_some(), recorded, "at {step}");
            world.run().await;
            let copy = world.fake.copy().expect("one copy");
            assert_eq!(journalled(&world).await.as_ref(), Some(&copy));
            if recorded {
                assert_eq!(before.as_ref(), Some(&copy), "after death at {step}");
            }
            assert_eq!(world.fake.head_bytes(&copy), pdf(A));
            assert_eq!(world.fake.seen_by(&copy), ["theo@example.test Reader"]);
            assert!(world.status().await.copy.unwrap().delivered, "{step}");
            world.check().await;
            assert!(made.insert(copy), "Drive gives no ID twice");
        }
    }
);

/// Drive writes twice and Changes tells of the second only. Aulora has a save of
/// its own, and has never written to the file. The shortest history in which a
/// revision was left owed for good (seed 11 of the simulation).
async fn coalesced_under_a_divergence(world: &World) -> String {
    let hidden = world.fake.edit(&world.drive_file, &pdf("synthetic-B1"));
    world.fake.edit(&world.drive_file, &pdf(B));
    world.save(&pdf(A)).await;
    world.sync().await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    hidden
}

both!(
    what_drive_displaced_is_kept_while_the_sides_differ,
    |shared| {
        let world = World::new(shared).await;
        let hidden = coalesced_under_a_divergence(&world).await;
        let status = world.status().await;
        assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
        assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
        let gaps = ["G7 ambiguous placement"];
        world.recovered(&hidden, status.revision, &gaps).await;
        assert_eq!(world.fake.pin_requests(&hidden), 1);
        assert_eq!(world.owed().await, ["delivery"]);
        world.check().await;
        check::recovered(&world).await.unwrap();
    }
);

#[tokio::test]
async fn catches_a_revision_left_owed_while_the_sides_differ() {
    let shape = Shape {
        bug: Some(Planted::OwedWhileDiverged),
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    coalesced_under_a_divergence(&world).await;
    let judged = check::recovered(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("never recovered"), "{why}");
}
