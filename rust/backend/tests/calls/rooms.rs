//! LiveKit and the database fall apart in every way, and find together again.
use crate::{
    livekit::SECRET,
    world::{MINUTE, Person, SECOND, World, event, id, users},
};
use aulora_api::{Id, access::TimeOut, calls::*};
use serde_json::json;

fn room(call: &Id) -> String {
    format!("w_{call}_1")
}

fn leave(call: &Id, generation: i64) -> LeaveCall {
    LeaveCall {
        call: call.clone(),
        generation,
    }
}

async fn two(world: &World) -> (Person, Person, Id) {
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, _, _) = world.arrive(&mira, "voice").await;
    world.arrive(&theo, "voice").await;
    world.jobs().await;
    (mira, theo, call)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_counts_only_with_our_signature_and_only_as_a_hint() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, _, call) = two(&world).await;
    let left = event("participant_left", &room(&call), "theo#2");
    let before = world.livekit.count("ListParticipants");
    // Forged, unsigned, for another body, or too old.
    assert_eq!(world.hook(&left, "another-secret").await, 401);
    assert_eq!(world.post(&left.to_string(), "").await, 401);
    let now = world.server.now();
    let other = crate::livekit::signature(SECRET, "{}", now);
    assert_eq!(world.post(&left.to_string(), &other).await, 401);
    let old = crate::livekit::signature(SECRET, &left.to_string(), now - 10 * MINUTE);
    assert_eq!(world.post(&left.to_string(), &old).await, 401);
    world.jobs().await;
    assert_eq!(world.livekit.count("ListParticipants"), before);

    // Theo is there. That someone once left, said again or in the wrong order,
    // doesn't change it.
    let joined = event("participant_joined", &room(&call), "theo#2");
    for notice in [&joined, &left, &left, &joined, &left] {
        assert_eq!(world.hook(notice, SECRET).await, 200);
    }
    world.jobs().await;
    world.pass(2 * MINUTE).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira", "theo"]);
    // Many webhooks at once are one look.
    let before = world.livekit.count("ListParticipants");
    for _ in 0..10 {
        world.hook(&left, SECRET).await;
    }
    world.jobs().await;
    assert_eq!(world.livekit.count("ListParticipants"), before + 1);

    // What isn't ours, or isn't about people, asks for nothing.
    let foreign = event("participant_joined", "x_call_1", "a#1");
    let track = event("track_published", &room(&call), "theo#2");
    for notice in [&foreign, &track, &json!({"event": "egress_started"})] {
        assert_eq!(world.hook(notice, SECRET).await, 200);
    }
    let jobs = "SELECT count(*) FROM jobs WHERE kind = 'calls.room'";
    assert_eq!(world.count(jobs).await, 0);
    assert_eq!(world.hook(&json!("event"), SECRET).await, 400);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crashed_app_loses_its_seat_without_any_webhook() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    world.livekit.lose("theo#2");
    // They have a minute to come back, with a new grant for the same seat.
    world.pass(50 * SECOND).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira", "theo"]);
    world.connect(&theo, &call, 2).await;
    world.pass(2 * MINUTE).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira", "theo"]);
    world.livekit.lose("theo#2");
    world.pass(150 * SECOND).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!(users(&seen), ["mira"]);
    assert!(seen.alone_deadline.is_some());
    // The last one goes too, and nothing is left on either side.
    world.livekit.lose("mira#1");
    world.pass(150 * SECOND).await;
    let ended = world.see(&mira, &call).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Finished));
    assert!(world.livekit.rooms().is_empty());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_seat_that_never_connects_is_freed() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, sam) = (world.person("mira").await, world.person("sam").await);
    let (call, _, _) = world.arrive(&mira, "voice").await;
    world.join(&sam, &call).await;
    world.pass(MINUTE).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira", "sam"]);
    world.pass(MINUTE).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rooms_and_people_without_a_call_are_shut_out() {
    let Some(world) = World::new().await else {
        return;
    };
    let (_, _, call) = two(&world).await;
    // A room of a call that is gone, and those of two neighbors.
    for name in ["w_old_1", "x_other_1", "call_1x"] {
        world.livekit.open(name);
    }
    world.pass(MINUTE).await;
    let rooms = [room(&call), "x_other_1".into(), "call_1x".into()];
    let mut left = world.livekit.rooms();
    left.sort();
    let mut rooms = rooms.to_vec();
    rooms.sort();
    assert_eq!(left, rooms);
    // The database lost a seat, as after a restored backup.
    world
        .sql("DELETE FROM call_seats WHERE user_id = 'theo'")
        .await;
    world.pass(MINUTE).await;
    assert_eq!(world.livekit.people(), ["mira#1"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_eviction_survives_an_outage_and_a_restart() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let token = world.connect(&theo, &call, 2).await;
    world.livekit.set_down(true);
    world.run(&theo, &leave(&call, 2)).await.unwrap();
    world.pass(2 * MINUTE).await;
    assert_eq!(world.livekit.people(), ["mira#1", "theo#2"]);
    // As after its last try.
    world
        .sql("UPDATE jobs SET state = 'dead' WHERE kind = 'calls.room'")
        .await;
    world.livekit.set_down(false);
    // This process stopped. Another one goes on.
    world.server.advance(30 * SECOND);
    world.jobs_of(&world.other).await;
    assert_eq!(world.livekit.people(), ["mira#1"]);
    assert!(!world.livekit.connect(&token));
    assert_eq!(users(&world.see(&mira, &call).await), ["mira"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_livekit_calls_end_after_five_minutes_and_work_again_later() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, _, call) = two(&world).await;
    assert!(!world.see(&mira, &call).await.report);
    world.livekit.set_down(true);
    world.pass(4 * MINUTE).await;
    // Their apps were asked, and none of them answered.
    let seen = world.see(&mira, &call).await;
    assert_eq!((seen.status, seen.report), (CallStatus::Active, true));
    world.pass(2 * MINUTE).await;
    let ended = world.see(&mira, &call).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Lost));
    // An outage of an hour doesn't stop the periodic job for good.
    world.pass(60 * MINUTE).await;
    let dead = "SELECT count(*) FROM jobs WHERE kind = 'calls.sweep' AND state = 'dead'";
    assert_eq!(world.count(dead).await, 0);
    world.livekit.set_down(false);
    world.pass(MINUTE).await;
    assert!(world.livekit.rooms().is_empty());
    let (call, _, _) = world.arrive(&mira, "voice").await;
    world.pass(MINUTE).await;
    assert_eq!(users(&world.see(&mira, &call).await), ["mira"]);
    world.close().await;
}

/// Every connected app says so once a minute.
async fn report_for(world: &World, minutes: i64, people: &[(&Person, i64)], call: &Id) {
    for _ in 0..minutes {
        for (person, generation) in people {
            let report = ReportConnected {
                call: call.clone(),
                generation: *generation,
            };
            let state = world.run(person, &report).await.unwrap();
            assert_eq!(state, SeatState::Held);
        }
        world.pass(MINUTE).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_goes_on_while_its_apps_still_reach_livekit() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let sam = world.person("sam").await;
    world.arrive(&sam, "voice").await;
    // Nobody was asked, so nothing is written.
    report_for(&world, 1, &[(&mira, 1)], &call).await;
    let reported = "SELECT count(*) FROM call_seats WHERE reported_at IS NOT NULL";
    assert_eq!(world.count(reported).await, 0);

    // Only this server is cut off. Theo's app crashed as well.
    world.livekit.set_down(true);
    report_for(&world, 20, &[(&mira, 1), (&sam, 3)], &call).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!((seen.status, seen.report), (CallStatus::Active, true));
    assert_eq!(users(&seen), ["mira", "sam"]);
    let late = ReportConnected {
        call: call.clone(),
        generation: 2,
    };
    assert_eq!(world.run(&theo, &late).await.unwrap(), SeatState::Gone);

    world.livekit.set_down(false);
    world.pass(MINUTE).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!((users(&seen), seen.report), (vec!["mira", "sam"], false));
    assert_eq!(world.livekit.people(), ["mira#1", "sam#3"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn during_an_outage_the_others_leave_a_banned_person_behind() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let (sam, owner) = (world.person("sam").await, world.person("owner").await);
    world.arrive(&sam, "voice").await;
    world.livekit.set_down(true);
    // Someone who just leaves isn't a reason to move.
    world.run(&sam, &leave(&call, 3)).await.unwrap();
    world.pass(MINUTE).await;
    assert_eq!(world.see(&mira, &call).await.room, 1);
    let time_out = TimeOut {
        user: id("theo"),
        duration_ms: Some(60 * MINUTE),
    };
    world.join(&sam, &call).await;
    world.run(&owner, &time_out).await.unwrap();
    // LiveKit still has them in the old room.
    world.pass(MINUTE).await;
    assert!(world.livekit.people().contains(&"theo#2".to_owned()));
    let seen = world.see(&mira, &call).await;
    assert_eq!((users(&seen), seen.room), (vec!["mira", "sam"], 2));
    // The others get in without the server's help, and only they.
    world.connect(&mira, &call, 1).await;
    world.connect(&sam, &call, 4).await;
    let refused = world.grant(&theo, &call, 2).await.unwrap();
    assert_eq!(refused, Granted::Gone);
    world.livekit.set_down(false);
    world.pass(MINUTE).await;
    assert_eq!(world.livekit.rooms(), [format!("w_{call}_2")]);
    assert_eq!(world.livekit.people(), ["mira#1", "sam#4"]);
    assert_eq!(world.see(&mira, &call).await.room, 2);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_others_leave_even_if_livekit_only_fails_to_put_someone_out() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let (sam, owner) = (world.person("sam").await, world.person("owner").await);
    world.arrive(&sam, "voice").await;
    // It answers everything else, so nothing looks like an outage.
    world.livekit.set_broken(&["RemoveParticipant"]);
    let time_out = TimeOut {
        user: id("theo"),
        duration_ms: Some(60 * MINUTE),
    };
    world.run(&owner, &time_out).await.unwrap();
    world.pass(MINUTE).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!((seen.room, seen.report), (2, false));
    let refused = world.grant(&theo, &call, 2).await.unwrap();
    assert_eq!(refused, Granted::Gone);
    world.connect(&mira, &call, 1).await;
    world.connect(&sam, &call, 3).await;
    // The old room is closed all the same, with whoever was still in it.
    assert_eq!(world.livekit.rooms(), [format!("w_{call}_2")]);
    assert_eq!(world.livekit.people(), ["mira#1", "sam#3"]);

    // Whoever leaves by themselves and is still there after that is no better.
    world.run(&sam, &leave(&call, 3)).await.unwrap();
    world.pass(MINUTE).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!((users(&seen), seen.room), (vec!["mira"], 3));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_eviction_that_never_worked_is_kept_for_as_long_as_the_call() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let sam = world.person("sam").await;
    world.arrive(&sam, "voice").await;
    world.livekit.set_down(true);
    world.run(&theo, &leave(&call, 2)).await.unwrap();
    // Longer than any token lasts. Whoever is connected needs none.
    report_for(&world, 14, &[(&mira, 1), (&sam, 3)], &call).await;
    let open = "SELECT count(*) FROM call_evictions WHERE done_at IS NULL";
    assert_eq!(world.count(open).await, 1);
    world.livekit.set_down(false);
    world.pass(MINUTE).await;
    assert_eq!(world.livekit.people(), ["mira#1", "sam#3"]);
    assert_eq!(world.count(open).await, 0);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_livekit_learns_again_whom_to_refuse() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let token = world.connect(&theo, &call, 2).await;
    world.run(&theo, &leave(&call, 2)).await.unwrap();
    world.jobs().await;
    assert!(!world.livekit.connect(&token));
    world.livekit.restart();
    // Mira's app comes back first, which opens the room.
    world.connect(&mira, &call, 1).await;
    let started = event("room_started", &room(&call), "");
    assert_eq!(world.hook(&started, SECRET).await, 200);
    world.jobs().await;
    assert!(!world.livekit.connect(&token));
    // If the old token was faster than that, the next look puts them out.
    world.livekit.restart();
    assert!(world.livekit.connect(&token));
    world.connect(&mira, &call, 1).await;
    world.hook(&started, SECRET).await;
    world.jobs().await;
    assert_eq!(world.livekit.people(), ["mira#1"]);
    assert_eq!(world.see(&mira, &call).await.room, 1);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn if_old_tokens_still_work_the_others_move_to_a_new_room() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo, call) = two(&world).await;
    let token = world.connect(&theo, &call, 2).await;
    world.livekit.set_forgetful(true);
    world.run(&theo, &leave(&call, 2)).await.unwrap();
    world.jobs().await;
    assert_eq!(world.livekit.people(), ["mira#1"]);
    // Someone without a seat keeps coming back.
    let mut tries = 0;
    while world.see(&mira, &call).await.room == 1 {
        world.livekit.connect(&token);
        world.pass(2 * SECOND).await;
        tries += 1;
        assert!(tries < 30, "they are still in the same room");
    }
    let seen = world.see(&mira, &call).await;
    assert_eq!(seen.room, 2);
    // Mira follows with the same seat, before the old room closes.
    assert!(world.livekit.people().contains(&"mira#1".to_owned()));
    world.livekit.lose("mira#1");
    world.connect(&mira, &call, 1).await;
    world.livekit.connect(&token);
    let left = event("participant_left", &room(&call), "mira#1");
    world.hook(&left, SECRET).await;
    world.pass(30 * SECOND).await;
    assert_eq!(world.livekit.rooms(), [format!("w_{call}_2")]);
    assert_eq!(world.livekit.people(), ["mira#1"]);
    assert_eq!(users(&world.see(&mira, &call).await), ["mira"]);
    assert_eq!(world.see(&mira, &call).await.room, 2);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deadline_that_two_processes_see_ends_a_call_once() {
    let Some(world) = World::new().await else {
        return;
    };
    let mira = world.person("mira").await;
    let (call, _, _) = world.arrive(&mira, "voice").await;
    world.server.advance(6 * MINUTE);
    // The sweep of one and the deadline of the other.
    tokio::join!(world.jobs(), world.jobs_of(&world.other));
    let ended = world.see(&mira, &call).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Alone));
    let events = format!(
        "SELECT count(*) FROM stream_events WHERE stream = 'calls' AND data->>'id' = '{call}'"
    );
    // Its start and its end.
    assert_eq!(world.count(&events).await, 2);
    assert_eq!(id("mira"), ended.initiator);
    world.close().await;
}
