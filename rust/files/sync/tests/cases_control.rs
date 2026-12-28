//! What a link lets go on, and what it says when it does not: halts, notices,
//! access, deadlines, holds, and what a worker that lost its claim may still
//! do. Names are the findings of the review of #159.

mod common;

use aulora_drive_sync::LinkState;
use common::*;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

const U: &str = "synthetic-U";
const X: &str = "someone's work in Drive";

async fn halt(world: &World) {
    sqlx::query("INSERT INTO drive_halts(link_id,state,reason,at) VALUES ($1,'blocked','test',0)")
        .bind(&world.link)
        .execute(&world.base.pool)
        .await
        .unwrap();
}

async fn read_by_vera(world: &World) {
    sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,'vera',false)")
        .bind(&world.file)
        .execute(&world.base.pool)
        .await
        .unwrap();
}

async fn disconnect(world: &World) {
    sqlx::query("UPDATE drive_grants SET revoked=true")
        .execute(&world.base.pool)
        .await
        .unwrap();
}

/// Rewrite the bytes of the file's newest revision, as only a fake can.
fn rewrite(fake: &Fake, file: &str, text: &str) {
    let mut state = fake.state();
    let revisions = &mut state.files.get_mut(file).unwrap().revisions;
    revisions.last_mut().unwrap().bytes = pdf(text);
}

both!(a3_approving_the_audience_leaves_a_g8_open, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Hold);
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    world.engine.run_next("worker-a").await.unwrap();
    read_by_vera(&world).await;
    world.fake.touch(&world.drive_file);
    world.sync().await;
    let status = world.status().await;
    let says = |reasons: &[String], what: &str| reasons.iter().any(|r| r.contains(what));
    assert!(says(&status.reasons, "audience"), "{status:?}");
    assert!(says(&status.reasons, "complete bytes"), "{status:?}");
    let (engine, reviewed) = (&world.engine, status.audience.unwrap());
    let approved = engine.approve_audience(&world.mira, &world.link, &reviewed);
    approved.await.unwrap();
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert_eq!(status.reasons, ["G8: complete bytes, uncommitted"]);
    assert_eq!(world.fake.calls(Kind::StartUpload), 1);
    world.check().await;
});

both!(a4_a_pull_does_not_silence_a_paused_push, |shared| {
    let world = World::single(shared).await;
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::StartUpload, 0, refused);
    let save = world.push(U).await;
    let paused = world.status().await.notices;
    assert_eq!(paused.len(), 1);
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert_eq!(world.status().await.notices, paused);
    // Its retry is what clears it.
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    let status = world.status().await;
    assert!(status.notices.is_empty(), "{status:?}");
    assert_eq!(status.revision, save);
});

both!(a6_a_new_reader_stops_an_import_in_hand, |shared| {
    let world = World::single(shared).await;
    let before = world.status().await.revision;
    world.fake.edit(&world.drive_file, &pdf(X));
    world.engine.poll().await.unwrap();
    world.engine.run_next("worker-b").await.unwrap();
    let (worker, held) = world.held("import", 0).await;
    let pull = async { worker.run_next("worker-a").await.unwrap() };
    let share = async {
        held.reached().await;
        read_by_vera(&world).await;
        held.release();
    };
    tokio::join!(pull, share);
    let status = world.status().await;
    assert_eq!(
        (status.state, status.revision),
        (LinkState::Stopped, before)
    );
    let vera = world.base.actor("vera").await;
    let seen = world.base.files.head(&vera, &world.file).await.unwrap();
    assert_eq!(seen.id, before, "nobody reviewed them reading X");
    // Reviewed, it arrives.
    let reviewed = status.audience.unwrap();
    let approved = world
        .engine
        .approve_audience(&world.mira, &world.link, &reviewed);
    approved.await.unwrap();
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf(X));
    world.check().await;
});

/// Time runs out before the final chunk: the push pauses, and a retry sends.
async fn ran_out(world: World, text: &str) {
    let save = world.push(text).await;
    assert_eq!(world.fake.calls(Kind::Final), 0);
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active);
    assert_eq!(status.notices, ["the push deadline passed before sending"]);
    world.fake.clear_hook();
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    assert_eq!(world.status().await.revision, save);
    world.check().await;
}

both!(a7_a_slow_session_start_sends_no_final_chunk, |shared| {
    let world = World::single(shared).await;
    world.when(Kind::StartUpload, Side::After, |fake| {
        fake.clock.advance(11 * MINUTE);
    });
    ran_out(world, U).await;
});

both!(a7_slow_chunks_send_no_final_chunk, |shared| {
    let world = World::new(shared).await;
    world.fake.set_hook(|fake, kind, side| {
        if (kind, side) == (Kind::Chunk, Side::After) {
            fake.clock.advance(20_000);
        }
    });
    ran_out(world, &"a".repeat(520)).await;
});

// The resume's last look says no, and the session is gone when asked.
both!(o2_a_refused_resume_leaves_no_active_session, |shared| {
    let world = World::single(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
    // Long enough for the 308 to say that nothing is in flight.
    world.when(Kind::Final, Side::Before, |fake| {
        fake.clock.advance(100_000)
    });
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (worker, held) = world.held("recorded the pre-check", 2).await;
    let push = async { worker.run_next("worker-a").await };
    let other = async {
        held.reached().await;
        halt(&world).await;
        world.fake.expire_sessions();
        held.release();
    };
    let (ran, ()) = tokio::join!(push, other);
    ran.expect("the job ends by itself");
    assert_eq!(world.fake.calls(Kind::Final), 1);
    assert_eq!(world.session_states().await, ["outstanding"]);
    let open = "SELECT count(*) FROM drive_pushes WHERE link_id=$1 AND phase<>'ended'";
    assert_eq!(world.count(open).await, 0);
});

both!(o3_access_lost_during_a_resume_ends_the_push, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    // The resume has asked who may do this, and not yet read the queued head.
    let (worker, held) = world.held("answer metadata", 2).await;
    let push = async { worker.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        aulora_files::revoke_grant(&world.base.pool, &world.file, "mira")
            .await
            .unwrap();
        held.release();
    };
    tokio::join!(push, other);
    assert_eq!(world.fake.calls(Kind::Final), 1);
    assert_eq!(world.session_states().await, ["outstanding"]);
    let open = "SELECT count(*) FROM drive_pushes WHERE link_id=$1 AND phase<>'ended'";
    assert_eq!(world.count(open).await, 0);
    // So its watch can end.
    world.clock.advance(8 * DAY);
    world.engine.schedule().await.unwrap();
    let retire = "SELECT count(*) FROM drive_jobs WHERE link_id=$1 AND kind='retire'";
    assert_eq!(world.count(retire).await, 1);
});

// The judge itself: a gap and a halt that do not name the edit excuse nothing.
both!(
    o4_an_unrelated_gap_is_no_record_of_a_displaced_edit,
    |shared| {
        let world = World::single(shared).await;
        world.edit_when(Kind::Final, Side::Before, X);
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        world.engine.run_next("worker-a").await.unwrap();
        // X is owed, and not captured yet.
        world.check().await;
        for query in [
            "UPDATE drive_owed SET detail='{}' WHERE link_id=$1",
            "INSERT INTO drive_gaps(link_id,reason,detail,evidence,at) VALUES ($1,'G8','other','',0)",
            "INSERT INTO drive_halts(link_id,state,reason,at) VALUES ($1,'stopped','other',0)",
        ] {
            sqlx::query(query)
                .bind(&world.link)
                .execute(&world.base.pool)
                .await
                .unwrap();
        }
        let judged = check::invariants(&world).await;
        assert!(judged.unwrap_err().contains("with no record"));
    }
);

/// Overtake a worker at `point`, let it go on, and give a counter of its job
/// before and after.
async fn spent_when_stale(world: &World, point: &'static str, counter: &str) -> (i64, i64) {
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (old, held) = world.held(point, 0).await;
    let stale = async { old.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        world.clock.advance(200_000);
        world.run().await;
        let spent = world.count(counter).await;
        held.release();
        spent
    };
    let (_, before) = tokio::join!(stale, other);
    (before, world.count(counter).await)
}

both!(o5_a_stale_worker_spends_no_retry, |shared| {
    let world = World::single(shared).await;
    world
        .fake
        .fault(Kind::Metadata, 0, Effect::Fail(Failure::Server));
    let retries = "SELECT sum(retries)::bigint FROM drive_jobs WHERE link_id=$1";
    let (before, after) = spent_when_stale(&world, "answer metadata", retries).await;
    assert_eq!(before, after);
});

both!(o5_a_stale_worker_spends_no_snapshot_attempt, |shared| {
    let world = World::single(shared).await;
    let (file, moved) = (world.drive_file.clone(), AtomicU32::new(0));
    // The first post-commit bracket does not hold.
    world.fake.set_hook(move |fake, kind, side| {
        let post = fake.calls(Kind::Final) > 0;
        if (kind, side) == (Kind::List, Side::After) && post && moved.fetch_add(1, SeqCst) == 0 {
            fake.touch(&file);
        }
    });
    let attempts = "SELECT sum(snapshot_attempts)::bigint FROM drive_pushes WHERE link_id=$1";
    let (before, after) = spent_when_stale(&world, "stored a traversal", attempts).await;
    assert_eq!(before, after);
});

both!(
    d3_a_grant_disconnected_after_the_pre_check_sends_nothing,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (worker, held) = world.held("recorded the pre-check", 0).await;
        let push = async { worker.run_next("worker-a").await.unwrap() };
        let other = async {
            held.reached().await;
            disconnect(&world).await;
            held.release();
        };
        tokio::join!(push, other);
        assert_eq!(world.fake.calls(Kind::Final), 0);
        let status = world.status().await;
        assert_eq!(status.reasons, ["the grant was disconnected"]);
    }
);

both!(
    d3_a_disconnected_grant_is_not_used_to_retire_a_watch,
    |shared| {
        let world = World::single(shared).await;
        world.push(U).await;
        disconnect(&world).await;
        let calls = world.fake.state().calls.clone();
        world.clock.advance(8 * DAY);
        world.run().await;
        assert_eq!(world.fake.state().calls, calls, "its credential was used");
        let open = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
        assert_eq!(world.count(open).await, 1);
        assert_eq!(world.status().await.state, LinkState::Stopped);
    }
);

both!(
    d4_an_unknown_link_and_a_refused_one_answer_alike,
    |shared| {
        let world = World::new(shared).await;
        let vera = world.base.actor("vera").await;
        let (engine, mut answers) = (&world.engine, Vec::new());
        for link in [world.link.as_str(), "no-such-link"] {
            let status = engine.status(&vera, link).await.map(drop);
            let retry = engine.retry(&vera, link).await;
            let approve = engine.approve_audience(&vera, link, "[]").await;
            answers.extend([status, retry, approve].map(|a| format!("{a:?}")));
        }
        assert_eq!(answers, ["Err(Files(Denied))"; 6]);
    }
);

both!(d5_a_halt_stops_the_next_chunk, |shared| {
    let world = World::new(shared).await;
    world.save(&pdf(&"a".repeat(100))).await;
    world.engine.schedule().await.unwrap();
    let (worker, held) = world.held("answer send chunk", 0).await;
    let push = async { worker.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        halt(&world).await;
        held.release();
    };
    tokio::join!(push, other);
    assert_eq!(world.fake.calls(Kind::Chunk), 1);
});

both!(
    d6_a_changes_page_notices_other_bytes_on_a_known_id,
    |shared| {
        let world = World::new(shared).await;
        let p = world.fake.head_of(&world.drive_file);
        rewrite(&world.fake, &world.drive_file, "other bytes");
        world.fake.touch(&world.drive_file);
        world.engine.poll().await.unwrap();
        // The drain, and nothing after it.
        world.engine.run_next("worker-a").await.unwrap();
        assert_eq!(world.gaps().await, [format!("G7 ID contradiction: {p}")]);
        assert_eq!(world.status().await.state, LinkState::Blocked);
    }
);

both!(d6_linking_notices_a_listing_with_other_bytes, |shared| {
    let shape = Shape {
        shared,
        ..Shape::default()
    };
    let world = World::prepared(Base::new().await, shape, |fake| {
        fake.set_hook(|fake, kind, side| {
            let file = fake.state().files.keys().next().unwrap().clone();
            if kind == Kind::List {
                let text = match side {
                    Side::Before => "other bytes",
                    Side::After => "synthetic-P",
                };
                rewrite(fake, &file, text);
            }
        });
    })
    .await;
    let p = world.fake.head_of(&world.drive_file);
    assert_eq!(world.gaps().await, [format!("G7 ID contradiction: {p}")]);
    assert_eq!(world.status().await.state, LinkState::Blocked);
});

// The same within the listing: its order changes between two pages, and an ID
// comes twice.
both!(
    d6_linking_notices_one_id_listed_with_two_contents,
    |shared| {
        let shape = Shape {
            shared,
            ..Shape::default()
        };
        let world = World::prepared(Base::new().await, shape, |fake| {
            let file = fake.state().files.keys().next().unwrap().clone();
            fake.edit(&file, &pdf("synthetic-P2"));
            fake.state().page_size = 1;
            fake.set_hook(move |fake, kind, side| {
                if (kind, side) == (Kind::List, Side::After) {
                    let mut state = fake.state();
                    state.order = 1;
                    let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
                    revisions[0].bytes = pdf("other bytes");
                }
            });
        })
        .await;
        let old = world.fake.revisions_of(&world.drive_file)[0].clone();
        assert_eq!(world.gaps().await, [format!("G7 ID contradiction: {old}")]);
    }
);

/// The revisions whose bytes are held for a delivery.
async fn held_for_delivery(world: &World) -> Vec<i64> {
    let held = "SELECT h.revision_id FROM file_holds h JOIN file_revisions v ON v.id=h.revision_id
                WHERE v.file_id=$1 AND h.reason='pending_delivery' ORDER BY 1";
    sqlx::query_scalar(held)
        .bind(&world.file)
        .fetch_all(&world.base.pool)
        .await
        .unwrap()
}

both!(
    d7_an_abandoned_pushs_bytes_are_held_until_its_watch_ends,
    |shared| {
        let world = World::single(shared).await;
        // The final chunk is held up, and another edit takes the head meanwhile.
        world.edit_when(Kind::List, Side::Before, X);
        let save = world.push(U).await;
        assert_eq!(world.fake.calls(Kind::Final), 0);
        assert_eq!(held_for_delivery(&world).await, [save]);
        world.after_the_watch().await;
        assert!(held_for_delivery(&world).await.is_empty());
    }
);

both!(d7_a_push_under_review_keeps_its_bytes, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::NoBody);
    let save = world.push(U).await;
    assert_eq!(world.status().await.state, LinkState::Stopped);
    world.after_the_watch().await;
    let open = "SELECT count(*) FROM drive_sessions WHERE link_id=$1 AND NOT retired";
    assert_eq!(world.count(open).await, 0);
    assert_eq!(held_for_delivery(&world).await, [save]);
});

both!(d7_a_proven_pushs_bytes_are_the_pairs_alone, |shared| {
    let world = World::single(shared).await;
    world.push(U).await;
    assert!(held_for_delivery(&world).await.is_empty());
});
