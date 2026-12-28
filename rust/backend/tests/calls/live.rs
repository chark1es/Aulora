//! The same rules against a real LiveKit, which [`livekit`](crate::livekit) only
//! imitates. CI runs this in a job of its own, with `livekit.yaml` beside this
//! file. `tests/meetings/live.rs` has the cases of meetings and guests.
use crate::{
    livekit::{KEY, SECRET, claims, sign},
    signal::{admin, connect, is_ended, real, take_hooks, token, until},
    world::World,
};
use aulora_api::calls::*;
use serde_json::json;
use std::sync::Arc;

async fn live() -> World {
    let world = World::build(Vec::new, Arc::default(), real).await;
    let world = world.expect("AULORA_TEST_DATABASE_URL isn't set");
    take_hooks(&world).await;
    world
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the LiveKit server of the calls job in CI"]
async fn a_real_livekit_follows_the_same_rules() {
    let world = live().await;
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, ears) = (world.person("sam").await, world.person("ears").await);
    let (call, first) = world.start(&mira, "voice").await;
    let room = format!("w_{}_1", call.id);
    let mira_token = token(&world, &mira, &call.id, first).await;
    let _mira = connect(&mira_token).await.expect("a fresh token works");

    // Its webhook got through, was believed, and made the server look.
    let looked = "SELECT count(*) FROM calls WHERE checked_at > started_at";
    until(&world, "the webhook", async || {
        world.count(looked).await == 1
    })
    .await;
    // A token that nobody signed, or that has run out.
    let now = world.state().now() / 1000;
    let forged = |exp: i64| {
        json!({
            "iss": KEY, "sub": "mira#9", "nbf": exp - 600, "exp": exp,
            "video": {"room": room, "roomJoin": true},
        })
    };
    assert!(
        connect(&sign("another-secret", &forged(now + 600)))
            .await
            .is_none()
    );
    assert!(connect(&sign(SECRET, &forged(now - 120))).await.is_none());

    // Someone leaves. Their connection ends, and their token is worth nothing.
    let (_, second) = world.join(&theo, &call.id).await;
    let theo_token = token(&world, &theo, &call.id, second).await;
    let signal = connect(&theo_token).await.expect("a fresh token works");
    let leave = LeaveCall {
        call: call.id.clone(),
        generation: second,
    };
    world.run(&theo, &leave).await.unwrap();
    world.jobs().await;
    assert!(is_ended(signal).await);
    assert!(connect(&theo_token).await.is_none());

    // The same for a token that was never used, from this very second.
    let (_, third) = world.join(&sam, &call.id).await;
    let sam_token = token(&world, &sam, &call.id, third).await;
    let leave = LeaveCall {
        call: call.id.clone(),
        generation: third,
    };
    world.run(&sam, &leave).await.unwrap();
    world.jobs().await;
    assert!(connect(&sam_token).await.is_none());
    // A new seat isn't affected by the end of the old one.
    let (_, fourth) = world.join(&sam, &call.id).await;
    let sam_token = token(&world, &sam, &call.id, fourth).await;
    let _sam = connect(&sam_token).await.expect("a new seat works");

    // A moderator takes the microphone away from a running connection.
    let silence = Silence {
        call: call.id.clone(),
        user: sam.user().clone(),
        silenced: true,
    };
    world.run(&ears, &silence).await.unwrap();
    let identity = claims(&sam_token)["sub"].clone();
    until(&world, "the silence", async || {
        let listed = admin("ListParticipants", &room).await;
        let people = listed["participants"].as_array().unwrap().clone();
        let seat = people.iter().find(|p| p["identity"] == identity);
        let sources = seat.map(|p| p["permission"]["can_publish_sources"].clone());
        sources == Some(json!(["CAMERA", "SCREEN_SHARE", "SCREEN_SHARE_AUDIO"]))
    })
    .await;

    let end = EndCall {
        call: call.id.clone(),
    };
    world.run(&mira, &end).await.unwrap();
    until(&world, "the end of the room", async || {
        let listed = admin("ListRooms", &room).await;
        let rooms = listed["rooms"].as_array().unwrap().clone();
        rooms.iter().all(|other| other["name"] != room.as_str())
    })
    .await;
    assert!(connect(&mira_token).await.is_none());
    world.close().await;
}
