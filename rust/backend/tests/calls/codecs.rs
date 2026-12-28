//! What everyone in a call can show, as people come and go.
use crate::{
    support::Socket,
    world::{Person, World, enter, joined, media, settings, voice},
};
use aulora_api::{Id, Query, Server, calls::*};
use aulora_backend::{Env, query};
use serde_json::{Value, json};

use VideoCodec::{Av1, Other, Vp8, Vp9};

fn able(person: &Person, call: &Id, decodes: &[VideoCodec]) -> JoinCall {
    JoinCall {
        decodes: decodes.to_vec(),
        ..enter(person, call)
    }
}

async fn leave(world: &World, person: &Person, call: &Id, generation: i64) {
    let call = call.clone();
    let leave = LeaveCall { call, generation };
    world.run(person, &leave).await.unwrap();
}

/// The list in the next change of a call that this account hears of.
async fn heard(socket: &mut Socket) -> Vec<VideoCodec> {
    loop {
        if let Server::Event {
            kind,
            data: Some(data),
            ..
        } = socket.next().await.unwrap()
        {
            assert_eq!(kind, "call");
            let change: CallChange = serde_json::from_value(data).unwrap();
            return change.call.unwrap().codecs;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_is_what_everyone_shares_and_follows_who_is_there() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, boss) = (world.person("sam").await, world.person("boss").await);
    // Boss isn't in the call and sees it all the same.
    let mut socket = world.server.connect(&boss.token).await;
    socket.subscribe("calls", None).await;
    // A call that starts before this is in the snapshot, and no event tells of it.
    while !matches!(socket.next().await.unwrap(), Server::Ready { .. }) {}
    let start = StartCall {
        decodes: vec![Av1, Vp9, Vp8],
        ..voice(&mira, "voice")
    };
    let (call, _) = joined(world.run(&mira, &start).await.unwrap());
    assert_eq!(call.codecs, [Vp8, Vp9, Av1]);
    assert_eq!(heard(&mut socket).await, [Vp8, Vp9, Av1]);

    let entry = world.run(&theo, &able(&theo, &call.id, &[Vp8, Vp9])).await;
    let (seen, theirs) = joined(entry.unwrap());
    assert_eq!(seen.codecs, [Vp8, Vp9]);
    assert_eq!(heard(&mut socket).await, [Vp8, Vp9]);

    // An older client says nothing.
    let (seen, silent) = joined(world.run(&sam, &enter(&sam, &call.id)).await.unwrap());
    assert_eq!(seen.codecs, [Vp8]);
    assert_eq!(heard(&mut socket).await, [Vp8]);
    assert_eq!(world.see(&mira, &call.id).await.codecs, [Vp8]);

    leave(&world, &sam, &call.id, silent).await;
    assert_eq!(heard(&mut socket).await, [Vp8, Vp9]);
    leave(&world, &theo, &call.id, theirs).await;
    assert_eq!(heard(&mut socket).await, [Vp8, Vp9, Av1]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_client_can_bring_in_h264_or_leave_out_vp8() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    // As it arrives from a client, with names that this server doesn't know.
    let raw = json!({
        "channel": "voice", "kind": "video", "client": mira.client,
        "decodes": ["h264", "vp9", "vp9", "vvc"],
    });
    let start: StartCall = serde_json::from_value(raw).unwrap();
    assert_eq!(start.decodes, [Other, Vp9, Vp9, Other]);
    let (call, _) = joined(world.run(&mira, &start).await.unwrap());
    assert_eq!(call.codecs, [Vp8, Vp9]);
    let entry = world
        .run(&theo, &able(&theo, &call.id, &[Other, Vp9]))
        .await;
    let (seen, _) = joined(entry.unwrap());
    assert_eq!(seen.codecs, [Vp8, Vp9]);
    let wire: Value = serde_json::to_value(&seen).unwrap();
    assert_eq!(wire["codecs"], json!(["vp8", "vp9"]));
    let kept: (Vec<String>,) =
        sqlx::query_as("SELECT decodes FROM call_seats WHERE user_id = 'mira'")
            .fetch_one(world.state().pool())
            .await
            .unwrap();
    assert_eq!(kept.0, ["vp9"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_entry_brings_its_own_list_and_nothing_else_changes_it() {
    let Some(world) = World::new().await else {
        return;
    };
    let (laptop, phone) = (world.person("mira").await, world.person("mira").await);
    let start = StartCall {
        decodes: vec![Vp8, Vp9, Av1],
        ..voice(&laptop, "voice")
    };
    let (call, generation) = joined(world.run(&laptop, &start).await.unwrap());
    // What a seat says about its media leaves the list alone.
    let flags = SetMedia {
        camera: Some(true),
        ..media(&call.id, generation)
    };
    world.run(&laptop, &flags).await.unwrap();
    assert_eq!(world.see(&laptop, &call.id).await.codecs, [Vp8, Vp9, Av1]);

    // The same client after an update, or a browser that lost a decoder.
    let entry = world.run(&laptop, &able(&laptop, &call.id, &[Vp9])).await;
    assert_eq!(joined(entry.unwrap()).0.codecs, [Vp8, Vp9]);
    // Another device takes over.
    let take = JoinCall {
        takeover: true,
        ..able(&phone, &call.id, &[Av1])
    };
    let (seen, generation) = joined(world.run(&phone, &take).await.unwrap());
    assert_eq!(seen.codecs, [Vp8, Av1]);
    leave(&world, &phone, &call.id, generation).await;
    let ended = world.see(&phone, &call.id).await;
    assert_eq!((ended.status, ended.codecs), (CallStatus::Ended, vec![Vp8]));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_calls_keep_their_lists_apart() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let start = |person, channel, decodes: &[VideoCodec]| StartCall {
        decodes: decodes.to_vec(),
        ..voice(person, channel)
    };
    let one = world.run(&mira, &start(&mira, "voice", &[Vp9])).await;
    let two = world.run(&theo, &start(&theo, "other", &[Av1])).await;
    let ((one, _), (two, _)) = (joined(one.unwrap()), joined(two.unwrap()));
    // Asked of another process, which has only the database.
    for (id, codecs) in [(one.id, [Vp8, Vp9]), (two.id, [Vp8, Av1])] {
        let get = GetCall { call: id };
        let args = serde_json::to_value(&get).unwrap();
        let seen = query(&world.other, &mira.caller, GetCall::NAME, args).await;
        let seen: Call = serde_json::from_value(seen.unwrap()).unwrap();
        assert_eq!(seen.codecs, codecs);
    }
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codec_that_livekit_refuses_is_nobodys_common_one() {
    // An operator has taken VP9 out, and lets H.264 through.
    let without = "mime: video/vp8, mime: video/av1, mime: video/h264";
    let env = |env: &Env| settings(env).with("LIVEKIT_VIDEO_CODECS", without);
    let Some(world) = World::with(Vec::new, env).await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let start = StartCall {
        decodes: vec![Vp8, Vp9, Av1, Other],
        ..voice(&mira, "voice")
    };
    let (call, _) = joined(world.run(&mira, &start).await.unwrap());
    assert_eq!(call.codecs, [Vp8, Av1]);
    let entry = world.run(&theo, &able(&theo, &call.id, &[Vp9])).await;
    assert_eq!(joined(entry.unwrap()).0.codecs, [Vp8]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_say_in_the_call_that_it_shows_less() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let all = [Vp8, Vp9, Av1];
    let start = StartCall {
        decodes: all.to_vec(),
        ..voice(&mira, "voice")
    };
    let (call, _) = joined(world.run(&mira, &start).await.unwrap());
    let entry = world.run(&theo, &able(&theo, &call.id, &all)).await;
    let (seen, theirs) = joined(entry.unwrap());
    assert_eq!(seen.codecs, all);

    let say = |generation, decodes: &[VideoCodec]| SetDecodes {
        call: call.id.clone(),
        generation,
        decodes: decodes.to_vec(),
    };
    // Only for the seat that is still theirs.
    let old = world.run(&theo, &say(theirs - 1, &[Vp8])).await;
    assert_eq!(old.unwrap(), SeatState::Taken);
    let boss = world.person("boss").await;
    let outside = world.run(&boss, &say(theirs, &[Vp8])).await;
    assert_eq!(outside.unwrap(), SeatState::Gone);
    assert_eq!(world.see(&mira, &call.id).await.codecs, all);

    let done = world.run(&theo, &say(theirs, &[Av1, Vp8])).await;
    assert_eq!(done.unwrap(), SeatState::Held);
    let less = world.see(&mira, &call.id).await;
    assert_eq!(less.codecs, [Vp8, Av1]);
    assert!(less.version > seen.version);

    // The same in another order, and with one that nobody uses.
    let again = world.run(&theo, &say(theirs, &[Other, Vp8, Av1])).await;
    assert_eq!(again.unwrap(), SeatState::Held);
    assert_eq!(world.see(&mira, &call.id).await.version, less.version);

    // Whatever else the seat says changes nothing about it.
    let quiet = SetMedia {
        muted: Some(true),
        ..media(&call.id, theirs)
    };
    world.run(&theo, &quiet).await.unwrap();
    assert_eq!(world.see(&mira, &call.id).await.codecs, [Vp8, Av1]);
    leave(&world, &theo, &call.id, theirs).await;
    assert_eq!(world.see(&mira, &call.id).await.codecs, all);
    world.close().await;
}
