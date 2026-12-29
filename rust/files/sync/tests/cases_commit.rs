//! D16 step 3: K0–K14 and the variants of Ex5, on both drive types.

mod common;

use aulora_drive_sync::LinkState;
use common::{Lie, *};

const U: &str = "synthetic-U";

/// The push committed U once, through one session, and the pair is there.
async fn committed(world: &World) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Active, "{status:?}");
    assert_eq!(status.drive_revision, world.fake.head_of(&world.drive_file));
    assert_eq!(world.fake.head_bytes(&world.drive_file), pdf(U));
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    assert_eq!(world.fake.calls(Kind::StartUpload), 1, "never a restart");
    world.check().await;
}

/// G8: the pair stays, nothing is resent, and it shows.
async fn unproven(world: &World, detail: &str) {
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped, "{status:?}");
    let gaps = world.gaps().await;
    assert!(
        gaps.iter()
            .any(|g| g.starts_with("G8") && g.contains(detail)),
        "{gaps:?}"
    );
    let old = world
        .base
        .files
        .head(&world.mira, &world.file)
        .await
        .unwrap();
    assert_ne!(status.revision, old.id, "the pair must not move");
    let (sent, started) = (
        world.fake.calls(Kind::Final),
        world.fake.calls(Kind::StartUpload),
    );
    world.clock.advance(DAY);
    world.sync().await;
    world.push("synthetic-later").await;
    assert_eq!(world.fake.calls(Kind::Final), sent, "no resend");
    assert_eq!(world.fake.calls(Kind::StartUpload), started, "no new push");
    world.check().await;
}

async fn observed(world: &World, source: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM drive_observations WHERE link_id=$1 AND source=$2")
        .bind(&world.link)
        .bind(source)
        .fetch_one(&world.base.pool)
        .await
        .unwrap()
}

both!(
    k0_a_rate_limited_final_chunk_goes_to_a_status_query,
    |shared| {
        let world = World::new(shared).await;
        world
            .fake
            .fault(Kind::Final, 0, Effect::Fail(Failure::RateLimited));
        world.push(U).await;
        assert!(world.fake.calls(Kind::Status) >= 1);
        committed(&world).await;
    }
);

// R24: the adapter had waited for a place or a token until it was too late, and sent nothing.
both!(a_final_chunk_that_did_not_leave_is_sent_again, |shared| {
    let world = World::new(shared).await;
    let unsent = Effect::Fail(Failure::Unsent);
    world.fake.fault(Kind::Final, 0, unsent);
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 2);
    assert_eq!(world.fake.calls(Kind::Status), 0, "nothing is uncertain");
    committed(&world).await;
});

both!(an_edit_while_the_final_chunk_waits_stops_it, |shared| {
    let world = World::new(shared).await;
    let unsent = Effect::Fail(Failure::Unsent);
    world.fake.fault(Kind::Final, 0, unsent);
    world.edit_when(Kind::Final, Side::Before, "synthetic-B");
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 1);
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert!(world.gaps().await.is_empty());
    let reasons = world.status().await.reasons;
    let diverged = reasons.iter().any(|r| r.starts_with("diverged"));
    assert!(diverged, "{reasons:?}");
    world.check().await;
});

both!(a_resumed_upload_has_to_leave_in_time_too, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    let unsent = Effect::Fail(Failure::Unsent);
    world.fake.fault(Kind::Final, 0, unsent);
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 3);
    committed(&world).await;
});

both!(k1_a_completion_body_and_its_listing_prove_u, |shared| {
    let world = World::new(shared).await;
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Status), 0);
    assert_eq!(observed(&world, "upload_response").await, 1);
    committed(&world).await;
    assert_eq!(world.session_states().await, ["reconciled"]);
});

both!(k2_a_2xx_without_a_body_is_g8, |shared| {
    let world = World::new(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::NoBody);
    world.push(U).await;
    unproven(&world, "U unidentified: no body").await;
});

both!(k2_a_body_naming_another_file_is_g8, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Body(Lie::OtherFile));
    world.push(U).await;
    unproven(&world, "U unidentified: another file").await;
});

both!(k2_a_head_known_at_the_pre_check_is_g8, |shared| {
    let world = World::new(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Body(Lie::OldHead));
    world.push(U).await;
    unproven(&world, "U unidentified: head known before the send").await;
});

both!(k2_a_body_with_other_bytes_is_g8, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Body(Lie::OtherBytes));
    world.push(U).await;
    unproven(&world, "U unidentified: other bytes").await;
});

both!(k3_a_status_reply_proves_u_after_a_lost_one, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 1);
    assert_eq!(observed(&world, "status_query").await, 1);
    committed(&world).await;
});

both!(k4_a_status_reply_without_a_body_is_g8, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    world.fake.fault(Kind::Status, 0, Effect::NoBody);
    world.push(U).await;
    unproven(&world, "U unidentified: no body").await;
});

both!(
    k5_a_308_resumes_after_a_fresh_check_of_the_same_base,
    |shared| {
        let world = World::single(shared).await;
        world
            .fake
            .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
        world.push(U).await;
        assert_eq!(
            world.fake.calls(Kind::Final),
            2,
            "all bytes again on one session"
        );
        let prechecks = "SELECT count(*) FROM drive_windows w JOIN drive_pushes p USING (operation)
                     WHERE p.link_id=$1";
        assert!(
            world.count(prechecks).await >= 2,
            "both pre-checks are recorded"
        );
        // What was there before U is judged by the first send (R2), and whether
        // the named head was, by the last (R1).
        let sends = "SELECT count(*) FROM drive_pushes p WHERE p.link_id=$1
        AND first_sent_seq>=(SELECT min(precheck_seq) FROM drive_windows w
            WHERE w.operation=p.operation AND w.sent_at IS NOT NULL)
        AND last_sent_seq>=(SELECT max(precheck_seq) FROM drive_windows w
            WHERE w.operation=p.operation AND w.sent_at IS NOT NULL)
        AND first_sent_seq<last_sent_seq";
        assert_eq!(world.count(sends).await, 1);
        committed(&world).await;
    }
);

both!(
    the_report_of_windows_tells_a_lost_answer_from_a_time,
    |shared| {
        let world = World::single(shared).await;
        let clock = world.clock.clone();
        world.fake.set_hook(move |_, kind, side| {
            if (kind, side) == (Kind::Final, Side::Before) {
                clock.advance(700);
            }
        });
        world
            .fake
            .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
        world.push(U).await;
        assert_eq!(world.fake.calls(Kind::Final), 2);
        type Line = (
            String,
            Option<i32>,
            i64,
            i64,
            Option<i64>,
            Option<i64>,
            Option<Vec<i64>>,
        );
        let lines: Vec<Line> = sqlx::query_as(include_str!("../upload-windows.sql"))
            .fetch_all(&world.base.pool)
            .await
            .unwrap();
        let [(drive, up_to, sent, missing, median, longest, every)] = &lines[..] else {
            panic!("{lines:?}");
        };
        let expected = if shared { "shared drive" } else { "My Drive" };
        assert_eq!((drive.as_str(), up_to), (expected, &Some(1)));
        assert_eq!((sent, missing), (&2, &1), "the first answer was lost");
        let every = every.as_ref().unwrap();
        assert_eq!(every.len(), 1);
        assert!(every[0] >= 700, "{every:?}");
        assert_eq!((median, longest), (&Some(every[0]), &Some(every[0])));
        committed(&world).await;
    }
);

both!(k5_a_partial_308_resumes_from_the_stated_offset, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(16));
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 2);
    committed(&world).await;
});

both!(k5_a_session_is_resumed_twice_and_no_more, |shared| {
    let world = World::single(shared).await;
    for _ in 0..3 {
        world.fake.fault(Kind::Final, 0, Effect::Accept(4));
    }
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 3);
    let status = world.status().await;
    assert_eq!(
        status.notices,
        ["the upload did not finish after two resumes"]
    );
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert_eq!(world.session_states().await, ["outstanding"]);
    world.check().await;
});

both!(k6_a_308_over_a_new_head_abandons_and_pulls, |shared| {
    let world = World::single(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Fail(Failure::Transport));
    world.edit_when(Kind::Status, Side::After, "synthetic-B");
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Final), 1, "never resumed");
    assert!(world.fake.aulora_writes(&world.drive_file).is_empty());
    assert_eq!(world.session_states().await, ["outstanding"]);
    let status = world.status().await;
    assert!(
        status.reasons.iter().any(|r| r.starts_with("diverged")),
        "{status:?}"
    );
    assert_eq!(world.owed().await, ["delivery"]);
    world.check().await;
});

/// A 308 obtained once nothing could be in flight, and then a 404.
async fn gone_after_a_308(shared: bool, expire_at_once: bool) -> World {
    let mut world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    world.save(&pdf(U)).await;
    assert!(world.die_at("answer final chunk", 0).await);
    if expire_at_once {
        world.fake.expire_sessions();
    }
    world
}

both!(
    k7_a_404_after_a_qualifying_308_reconciles_with_no_gap,
    |shared| {
        let world = gone_after_a_308(shared, false).await;
        // The takeover's status query shows bytes missing long after the send, the
        // fresh check finds a newer save queued, and the next query says 404.
        world.save(&pdf("synthetic-U2")).await;
        world
            .fake
            .fault(Kind::Status, 1, Effect::Fail(Failure::NotFound));
        world.run().await;
        assert_eq!(world.session_states().await[0], "reconciled");
        assert!(world.gaps().await.is_empty());
        assert_eq!(
            world.fake.head_bytes(&world.drive_file),
            pdf("synthetic-U2")
        );
        world.check().await;
    }
);

both!(k7_a_404_after_a_308_in_flight_is_g8, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Accept(8));
    // The 308 comes back at once, while the send could still be in flight, and
    // the fresh check cannot be made.
    world.when(Kind::Final, Side::After, |fake| {
        for _ in 0..4 {
            fake.fault(Kind::Head, 0, Effect::Fail(Failure::Server));
        }
    });
    world.push(U).await;
    assert_eq!(world.session_states().await, ["outstanding"]);
    world.fake.expire_sessions();
    world.engine.retry(&world.mira, &world.link).await.unwrap();
    world.run().await;
    unproven(&world, "completion unknown").await;
});

both!(k7_no_recorded_range_is_no_proof, |shared| {
    let world = gone_after_a_308(shared, true).await;
    world.run().await;
    unproven(&world, "completion unknown: the session is gone").await;
});

both!(k8_a_refused_status_query_is_g8, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    world
        .fake
        .fault(Kind::Status, 0, Effect::Fail(Failure::Refused));
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Status), 1);
    unproven(&world, "the status query was refused").await;
});

both!(k8_status_queries_that_keep_failing_end_in_g8, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    for effect in [Failure::RateLimited, Failure::Server, Failure::Unreadable] {
        world.fake.fault(Kind::Status, 0, Effect::Fail(effect));
    }
    world.push(U).await;
    assert_eq!(
        world.fake.calls(Kind::Status),
        3,
        "two retries are reserved"
    );
    unproven(&world, "status queries kept failing").await;
});

both!(ex5k_rate_limited_status_queries_are_retried, |shared| {
    let world = World::new(shared).await;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    for _ in 0..2 {
        world
            .fake
            .fault(Kind::Status, 0, Effect::Fail(Failure::RateLimited));
    }
    world.push(U).await;
    assert_eq!(world.fake.calls(Kind::Status), 3);
    committed(&world).await;
});

both!(k9_a_named_head_in_no_traversal_is_g8, |shared| {
    let world = World::new(shared).await;
    let file = world.drive_file.clone();
    world.when(Kind::Final, Side::After, move |fake| {
        let head = fake.head_of(&file);
        fake.hide(&head);
    });
    world.push(U).await;
    unproven(&world, "the named head is in no traversal").await;
});

both!(k10_two_unseen_revisions_with_the_bytes_are_g8, |shared| {
    let world = World::new(shared).await;
    world.edit_when(Kind::Final, Side::After, U);
    world.push(U).await;
    unproven(&world, "another unseen revision has the same bytes").await;
});

both!(k11_a_status_reply_naming_a_later_copy_is_g8, |shared| {
    let world = World::new(shared).await;
    world.fake.state().body_names_latest = true;
    world
        .fake
        .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
    world.edit_when(Kind::Final, Side::After, U);
    world.push(U).await;
    unproven(&world, "U identity ambiguous").await;
});

both!(
    k12_a_head_missing_from_one_complete_traversal_is_g8,
    |shared| {
        let world = World::new(shared).await;
        let file = world.drive_file.clone();
        // The first traversal lists U and is unstable; the second omits it.
        let sent = std::sync::atomic::AtomicBool::new(false);
        let listed = std::sync::atomic::AtomicBool::new(false);
        world.fake.set_hook(move |fake, kind, side| {
            use std::sync::atomic::Ordering::SeqCst;
            match (kind, side) {
                (Kind::Final, Side::After) => sent.store(true, SeqCst),
                (Kind::List, Side::After) if sent.load(SeqCst) && !listed.swap(true, SeqCst) => {
                    fake.touch(&file);
                }
                (Kind::List, Side::Before) if listed.load(SeqCst) => {
                    let head = fake.head_of(&file);
                    fake.hide(&head);
                }
                _ => {}
            }
        });
        world.fake.state().page_size = 10;
        world.push(U).await;
        unproven(&world, "missing from a traversal").await;
    }
);

both!(k12_no_complete_traversal_is_g8_not_g7, |shared| {
    let world = World::new(shared).await;
    let broken = std::sync::atomic::AtomicBool::new(false);
    world.fake.set_hook(move |fake, kind, side| {
        use std::sync::atomic::Ordering::SeqCst;
        if (kind, side) == (Kind::Final, Side::After) {
            broken.store(true, SeqCst);
        }
        if (kind, side) == (Kind::List, Side::Before) && broken.load(SeqCst) {
            fake.fault(Kind::List, 0, Effect::Fail(Failure::Server));
        }
    });
    world.push(U).await;
    unproven(&world, "no traversal completed").await;
});

/// U commits, and its reply is still on the way while the head is read.
async fn sighted_in_window(shared: bool) -> World {
    let world = World::new(shared).await;
    world.fake.state().reply_latency_ms = 5000;
    world.push(U).await;
    assert!(observed(&world, "in_window").await >= 2);
    world
}

both!(
    k13_an_in_window_sighting_of_u_is_not_a_late_completion,
    |shared| {
        let world = sighted_in_window(shared).await;
        let head = world.fake.head_of(&world.drive_file);
        let seen = "SELECT count(*) FROM drive_observations WHERE link_id=$1 AND source='in_window'
                AND revision_id=(SELECT pair_drive_revision FROM drive_links WHERE id=$1)";
        assert!(
            world.count(seen).await >= 1,
            "read first, then the reply (Ex5j): {head}"
        );
        assert!(world.gaps().await.is_empty());
        committed(&world).await;
    }
);

both!(k14_a_full_range_is_never_resumed_and_ends_in_g8, |shared| {
    let world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Hold);
    world.save(&pdf(U)).await;
    let start = world.clock.now();
    let ran = world.run().await;
    assert!(ran.len() > 2, "{ran:?}");
    assert!(world.clock.now() - start >= 15 * MINUTE);
    assert!(world.fake.calls(Kind::Status) >= 10, "one a minute");
    assert_eq!(world.fake.calls(Kind::Final), 1, "never resumed");
    unproven(&world, "complete bytes, uncommitted").await;
});

both!(k14_the_next_push_waits_and_a_late_2xx_is_g8, |shared| {
    let mut world = World::single(shared).await;
    world.fake.fault(Kind::Final, 0, Effect::Hold);
    world.save(&pdf(U)).await;
    assert!(world.die_at("call status query", 1).await);
    world.save(&pdf("synthetic-U2")).await;
    world.engine.schedule().await.unwrap();
    assert_eq!(
        world.fake.calls(Kind::StartUpload),
        1,
        "the next push waits"
    );
    world.fake.release_held();
    world.run().await;
    assert_eq!(world.fake.calls(Kind::StartUpload), 1);
    let status = world.status().await;
    assert_eq!(status.state, LinkState::Stopped);
    assert_eq!(world.gaps().await, ["G8 suspected late completion"]);
    assert_eq!(world.owed().await, ["revision"], "U, until its review");
    world.check().await;
});

both!(
    ex5m_full_bytes_are_visible_while_they_are_watched,
    |shared| {
        let mut world = World::single(shared).await;
        world.fake.fault(Kind::Final, 0, Effect::Hold);
        world.save(&pdf(U)).await;
        assert!(world.die_at("call status query", 0).await);
        let status = world.status().await;
        assert_eq!(
            status.notices,
            ["Drive holds every byte but has not committed them"]
        );
        assert_eq!(world.session_states().await, ["outstanding"]);
    }
);
