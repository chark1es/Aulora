//! What a link has seen and what it says about it: every revision is accounted
//! for or owed by name (R12), and the proof of U rests on the ledger as it is
//! when the pair moves. Names are the findings of the review of #159.

mod common;

use aulora_drive_sync::{LinkState, Planted};
use common::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};

const U: &str = "synthetic-U";
const X: &str = "someone's work in Drive";

async fn owed_by_name(world: &World, revision: &str) -> bool {
    let owed = world.status().await.owed;
    owed.iter()
        .any(|(kind, of, _)| kind == "revision" && of == revision)
}

async fn imported(world: &World, revision: &str) -> bool {
    let held = "SELECT remote_revision_id FROM drive_imports WHERE link_id=$1";
    world.texts(held).await.iter().any(|r| r == revision)
}

// One worker: the baseline lists an edit that its closing head read, the
// pre-check and a slow Changes log all miss.
both!(
    a1_a_listing_ahead_of_a_stale_head_stops_the_push,
    |shared| {
        let world = World::single(shared).await;
        world.fake.state().changes_lag_ms = 30 * MINUTE;
        let file = world.drive_file.clone();
        world.when(Kind::List, Side::Before, move |fake| {
            fake.edit(&file, &pdf(X));
            for _ in 0..8 {
                fake.fault(Kind::Head, 0, Effect::Stale(1));
            }
        });
        world.push(U).await;
        let edit = world.fake.revisions_of(&world.drive_file)[1].clone();
        assert_eq!(world.fake.calls(Kind::Final), 0, "the push knew of it");
        world.fake.settle();
        world.sync().await;
        assert!(imported(&world, &edit).await, "{:?}", world.status().await);
        world.check().await;
    }
);

// Two workers: the listing belongs to a pull that lost its claim, and its row
// commits just before the pre-check's stale read is asked for.
both!(a1_a_stale_workers_listing_stops_the_push, |shared| {
    let world = World::single(shared).await;
    world.push("synthetic-old").await;
    world.after_the_watch().await;
    let pushed = world.fake.calls(Kind::Final);
    world.clock.advance(61 * MINUTE);
    world.engine.schedule().await.unwrap();
    let (old, listing) = world.held("call list revisions", 0).await;
    let (new, checking) = world.held("call metadata", 1).await;
    let stale = async { old.run_next("worker-a").await.unwrap() };
    let pusher = async {
        listing.reached().await;
        world.clock.advance(3 * MINUTE);
        world.engine.run_next("worker-b").await.unwrap();
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        new.run_next("worker-b").await.unwrap()
    };
    let edit = async {
        checking.reached().await;
        let edit = world.fake.edit(&world.drive_file, &pdf(X));
        world.fake.fault(Kind::Head, 0, Effect::Stale(1));
        listing.release();
        let seen = "SELECT revision_id FROM drive_observations WHERE link_id=$1";
        world.until(seen, |rows| rows.contains(&edit)).await;
        checking.release();
        edit
    };
    let (_, _, edit) = tokio::join!(stale, pusher, edit);
    assert_eq!(world.fake.calls(Kind::Final), pushed);
    world.sync().await;
    assert!(imported(&world, &edit).await, "{:?}", world.status().await);
    world.check().await;
});

// The last look, under the lock: a page listed by a worker that lost its claim
// commits after the pre-check has passed.
both!(
    a1_a_listing_recorded_after_the_pre_check_stops_the_send,
    |shared| {
        let world = World::single(shared).await;
        world.push("synthetic-old").await;
        let pushed = world.fake.calls(Kind::Final);
        world.clock.advance(61 * MINUTE);
        world.engine.schedule().await.unwrap();
        let (old, listing) = world.held("call list revisions", 0).await;
        let (new, checked) = world.held("recorded the pre-check", 0).await;
        let stale = async { old.run_next("worker-a").await.unwrap() };
        let pusher = async {
            listing.reached().await;
            world.clock.advance(3 * MINUTE);
            world.engine.run_next("worker-b").await.unwrap();
            world.save(&pdf(U)).await;
            world.engine.schedule().await.unwrap();
            new.run_next("worker-b").await.unwrap()
        };
        let edit = async {
            checked.reached().await;
            let edit = world.fake.edit(&world.drive_file, &pdf(X));
            listing.release();
            let seen = "SELECT revision_id FROM drive_observations WHERE link_id=$1";
            world.until(seen, |rows| rows.contains(&edit)).await;
            checked.release();
            edit
        };
        let (_, _, edit) = tokio::join!(stale, pusher, edit);
        assert_eq!(world.fake.calls(Kind::Final), pushed);
        world.sync().await;
        assert!(imported(&world, &edit).await, "{:?}", world.status().await);
        world.check().await;
    }
);

both!(
    a2_an_edit_first_listed_after_the_watch_is_captured,
    |shared| {
        let world = World::single(shared).await;
        let p = world.status().await.revision;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::Before, move |fake| {
            let edit = fake.edit(&file, &pdf(X));
            fake.hide(&edit);
        });
        world.push(U).await;
        let edit = world.fake.revisions_of(&world.drive_file)[1].clone();
        world.after_the_watch().await;
        assert!(world.owed().await.is_empty(), "Drive never showed it");
        world.fake.list_everything();
        world.clock.advance(61 * MINUTE);
        world.run().await;
        world.recovered(&edit, p, &["G7 ambiguous placement"]).await;
        // It was there before U by its own time, so pushes go on.
        let next = world.push("synthetic-U2").await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, next));
        world.check().await;
    }
);

/// U is in no listing until the first complete one is over.
async fn omitted_once(world: &World) {
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::After, move |fake| {
        fake.hide(&fake.head_of(&file));
    });
}

async fn u_is_ambiguous(world: &World) {
    let gaps = world.gaps().await;
    assert!(
        gaps.iter().any(|g| g.contains("named head is missing")),
        "{gaps:?}"
    );
    assert_eq!(world.status().await.state, LinkState::Stopped);
    world.check().await;
}

both!(
    a5_a_traversal_outlives_a_crash_after_its_last_page,
    |shared| {
        let mut world = World::single(shared).await;
        omitted_once(&world).await;
        world.save(&pdf(U)).await;
        // The head read that would close the bracket.
        assert!(world.die_at("call head", 5).await);
        world.fake.state().hidden.clear();
        world.run().await;
        u_is_ambiguous(&world).await;
    }
);

both!(a5_a_traversal_outlives_a_failed_closing_read, |shared| {
    let world = World::single(shared).await;
    world.fake.state().page_size = 100;
    let (file, listings) = (world.drive_file.clone(), AtomicU32::new(0));
    world.fake.set_hook(move |fake, kind, side| {
        if kind != Kind::List || fake.calls(Kind::Final) == 0 {
            return;
        }
        match (side, listings.fetch_add(1, SeqCst)) {
            // The first bracket moves, so there is a second traversal.
            (_, 1) => fake.touch(&file),
            // That one omits U, and its closing read cannot be made.
            (_, 2) => fake.hide(&fake.head_of(&file)),
            (_, 3) => fake.fault(Kind::Head, 0, Effect::Fail(Failure::Refused)),
            _ => {}
        }
    });
    world.push(U).await;
    u_is_ambiguous(&world).await;
});

/// Rewrite the bytes of the file's newest revision, as only a fake can.
fn rewrite(fake: &Fake, file: &str, text: &str) {
    let mut state = fake.state();
    let revisions = &mut state.files.get_mut(file).unwrap().revisions;
    revisions.last_mut().unwrap().bytes = pdf(text);
}

async fn u_was_sighted_with_other_bytes(world: &World) {
    let gaps = world.gaps().await;
    let g8 = "G8 session completed, U unidentified: head sighted with other bytes";
    assert!(gaps.iter().any(|g| g == g8), "{gaps:?}");
    assert_eq!(world.status().await.state, LinkState::Stopped);
}

both!(a8_u_sighted_with_other_bytes_is_g8, |shared| {
    let world = World::single(shared).await;
    let (file, reads) = (world.drive_file.clone(), AtomicU32::new(0));
    world.fake.set_hook(move |fake, kind, side| {
        // The first head read after the commit.
        if kind == Kind::Head && fake.calls(Kind::Final) > 0 && reads.fetch_add(1, SeqCst) < 2 {
            let text = if side == Side::Before {
                "other bytes"
            } else {
                U
            };
            rewrite(fake, &file, text);
        }
    });
    world.push(U).await;
    u_was_sighted_with_other_bytes(&world).await;
});

// The same sighting, by another worker, after this one has judged the reply.
both!(d2_the_reply_is_judged_again_as_the_pair_moves, |shared| {
    let world = World::single(shared).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    let (worker, held) = world.held("stored a traversal", 0).await;
    let push = async { worker.run_next("worker-a").await.unwrap() };
    let other = async {
        held.reached().await;
        rewrite(&world.fake, &world.drive_file, "other bytes");
        world.engine.poll().await.unwrap();
        world.engine.run_next("worker-b").await.unwrap();
        rewrite(&world.fake, &world.drive_file, U);
        held.release();
    };
    tokio::join!(push, other);
    u_was_sighted_with_other_bytes(&world).await;
});

// The overtaken worker's complete listing, without U, is stored while the other
// one waits to move the pair.
both!(d1_a_stale_workers_traversal_counts_against_u, |shared| {
    let world = World::single(shared).await;
    world.fake.state().page_size = 100;
    omitted_once(&world).await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    // At linking none, then the baseline's listing, then the first after U.
    let (old, listed) = world.held("answer list revisions", 1).await;
    let (new, proving) = world.held("stored a traversal", 0).await;
    let first = async { old.run_next("worker-a").await.unwrap() };
    let second = async {
        listed.reached().await;
        world.fake.state().hidden.clear();
        world.clock.advance(200_000);
        new.run_next("worker-b").await.unwrap()
    };
    let order = async {
        proving.reached().await;
        // Moving the pair starts with the file's head.
        let mut head = world.base.pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM file_heads WHERE file_id=$1 FOR UPDATE")
            .bind(&world.file)
            .execute(&mut *head)
            .await
            .unwrap();
        proving.release();
        world.blocked().await;
        listed.release();
        let stored =
            "SELECT t.id::text FROM drive_traversals t JOIN drive_pushes p USING (operation)
                      WHERE p.link_id=$1";
        world.until(stored, |rows| rows.len() == 2).await;
        head.commit().await.unwrap();
    };
    tokio::join!(first, second, order);
    u_is_ambiguous(&world).await;
});

// A page that shows the edit is fetched while the chunk is on its way, and
// written down once the pair is at U.
both!(
    o1_a_page_recorded_after_the_pair_moved_is_owed_at_once,
    |shared| {
        let world = World::single(shared).await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (first, sending) = world.held("call final chunk", 0).await;
        let (second, fetched) = world.held("answer list changes", 0).await;
        let push = async {
            first.run_next("worker-a").await.unwrap();
            fetched.release();
        };
        let other = async {
            sending.reached().await;
            let edit = world.fake.edit(&world.drive_file, &pdf(X));
            world.fake.hide(&edit);
            // Nor does the read beside the chunk see it.
            let failed = Effect::Fail(Failure::Server);
            world.fake.fault(Kind::Head, 0, failed);
            second.poll().await.unwrap();
            let drain = async { second.run_next("worker-b").await.unwrap() };
            let order = async {
                fetched.reached().await;
                sending.release();
            };
            tokio::join!(drain, order);
            edit
        };
        let ((), edit) = tokio::join!(push, other);
        assert!(
            owed_by_name(&world, &edit).await,
            "{:?}",
            world.status().await
        );
        world.run().await;
        world.check().await;
    }
);

// E2 puts X below the pair by now, but it was our own write that went over it.
both!(
    r12_a_head_inside_one_of_our_pushes_is_captured_however_old,
    |shared| {
        let world = World::single(shared).await;
        let p = world.status().await.revision;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::Before, move |fake| {
            let edit = fake.edit(&file, &pdf(X));
            fake.hide(&edit);
        });
        world.push(U).await;
        let (edit, version) = world.fake.state().files[&world.drive_file].past[1].clone();
        world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
        world.sync().await;
        assert!(world.owed().await.is_empty(), "Drive never showed it");
        // A late entry shows the state at that change (A9).
        world.fake.report(&world.drive_file, &edit, version);
        world.sync().await;
        // Its version proves its place, so there is nothing to doubt.
        world
            .recovered(&edit, p, &["G1 a listing left it out"])
            .await;
        assert_eq!(world.status().await.state, LinkState::Active);
        world.check().await;
    }
);

/// Drive lists an edit and never shows it as head, with this time.
async fn listed_only(world: &World, time: &str) -> String {
    let old = world.fake.edit_timed(&world.drive_file, &pdf(X), time);
    let mut state = world.fake.state();
    let file = state.files.get_mut(&world.drive_file).unwrap();
    // As it would be had the edit come before the head.
    let last = file.revisions.len() - 1;
    file.revisions.swap(last - 1, last);
    file.past.pop();
    file.version = file.past.last().unwrap().1;
    state.logs.clear();
    old
}

/// Drive refuses the next pin, so nothing can be captured.
fn no_pin(world: &World) {
    let refused = Effect::Fail(Failure::Refused);
    world.fake.fault(Kind::Pin, 0, refused);
}

// R23: nothing is unexplained here, and yet P is not head any more.
both!(
    r23_a_known_revision_that_is_head_again_stops_the_send,
    |shared| {
        let world = World::single(shared).await;
        let original = world.fake.head_of(&world.drive_file);
        world.fake.edit(&world.drive_file, &pdf(X));
        world.sync().await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let (worker, held) = world.held("recorded the pre-check", 0).await;
        let push = async { worker.run_next("worker-a").await.unwrap() };
        let other = async {
            held.reached().await;
            let version = world.fake.state().files[&world.drive_file].version;
            world.fake.report(&world.drive_file, &original, version + 2);
            world.engine.poll().await.unwrap();
            world.engine.run_next("worker-b").await.unwrap();
            held.release();
        };
        tokio::join!(push, other);
        assert_eq!(world.fake.calls(Kind::Final), 0);
    }
);

// Every head read after the commit is stale, so an edit made after U cannot be
// told from one that U went over. The pull that brings it leaves nothing owed.
both!(
    r12_an_interval_closes_once_its_candidates_are_imported,
    |shared| {
        let world = World::single(shared).await;
        let file = world.drive_file.clone();
        world.when(Kind::Final, Side::After, move |fake| {
            fake.edit(&file, &pdf(X));
            for _ in 0..3 {
                fake.fault(Kind::Head, 0, Effect::Stale(1));
            }
        });
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        world.engine.run_next("worker-a").await.unwrap();
        assert_eq!(world.owed().await, ["interval"]);
        assert_eq!(world.status().await.state, LinkState::Blocked);
        world.sync().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Active, "{status:?}");
        assert!(status.owed.is_empty());
        assert_eq!(world.head_bytes().await, pdf(X));
        world.check().await;
    }
);

// push -> pull -> push ends: the pull settles what stopped the push, for good
// if time puts it before the pair, else until it or something later is imported.
both!(
    r12_a_listed_revision_with_a_later_time_blocks_whatever_the_version,
    |shared| {
        let world = World::single(shared).await;
        let extra = listed_only(&world, "2099-12-31T23:59:59.999Z").await;
        no_pin(&world);
        let save = world.push(U).await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        assert_eq!(world.fake.calls(Kind::Final), 0);
        assert!(owed_by_name(&world, &extra).await);
        // Any change moves the version. The read that names P may still be stale.
        world.fake.touch(&world.drive_file);
        world.sync().await;
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        assert_ne!(status.revision, save);
        assert_eq!(world.gaps_of(&extra).await, ["G3 pin denied or failed"]);
        world.check().await;
    }
);

// With its bytes in the log nothing is lost by going over it (decision 2).
both!(
    r12_a_captured_revision_blocks_nothing_whatever_its_time,
    |shared| {
        let world = World::single(shared).await;
        let p = world.status().await.revision;
        let extra = listed_only(&world, "2099-12-31T23:59:59.999Z").await;
        let save = world.push(U).await;
        world
            .recovered(&extra, p, &["G7 ambiguous placement"])
            .await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, save));
        world.check().await;
    }
);

// So is it once Drive has said again and again that the revision is gone, since a
// head is never deleted.
/// Three requests in a row met a copy of Drive that hadn't heard of the edit, so it counts as gone.
/// Listings show it again from here on. The save that waited for it has not been sent.
async fn gone_and_back(world: &World) -> String {
    let extra = listed_only(world, "2099-12-31T23:59:59.999Z").await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    for _ in 0..2 {
        world.engine.run_next("worker-a").await.unwrap();
    }
    assert_eq!(world.status().await.state, LinkState::Blocked);
    world.fake.hide(&extra);
    {
        let mut state = world.fake.state();
        let file = state.files.get_mut(&world.drive_file).unwrap();
        let there = file.revisions.iter_mut().find(|r| r.id == extra);
        there.unwrap().unknown_left = 3;
    }
    for _ in 0..100 {
        if world.texts(LOST).await == ["G2"] {
            break;
        }
        world.engine.schedule().await.unwrap();
        let ran = world.engine.run_next("worker-a").await.unwrap();
        if ran.is_none() {
            let next = world.engine.next_due().await.unwrap();
            let wait = next.expect("it is asked for again") - world.clock.now();
            world.clock.advance(wait.max(0));
        }
    }
    assert_eq!(world.texts(LOST).await, ["G2"]);
    assert_eq!(world.fake.calls(Kind::Final), 0);
    world.clock.advance(1_000);
    world.fake.list_everything();
    extra
}

both!(r12_a_version_that_comes_back_is_kept_first, |shared| {
    let world = World::single(shared).await;
    let extra = gone_and_back(&world).await;
    world.run().await;
    let capture = world.capture_of(&extra).await;
    assert_eq!(world.bytes(capture.revision).await, pdf(X));
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    world.check().await;
});

/// Somebody writes between an upload's first send, of which Drive took a part, and the one that goes
/// on after `wait`. The first send could know nothing of that edit. The second one could, and is
/// judged by that.
async fn goes_on_over_a_new_edit(wait: i64) {
    let shape = Shape {
        bug: Some(Planted::ResumeUnchecked),
        chunk: 4096,
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    let (file, clock) = (world.drive_file.clone(), world.clock.clone());
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    world.when(Kind::Final, Side::After, move |fake| {
        clock.advance(wait);
        fake.edit(&file, &pdf(X));
    });
    world.push(U).await;
    world.fake.clear_hook();
    assert_eq!(world.fake.calls(Kind::Final), 2, "the bug is not planted");
    let times = world.texts(SEND_TIMES).await.len();
    assert_eq!(times, if wait == 0 { 1 } else { 2 }, "other times");
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    let judged = check::invariants(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("went over it"), "{why}");
}

const SEND_TIMES: &str = "SELECT DISTINCT w.sent_at::text FROM drive_windows w
    JOIN drive_pushes p USING (operation) WHERE p.link_id=$1 AND w.sent_at IS NOT NULL";

#[tokio::test]
async fn catches_going_on_with_an_upload_over_a_new_edit() {
    goes_on_over_a_new_edit(1_000).await;
}

/// The clock stands still while nobody waits, so both sends have the same time.
#[tokio::test]
async fn catches_going_on_over_a_new_edit_in_the_same_millisecond() {
    goes_on_over_a_new_edit(0).await;
}

/// The gap that said it was gone is still there, and excuses nothing any more.
#[tokio::test]
async fn catches_going_over_a_version_that_came_back() {
    let shape = Shape {
        bug: Some(Planted::StillGone),
        chunk: 4096,
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    let extra = gone_and_back(&world).await;
    world.run().await;
    assert_eq!(world.texts(LOST).await, ["G2"], "the bug is not planted");
    assert_eq!(world.fake.calls(Kind::Final), 1, "nothing went over it");
    let judged = check::invariants(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.starts_with(&extra), "{why}");
}

// Every attempt has to say so. One such answer after failures of another kind may come from a copy
// that has not heard of the revision, while it is the head.
both!(
    r12_one_not_found_after_other_failures_leaves_the_doubt,
    |shared| {
        let world = World::single(shared).await;
        let extra = listed_only(&world, "2099-12-31T23:59:59.999Z").await;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        for _ in 0..2 {
            world.engine.run_next("worker-a").await.unwrap();
        }
        assert_eq!(world.status().await.state, LinkState::Blocked);
        // Listings leave it out from here on, so nothing says that it is there.
        world.fake.hide(&extra);
        // Two attempts, each with five retries.
        for _ in 0..12 {
            let failed = Effect::Fail(Failure::Server);
            world.fake.fault(Kind::Revision, 0, failed);
        }
        let missing = Effect::Fail(Failure::NotFound);
        world.fake.fault(Kind::Revision, 0, missing);
        world.run().await;
        assert!(world.fake.state().faults.is_empty(), "all were met");
        assert_eq!(
            world.gaps_of(&extra).await,
            ["G3 Drive gave no clear answer about it"]
        );
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        assert_eq!(world.fake.calls(Kind::Final), 0, "nothing goes over it");
        // An editor tries again, and this time it can be had.
        world.engine.retry(&world.mira, &world.link).await.unwrap();
        world.run().await;
        assert_eq!(
            world.bytes(world.capture_of(&extra).await.revision).await,
            pdf(X)
        );
        assert_eq!(world.status().await.state, LinkState::Active);
    }
);

// The history is read every hour once Aulora has written, and mostly it is what it was.
both!(an_unchanged_history_is_written_down_once, |shared| {
    let world = World::single(shared).await;
    world.push(U).await;
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    let rows = "SELECT count(*) FROM drive_observations
                WHERE link_id=$1 AND source='snapshot' AND version IS NULL";
    let (before, lists) = (world.count(rows).await, world.fake.calls(Kind::List));
    for _ in 0..24 {
        world.clock.advance(61 * MINUTE);
        world.sync().await;
    }
    assert!(world.fake.calls(Kind::List) >= lists + 24, "it is read");
    assert_eq!(world.count(rows).await, before);
    // Whatever is new about a revision is written, and what is read of it once more isn't.
    let first = world.fake.revisions_of(&world.drive_file)[0].clone();
    world.fake.pin(&world.drive_file, &first);
    for _ in 0..3 {
        world.clock.advance(61 * MINUTE);
        world.sync().await;
    }
    assert_eq!(world.count(rows).await, before + 1);
    // The proof of the next upload rests on the same facts.
    let next = world.push("synthetic-U2").await;
    let status = world.status().await;
    assert_eq!((status.state, status.revision), (LinkState::Active, next));
    world.check().await;
});

both!(r12_a_revision_that_is_gone_blocks_nothing, |shared| {
    let world = World::single(shared).await;
    let extra = listed_only(&world, "2099-12-31T23:59:59.999Z").await;
    world.save(&pdf(U)).await;
    world.engine.schedule().await.unwrap();
    // The push stops, and a pull leaves it behind.
    for _ in 0..2 {
        world.engine.run_next("worker-a").await.unwrap();
    }
    assert_eq!(world.status().await.state, LinkState::Blocked);
    world.fake.purge(&world.drive_file, &extra);
    let start = world.clock.now();
    world.run().await;
    assert!(
        world.clock.now() - start >= 11 * MINUTE,
        "asked three times"
    );
    let gaps = world.gaps_of(&extra).await;
    assert!(
        gaps.contains(&"G2 Drive no longer has it".into()),
        "{gaps:?}"
    );
    assert_eq!(world.status().await.state, LinkState::Active);
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    world.check().await;
});

both!(
    r12_a_later_save_in_drive_lifts_the_block_and_the_gap_stays,
    |shared| {
        let world = World::single(shared).await;
        world.push(U).await;
        let soon = rfc3339(world.clock.now() + MINUTE);
        let extra = listed_only(&world, &soon).await;
        no_pin(&world);
        world.clock.advance(61 * MINUTE);
        world.sync().await;
        assert_eq!(world.status().await.state, LinkState::Blocked);
        world.fake.edit(&world.drive_file, &pdf("synthetic-later"));
        world.sync().await;
        let next = world.push("synthetic-U2").await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, next));
        assert!(!owed_by_name(&world, &extra).await, "it is no newer now");
        assert_eq!(world.gaps_of(&extra).await, ["G3 pin denied or failed"]);
    }
);

/// A rename moves the version just before an edit, and every head read since is one
/// change behind: P, at a version nobody had seen when the edit was listed. The edit
/// cannot be captured, and from then on Drive's listing leaves it out. Runs until the
/// gap is on record, and gives the edit.
async fn lost_behind_a_stale_head(world: &World) -> String {
    world.fake.state().changes_lag_ms = 30 * MINUTE;
    no_pin(world);
    let (file, listed) = (world.drive_file.clone(), AtomicBool::new(false));
    world.fake.set_hook(move |fake, kind, side| {
        match (kind, side) {
            (Kind::List, Side::Before) if !listed.swap(true, SeqCst) => {
                fake.touch(&file);
                fake.edit(&file, &pdf(X));
                for _ in 0..100 {
                    fake.fault(Kind::Head, 0, Effect::Stale(1));
                }
            }
            // Seen once more, it would be owed again, whatever became of it.
            (Kind::Pin, Side::Before) => fake.hide(&fake.head_of(&file)),
            // No push may get this far. For one that does, the past is over.
            (Kind::Final, Side::Before) => fake.state().faults.clear(),
            _ => {}
        }
    });
    world.save(&pdf(U)).await;
    for _ in 0..100 {
        if !world.gaps().await.is_empty() {
            break;
        }
        world.engine.schedule().await.unwrap();
        let ran = world.engine.run_next("worker-a").await.unwrap();
        if ran.is_none() {
            let next = world.engine.next_due().await.unwrap();
            let wait = next.expect("the edit is still to be captured") - world.clock.now();
            world.clock.advance(wait.max(0));
        }
    }
    let edit = world.fake.revisions_of(&world.drive_file)[1].clone();
    assert_eq!(world.gaps_of(&edit).await, ["G3 pin denied or failed"]);
    assert_eq!(world.fake.calls(Kind::Final), 0, "nothing was sent so far");
    edit
}

/// What the ledger says ended the attempts at a revision.
const LOST: &str = "SELECT lost FROM drive_revisions WHERE link_id=$1 AND lost IS NOT NULL";

both!(
    r12_a_stale_read_at_a_higher_version_does_not_clear_a_listed_edit,
    |shared| {
        let world = World::single(shared).await;
        let edit = lost_behind_a_stale_head(&world).await;
        assert_eq!(world.texts(LOST).await, ["G3"]);
        world.run().await;
        assert_eq!(world.fake.calls(Kind::Final), 0, "Drive's head is the edit");
        let status = world.status().await;
        assert_eq!(status.state, LinkState::Blocked, "{status:?}");
        world.check().await;
        world.fake.state().faults.clear();
        world.fake.settle();
        world.clock.advance(61 * MINUTE);
        world.sync().await;
        assert!(imported(&world, &edit).await, "{:?}", world.status().await);
        world.check().await;
    }
);

// The same history, with a gap taken for the end of the doubt: the planted line has
// written G2 beside a gap that says G3, and a push goes over the edit.
#[tokio::test]
async fn catches_going_over_a_revision_that_could_not_be_captured() {
    let shape = Shape {
        bug: Some(Planted::GapEndsDoubt),
        chunk: 4096,
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    lost_behind_a_stale_head(&world).await;
    assert_eq!(world.texts(LOST).await, ["G2"], "the bug is not planted");
    world.run().await;
    assert_eq!(world.fake.calls(Kind::Final), 1, "nothing went over it");
    let judged = check::invariants(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("went over it"), "{why}");
}

both!(
    r12_a_listed_revision_with_an_earlier_time_costs_one_pull,
    |shared| {
        let world = World::single(shared).await;
        let p = world.status().await.revision;
        let extra = listed_only(&world, "2020-01-01T00:00:00.000Z").await;
        let save = world.push(U).await;
        let status = world.status().await;
        assert_eq!((status.state, status.revision), (LinkState::Active, save));
        assert_eq!(world.fake.calls(Kind::StartUpload), 2);
        world
            .recovered(&extra, p, &["G7 ambiguous placement"])
            .await;
    }
);

// The times are not needed for what is there when the file is linked.
both!(r12_history_at_linking_is_explained, |shared| {
    let shape = Shape {
        shared,
        chunk: 4096,
        ..Shape::default()
    };
    let world = World::prepared(Base::new().await, shape, |fake| {
        let file = fake.state().files.keys().next().unwrap().clone();
        fake.edit(&file, &pdf("synthetic-P2"));
        fake.edit_timed(&file, &pdf("synthetic-P3"), "2098-01-01T00:00:00Z");
        // After the head by its own time: not taken for history.
        let odd = fake.state().files[&file].revisions[1].id.clone();
        let mut state = fake.state();
        let revisions = &mut state.files.get_mut(&file).unwrap().revisions;
        let odd = revisions.iter_mut().find(|r| r.id == odd).unwrap();
        odd.modified = "2099-01-01T00:00:00Z".into();
    })
    .await;
    let odd = world.fake.revisions_of(&world.drive_file)[1].clone();
    let owed = world.status().await.owed;
    assert_eq!(owed.len(), 1);
    assert_eq!(owed[0].1, odd);
});

// The first attempt to link is shown an edit as head and starts over. Every
// answer after that comes from a copy that has not seen it.
async fn abandoned_attempt(shared: bool, listed: bool) {
    let shape = Shape {
        shared,
        chunk: 4096,
        ..Shape::default()
    };
    let world = World::prepared(Base::new().await, shape, |fake| {
        let file = fake.state().files.keys().next().unwrap().clone();
        fake.state().changes_lag_ms = 30 * MINUTE;
        fake.fault(Kind::Head, 2, Effect::Stale(1));
        for _ in 0..12 {
            fake.fault(Kind::Head, 0, Effect::Stale(1));
        }
        let downloads = AtomicU32::new(0);
        fake.set_hook(move |fake, kind, side| {
            if kind != Kind::Download {
                return;
            }
            match (side, downloads.fetch_add(1, SeqCst)) {
                (Side::Before, 0) => {
                    // As long as P, which is what the download allows.
                    let bytes = pdf("synthetic-X");
                    let edit = fake.edit_timed(&file, &bytes, "2020-01-01T00:00:00.000Z");
                    if !listed {
                        fake.hide(&edit);
                    }
                }
                // The old copy serves the old bytes too.
                (_, 2 | 3) => {
                    let mut state = fake.state();
                    state.files.get_mut(&file).unwrap().revisions.swap(0, 1);
                }
                _ => {}
            }
        });
    })
    .await;
    world.fake.clear_hook();
    let edit = world.fake.revisions_of(&world.drive_file)[1].clone();
    assert!(owed_by_name(&world, &edit).await);
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 0, "it was seen as head");
    world.fake.state().faults.clear();
    world.fake.settle();
    world.fake.list_everything();
    world.clock.advance(61 * MINUTE);
    world.sync().await;
    assert!(imported(&world, &edit).await, "{:?}", world.status().await);
    world.check().await;
}

both!(
    r12_what_an_abandoned_attempt_to_link_saw_is_kept,
    |shared| {
        abandoned_attempt(shared, false).await;
    }
);

// Its client gave it a time before the original's.
both!(r12_a_head_seen_while_linking_is_not_history, |shared| {
    abandoned_attempt(shared, true).await;
});
