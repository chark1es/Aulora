//! Disconnecting a grant, connecting its account again and picking its files again
//! (M0f's revoke and reconnect, on the synthetic adapter).

mod common;

use aulora_drive_sync::{LinkState, Repicked};
use common::*;

const U: &str = "synthetic-U";

async fn ids(world: &World) -> Vec<String> {
    let engine = &world.engine;
    let shown = engine.disconnect_preview(&world.mira, &world.grant).await;
    shown.unwrap().into_iter().map(|a| a.link).collect()
}

async fn disconnect(world: &World) {
    let reviewed = ids(world).await;
    let engine = &world.engine;
    let done = engine.disconnect(&world.mira, &world.grant, &reviewed);
    done.await.unwrap();
}

/// Google has ended the old grant, and Mira consents once more.
async fn consent(world: &World) -> &'static str {
    let again = "grant-mira-2";
    world.fake.state().grants.get_mut(GRANT).unwrap().revoked = true;
    let engine = &world.engine;
    let done = engine.reconnect(&world.mira, &world.grant, again);
    done.await.unwrap();
    again
}

async fn repick(world: &World, files: &[&str]) -> Vec<(String, Repicked)> {
    let picked: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
    let engine = &world.engine;
    let done = engine.repick(&world.mira, &world.grant, &picked).await;
    done.unwrap()
}

both!(
    the_warning_names_every_file_and_what_it_still_owes,
    |shared| {
        let world = World::new(shared).await;
        let other = world.sibling().await;
        world.save(&pdf(U)).await;
        let engine = &world.engine;
        let shown = engine.disconnect_preview(&world.mira, &world.grant).await;
        let shown = shown.unwrap();
        assert_eq!(shown.len(), 2);
        let of = |link: &str| shown.iter().find(|a| a.link == link).unwrap();
        assert!(of(&world.link).unsent && !of(&other.link).unsent);
        assert_eq!(of(&other.link).drive_file, other.drive_file);
        assert_eq!(of(&other.link).writer, "mira");
        // Another file linked meanwhile was not in what the person saw.
        let seen = vec![world.link.clone()];
        let early = engine.disconnect(&world.mira, &world.grant, &seen).await;
        assert!(early.is_err());
        assert_eq!(world.status().await.state, LinkState::Active);
        let theo = world.base.actor("theo").await;
        let theirs = engine.disconnect_preview(&theo, &world.grant).await;
        assert!(theirs.is_err(), "nobody else's grant");
    }
);

both!(a_disconnect_stops_queued_work_and_keeps_the_log, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    disconnect(&world).await;
    let calls = world.fake.state().calls.clone();
    world.clock.advance(9 * DAY);
    world.sync().await;
    assert_eq!(world.fake.state().calls, calls, "its credential was used");
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert!(status.reasons[0].contains("disconnected"), "{status:?}");
    assert_eq!(
        world.head_bytes().await,
        pdf(U),
        "Aulora's log is untouched"
    );
});

both!(consent_alone_brings_back_no_file, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(U)).await;
    disconnect(&world).await;
    consent(&world).await;
    let calls = world.fake.state().calls.clone();
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert_eq!(world.fake.state().calls, calls);
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert!(status.reasons.iter().any(|r| r.contains("pick this file")));
});

both!(only_the_same_account_may_come_back, |shared| {
    let world = World::new(shared).await;
    disconnect(&world).await;
    let engine = &world.engine;
    let other = engine.reconnect(&world.mira, &world.grant, "grant-nadia");
    assert!(other.await.is_err());
    let early = engine.repick(&world.mira, &world.grant, &[]).await;
    assert!(early.is_err(), "not connected yet");
});

both!(
    a_picked_file_goes_on_and_the_others_stay_stopped,
    |shared| {
        let world = World::new(shared).await;
        let other = world.sibling().await;
        world.save(&pdf(U)).await;
        world
            .fake
            .create("syn-stranger", None, "grant-x", &pdf("synthetic-x"));
        disconnect(&world).await;
        // Drive went on meanwhile, on the file that is not picked again.
        world.fake.edit(&other.drive_file, &pdf("synthetic-B"));
        let again = consent(&world).await;
        world.fake.share(again, &world.drive_file);
        let answers = repick(&world, &[&world.drive_file, "syn-stranger"]).await;
        let of = |file: &str| answers.iter().find(|a| a.0 == file).unwrap().1.clone();
        assert_eq!(of("syn-stranger"), Repicked::Unexpected, "no substitute");
        let link = world.link.clone();
        assert_eq!(of(&world.drive_file), Repicked::Resumed { link });
        world.run().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Active, "{status:?}");
        assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
        assert_eq!(other.status().await.state, LinkState::Stopped);
        world.check().await;
        // The other one later, with what Drive has by now.
        world.fake.share(again, &other.drive_file);
        repick(&world, &[&other.drive_file]).await;
        world.run().await;
        assert_eq!(other.head_bytes().await, pdf("synthetic-B"));
        assert_eq!(other.status().await.state, LinkState::Active);
    }
);

both!(a_file_that_does_not_answer_stays_stopped, |shared| {
    let world = World::new(shared).await;
    disconnect(&world).await;
    let again = consent(&world).await;
    // Picked, and Drive denies the read all the same.
    world.fake.share(again, "syn-something-else");
    let answers = repick(&world, &[&world.drive_file]).await;
    assert!(matches!(answers[0].1, Repicked::Refused(_)), "{answers:?}");
    world.run().await;
    assert_eq!(world.status().await.state, LinkState::Stopped);
});

both!(both_heads_are_compared_before_anything_is_sent, |shared| {
    let world = World::new(shared).await;
    disconnect(&world).await;
    world.save(&pdf(U)).await;
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    let again = consent(&world).await;
    world.fake.share(again, &world.drive_file);
    repick(&world, &[&world.drive_file]).await;
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Blocked, "{status:?}");
    assert!(status.reasons[0].starts_with("diverged"), "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf("synthetic-B"));
    world.check().await;
});

// The last bytes may have arrived when the grant went away: flagged, not settled.
both!(
    an_uncertain_write_is_flagged_and_reviewed_after_a_reconnect,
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
            let shown = world.engine.disconnect_preview(&world.mira, &world.grant);
            assert!(shown.await.unwrap()[0].uncertain);
            disconnect(&world).await;
            held.release();
        };
        tokio::join!(push, other);
        world.run().await;
        assert_eq!(world.fake.calls(Kind::Status), 0);
        let gap = world.gap("G8 completion unknown").await;
        let again = consent(&world).await;
        world.fake.share(again, &world.drive_file);
        repick(&world, &[&world.drive_file]).await;
        world.run().await;
        assert_eq!(world.status().await.state, LinkState::Stopped, "G8 stays");
        let engine = &world.engine;
        engine.review(&world.mira, &world.link, gap).await.unwrap();
        world.run().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Active, "{status:?}");
        assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
        world.check().await;
    }
);
