//! Fixture (g): who is told of a recovered version, once each, and who stands in
//! when somebody cannot be.

mod common;

use aulora_drive_sync::LinkState;
use common::*;

const U: &str = "synthetic-U";
const THEO: &str = "account-theo";

/// Theo's own Drive account is verified, and he may edit the file.
async fn mapped(shared: bool) -> World {
    let world = World::new(shared).await;
    let theo = world.base.actor("theo").await;
    world.engine.add_grant(&theo, "grant-theo").await.unwrap();
    world
}

/// Somebody's edit in the window of Mira's push.
fn race(world: &World, texts: &'static [&'static str], account: &'static str) {
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::Before, move |fake| {
        for text in texts {
            fake.edit_by(&file, &pdf(text), account);
        }
    });
}

/// `role: intended -> actual (outcome, reason)` for each line of the audit.
async fn audit(world: &World) -> Vec<String> {
    world
        .texts(
            "SELECT concat(a.role, ': ', a.intended, ' -> ', coalesce(a.actual,'nobody'), ' (',
               a.outcome, coalesce(', '||a.reason,''), ')') FROM drive_notice_audit a
             JOIN drive_notices n ON n.id=a.notice_id WHERE n.link_id=$1 ORDER BY a.id",
        )
        .await
}

both!(g_the_editor_and_the_author_are_told_once_each, |shared| {
    let mut world = mapped(shared).await;
    race(&world, &["synthetic-B1", "synthetic-B2"], THEO);
    world.push(U).await;
    for _ in 0..2 {
        world.restart().await;
        world.clock.advance(61 * MINUTE);
        world.sync().await;
    }
    for member in ["mira", "theo"] {
        let told = world.base.inboxes.of(member, "push");
        assert_eq!(told.len(), 1, "one entry for the push: {told:?}");
        let recovered = told[0].iter().filter(|l| l.starts_with("Recovered"));
        assert_eq!(recovered.count(), 2, "{told:?}");
        let unproven = "Aulora couldn’t prove where this version falls in the file’s history";
        assert!(told[0].iter().any(|l| l.starts_with(unproven)), "{told:?}");
    }
    let audit = audit(&world).await;
    assert!(
        audit.contains(&"editor: mira -> mira (delivered)".into()),
        "{audit:?}"
    );
    assert!(
        audit.contains(&"author: account-theo -> theo (delivered)".into()),
        "{audit:?}"
    );
    world.check().await;
});

both!(each_push_has_a_notice_of_its_own, |shared| {
    let world = mapped(shared).await;
    race(&world, &["synthetic-B1"], THEO);
    world.push("synthetic-U1").await;
    race(&world, &["synthetic-B2"], THEO);
    world.push("synthetic-U2").await;
    assert_eq!(world.base.inboxes.of("theo", "push").len(), 2);
});

/// The author cannot be told: the holder is, and the audit says why.
async fn falls_back(world: &World, account: &'static str, why: &str) {
    race(world, &["synthetic-B"], account);
    world.push(U).await;
    let told = world.base.inboxes.of("mira", "push");
    assert_eq!(told.len(), 1, "{told:?}");
    let audit = audit(world).await;
    let line = format!("author: {account} -> mira (rerouted, {why})");
    assert!(audit.contains(&line), "{audit:?}");
}

both!(g_an_author_with_no_account_here_falls_back, |shared| {
    let world = World::new(shared).await;
    let why = "the author's Drive account is nobody's here";
    falls_back(&world, "account-unknown", why).await;
});

both!(g_an_author_drive_does_not_name_falls_back, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::Before, move |fake| {
        fake.edit(&file, &pdf("synthetic-B"));
        let mut state = fake.state();
        let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
        revisions.last_mut().unwrap().user = None;
    });
    world.push(U).await;
    let audit = audit(&world).await;
    let line = "author:  -> mira (rerouted, Drive names no author)";
    assert!(audit.iter().any(|a| a == line), "{audit:?}");
});

both!(g_an_author_without_access_is_told_nothing, |shared| {
    let world = mapped(shared).await;
    let pool = &world.base.pool;
    aulora_files::revoke_grant(pool, &world.file, "theo")
        .await
        .unwrap();
    // The audience is what it was reviewed to be again.
    let engine = &world.engine;
    world.sync().await;
    world.save(&pdf("synthetic-first")).await;
    world.run().await;
    let reviewed = world.status().await.audience.unwrap();
    let approved = engine.approve_audience(&world.mira, &world.link, &reviewed);
    approved.await.unwrap();
    world.run().await;
    falls_back(&world, THEO, "no longer has access").await;
    assert!(world.base.inboxes.of("theo", "push").is_empty());
});

both!(g_a_broken_inbox_falls_back_once, |shared| {
    let mut world = mapped(shared).await;
    world.base.inboxes.break_for("theo");
    race(&world, &["synthetic-B"], THEO);
    world.save(&pdf(U)).await;
    // Killed after the holder was told and before that was written down.
    let mut puts = 0;
    while world.die_at("put into an inbox", puts).await && puts < 6 {
        puts += 1;
    }
    world.run().await;
    world.clock.advance(61 * MINUTE);
    world.run().await;
    assert_eq!(world.base.inboxes.of("mira", "push").len(), 1, "once");
    let audit = audit(&world).await;
    let line = "author: account-theo -> mira (rerouted, delivery failed)";
    assert!(audit.iter().any(|a| a == line), "{audit:?}");
    world.check().await;
});

both!(
    g_with_nobody_to_tell_that_is_on_record_and_shown,
    |shared| {
        let world = mapped(shared).await;
        for member in ["mira", "theo"] {
            world.base.inboxes.break_for(member);
        }
        race(&world, &["synthetic-B"], THEO);
        world.push(U).await;
        let audit = audit(&world).await;
        assert!(
            audit.iter().any(|a| a.contains("nobody (unreachable")),
            "{audit:?}"
        );
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Active, "sync goes on");
        assert_eq!(
            status.notices,
            ["a notice about this file could not reach anybody"]
        );
    }
);

both!(a_gap_with_no_capture_is_told_too, |shared| {
    let world = World::new(shared).await;
    race(&world, &["synthetic-B"], THEO);
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::Pin, 0, refused);
    world.push(U).await;
    let told = world.base.inboxes.of("mira", "push");
    assert_eq!(told.len(), 1);
    assert!(
        told[0][0].starts_with("Drive did not let Aulora keep"),
        "{told:?}"
    );
});

both!(a_conflict_is_told_to_both_sides, |shared| {
    let world = mapped(shared).await;
    world
        .fake
        .edit_by(&world.drive_file, &pdf("synthetic-B"), THEO);
    world.save(&pdf(U)).await;
    world.sync().await;
    for member in ["mira", "theo"] {
        let told = world.base.inboxes.of(member, "conflict");
        assert_eq!(told.len(), 1, "{member}: {told:?}");
    }
});
