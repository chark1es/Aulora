//! What is left once a push has ended: who looks next at what it saw, which
//! versions its write may have gone over, and what happens when access goes
//! away before it is judged.

mod common;

use aulora_drive_sync::LinkState;
use common::*;

const U: &str = "synthetic-U";
const X: &str = "someone's work in Drive";

async fn owed_by_name(world: &World, revision: &str) -> bool {
    let owed = world.status().await.owed;
    owed.iter()
        .any(|(kind, of, _)| kind == "revision" && of == revision)
}

// The traversal's head reads show a later edit, and the last one is stale and
// shows U. The job ends, but not without a pull.
both!(a_push_that_saw_a_later_head_queues_a_pull, |shared| {
    let world = World::single(shared).await;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::After, move |fake| {
        fake.edit(&file, &pdf(X));
        fake.fault(Kind::Head, 2, Effect::Stale(1));
    });
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    let pulls = "SELECT count(*) FROM drive_jobs
                 WHERE link_id=$1 AND kind='pull' AND state='queued'";
    assert_eq!(world.count(pulls).await, 1);
    world.run().await;
    assert_eq!(world.head_bytes().await, pdf(X));
    world.check().await;
});

/// Two edits in Drive, of which a drain sees the first as head and a pull
/// imports the second.
async fn two_edits(world: &World) -> String {
    let first = world.fake.edit(&world.drive_file, &pdf(X));
    world.engine.poll().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
    world.sync().await;
    first
}

// K7 proves that the session wrote nothing, so E2 can call X older.
both!(
    a_session_proven_gone_excuses_what_drive_displaced,
    |shared| {
        let world = World::single(shared).await;
        world
            .fake
            .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
        world.when(Kind::Final, Side::Before, |fake| {
            // The 308 comes when nothing can be in flight. The fresh check fails,
            // and later the session is gone.
            fake.clock.advance(100_000);
            for _ in 0..4 {
                fake.fault(Kind::Metadata, 0, Effect::Fail(Failure::Server));
            }
        });
        world.push(U).await;
        world.fake.expire_sessions();
        world.engine.retry(&world.mira, &world.link).await.unwrap();
        world.run().await;
        assert_eq!(world.session_states().await, ["reconciled", "reconciled"]);
        assert!(world.gaps().await.is_empty(), "{:?}", world.gaps().await);
        let first = two_edits(&world).await;
        assert!(
            !owed_by_name(&world, &first).await,
            "{:?}",
            world.status().await
        );
        world.check().await;
    }
);

/// A session that never sent its final chunk completes all the same (L5), over
/// an edit. Drive lists neither. Gives the edit and its version.
async fn never_sent_and_late(shared: bool) -> (World, String, i64) {
    let world = World::single(shared).await;
    world.when(Kind::StartUpload, Side::After, |fake| {
        for _ in 0..4 {
            fake.fault(Kind::Head, 0, Effect::Fail(Failure::Server));
        }
    });
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.session_states().await, ["inert", "reconciled"]);
    let sessions = "SELECT id FROM drive_sessions WHERE link_id=$1 ORDER BY created_at,id";
    let first = world.texts(sessions).await.remove(0);
    let edit = world.fake.edit(&world.drive_file, &pdf(X));
    world.fake.hide(&edit);
    let version = world.fake.state().files[&world.drive_file].version;
    world.fake.state().logs.clear();
    world.fake.stale_send(&first, &pdf(U));
    world.fake.hide(&world.fake.head_of(&world.drive_file));
    world.fake.edit(&world.drive_file, &pdf("synthetic-C"));
    (world, edit, version)
}

const LEFT_OUT: [&str; 2] = ["G1 a listing left it out", "G7 ambiguous placement"];

/// The common pair when the first session left `active` (R7).
async fn boundary(world: &World) -> i64 {
    let stored = "SELECT boundary_revision::text FROM drive_sessions
                  WHERE link_id=$1 ORDER BY created_at,id";
    world.texts(stored).await[0].parse().unwrap()
}

// It is found out only when its watch is over.
both!(
    a_late_match_widens_what_that_push_may_have_gone_over,
    |shared| {
        let (world, edit, version) = never_sent_and_late(shared).await;
        let base = boundary(&world).await;
        world.after_the_watch().await;
        world.fake.state().hidden.retain(|r| *r == edit);
        world.clock.advance(61 * MINUTE);
        world.run().await;
        // Drive now shows X in a late entry, as head at a version below the pair's.
        world.fake.report(&world.drive_file, &edit, version);
        world.sync().await;
        // No listing ever showed it.
        world.recovered(&edit, base, &LEFT_OUT).await;
        assert_eq!(world.status().await.state, LinkState::Active);
        world.check().await;
    }
);

// The same during the watch, where the match is G8, with X seen before it.
both!(a_late_completion_reopens_what_e2_had_explained, |shared| {
    let (world, edit, version) = never_sent_and_late(shared).await;
    let base = boundary(&world).await;
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-C"));
    world.fake.report(&world.drive_file, &edit, version);
    world.engine.poll().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    assert!(
        !owed_by_name(&world, &edit).await,
        "older than the pair by E2"
    );
    world.fake.state().hidden.retain(|r| *r == edit);
    world.run().await;
    assert_eq!(world.status().await.state, LinkState::Stopped);
    world.recovered(&edit, base, &LEFT_OUT).await;
    world.check().await;
});

both!(
    a_new_reader_stops_a_pair_that_only_moves_in_drive,
    |shared| {
        let world = World::single(shared).await;
        let paired = world.status().await.drive_revision;
        // The same bytes again: nothing to import.
        world.fake.edit(&world.drive_file, &pdf("synthetic-P"));
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap();
        let (worker, held) = world.held("answer head", 1).await;
        let pull = async { worker.run_next("worker-a").await.unwrap() };
        let share = async {
            held.reached().await;
            sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,'vera',false)")
                .bind(&world.file)
                .execute(&world.base.pool)
                .await
                .unwrap();
            held.release();
        };
        tokio::join!(pull, share);
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Stopped);
        assert_eq!(status.drive_revision, paired);
    }
);

/// A push whose access goes away at `point`, and nothing after it.
async fn access_gone(world: &mut World, point: &'static str, disconnect: bool) {
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (worker, held) = world.held(point, 0).await;
    let push = async { worker.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        if disconnect {
            sqlx::query("UPDATE drive_grants SET revoked=true")
                .execute(&world.base.pool)
                .await
                .unwrap();
        } else {
            let pool = &world.base.pool;
            aulora_files::revoke_grant(pool, &world.file, "mira")
                .await
                .unwrap();
        }
        held.release();
    };
    tokio::join!(push, other);
    if !disconnect {
        world.mira = world.base.actor("theo").await;
    }
}

both!(
    a_push_proven_without_access_stops_the_link_as_it_commits,
    |shared| {
        let mut world = World::single(shared).await;
        access_gone(&mut world, "stored a traversal", false).await;
        let status = world.status().await;
        assert_eq!(status.drive_revision, world.fake.head_of(&world.drive_file));
        assert_eq!(
            status.reasons,
            ["the grant holder can no longer edit the file"]
        );
    }
);

both!(
    a_disconnected_grant_asks_nothing_about_a_lost_reply,
    |shared| {
        let mut world = World::single(shared).await;
        world
            .fake
            .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
        access_gone(&mut world, "answer final chunk", true).await;
        assert_eq!(world.fake.calls(Kind::Status), 0);
        let gaps = world.gaps().await;
        assert!(gaps[0].starts_with("G8 completion unknown"), "{gaps:?}");
    }
);

both!(
    a_disconnected_grant_lists_nothing_after_a_commit,
    |shared| {
        let mut world = World::single(shared).await;
        world.fake.state().page_size = 100;
        access_gone(&mut world, "answer final chunk", true).await;
        assert_eq!(
            world.fake.calls(Kind::List),
            2,
            "at linking, and the baseline"
        );
        let gaps = world.gaps().await;
        assert_eq!(gaps, ["G8 U identity ambiguous: no traversal completed"]);
    }
);
