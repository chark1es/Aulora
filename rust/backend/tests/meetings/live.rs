//! What meetings and guests add to calls, against a real LiveKit. The job `calls` in
//! CI runs this, one test after the other.
use crate::{
    hall::{Guest, Hall},
    livekit::claims,
    signal::{admin, connect, is_ended, token, until},
    world::{MINUTE, code, enter, id, voice},
};
use aulora_api::{
    Code, Id,
    access::Kick,
    calls::{Granted, PutOutBecause},
    guests::{GuestStatus, RemoveGuest, path},
    meetings::{CancelMeeting, JoinMeeting, MeetingEntry},
};
use serde_json::{Value, json};

/// Whether LiveKit still has a room of this call.
async fn has_room(call: &Id) -> bool {
    let start = format!("w_{call}_");
    let listed = admin("ListRooms", "").await;
    let mut rooms = listed["rooms"].as_array().unwrap().iter();
    rooms.any(|room| room["name"].as_str().unwrap().starts_with(&start))
}

/// Waits until LiveKit refuses a token.
async fn refused(hall: &Hall, token: &str) {
    until(hall, "the end of a token", async || {
        connect(token).await.is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the LiveKit server of the calls job in CI"]
async fn a_meeting_without_a_channel_lets_in_only_its_own() {
    let hall = Hall::live().await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (sam, boss) = (hall.person("sam").await, hall.person("boss").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.channel, plan.people) = (None, vec![id("theo")]);
            plan.starts_at -= 8 * MINUTE;
        })
        .await;
    let (call, generation) = hall.enter(&mira, &meeting).await;
    assert_eq!(call.channel, None);
    let hers = token(&hall, &mira, &call.id, generation).await;
    let _mira = connect(&hers).await.expect("a fresh token works");
    let (_, generation) = hall.enter(&theo, &meeting).await;
    let theirs = token(&hall, &theo, &call.id, generation).await;
    let signal = connect(&theirs).await.expect("a fresh token works");
    // Nobody else gets as far as a token.
    let other = hall.run(&sam, &enter(&sam, &call.id)).await;
    assert_eq!(code(other), Code::NotFound);
    let grant = hall.grant(&sam, &call.id, 1).await;
    assert!(!matches!(grant, Ok(Granted::Grant { .. })));

    // Someone who loses the workspace is out, and the other one isn't.
    hall.run(&boss, &Kick { user: id("theo") }).await.unwrap();
    hall.jobs().await;
    assert!(is_ended(signal).await);
    refused(&hall, &theirs).await;
    assert!(connect(&hers).await.is_some());

    hall.run(&mira, &CancelMeeting { meeting }).await.unwrap();
    until(&hall, "the end of the room", async || {
        !has_room(&call.id).await
    })
    .await;
    assert!(connect(&hers).await.is_none());
    hall.close().await;
}

/// A guest's way into LiveKit, through the route of their page.
async fn grant(hall: &Hall, guest: &Guest) -> String {
    match guest.send(hall, path::GRANT, json!({})).await {
        Granted::Grant { grant } => grant.token,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the LiveKit server of the calls job in CI"]
async fn a_guest_comes_in_when_admitted_and_is_out_when_removed() {
    let hall = Hall::live().await;
    let mira = hall.person("mira").await;
    let (call, generation) = hall.start(&mira, "voice").await;
    let hers = token(&hall, &mira, &call.id, generation).await;
    let _mira = connect(&hers).await.expect("a fresh token works");
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam Smith");
    assert_eq!(guest.knock(&hall, &link).await.0, 200);
    // In the lobby there is no way in.
    let early = hall.post(path::GRANT, &guest.token, &json!({})).await;
    assert_eq!(early.0, 404);
    let session = hall.receive(&mira, &call.id, &link, &guest).await;
    let theirs = grant(&hall, &guest).await;
    let signal = connect(&theirs).await.expect("an admitted guest gets in");
    // LiveKit knows a random name, and lets them share no screen.
    let identity = claims(&theirs)["sub"].clone();
    let listed = admin("ListParticipants", &format!("w_{}_1", call.id)).await;
    let people = listed["participants"].as_array().unwrap();
    let seat = people.iter().find(|person| person["identity"] == identity);
    let seat = seat.expect("LiveKit has the guest");
    assert_eq!(
        seat["permission"]["can_publish_sources"],
        json!(["CAMERA", "MICROPHONE"])
    );
    for hidden in ["Sam Smith", session.as_str(), "\"mira"] {
        assert!(!listed.to_string().contains(hidden), "{hidden}");
    }

    let remove = RemoveGuest { guest: session };
    hall.run(&mira, &remove).await.unwrap();
    hall.jobs().await;
    assert!(is_ended(signal).await);
    refused(&hall, &theirs).await;
    let again: (u16, Value) = hall.post(path::GRANT, &guest.token, &json!({})).await;
    assert_eq!(again.0, 404);
    assert!(connect(&hers).await.is_some());
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the LiveKit server of the calls job in CI"]
async fn an_invite_only_meeting_takes_the_room_over() {
    let hall = Hall::live().await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    // Someone talks in the channel, with a visitor who has no account.
    let owner = hall.person("owner").await;
    let (call, generation) = hall.start(&sam, "voice").await;
    let theirs = token(&hall, &sam, &call.id, generation).await;
    let signal = connect(&theirs).await.expect("a fresh token works");
    let link = hall.link(&owner, |_| {}).await;
    let visitor = Guest::new("Mo");
    hall.receive(&owner, &call.id, &link, &visitor).await;
    let visiting = grant(&hall, &visitor).await;
    let visit = connect(&visiting).await.expect("an admitted guest gets in");

    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")]);
            plan.starts_at -= 8 * MINUTE;
        })
        .await;
    let MeetingEntry::InUse { claim, count, .. } = hall.try_join(&theo, &meeting).await.unwrap()
    else {
        panic!("nobody asked");
    };
    assert_eq!(count, 2);
    // The question puts nobody out. A second connection with their tokens would, so
    // LiveKit says who is there.
    hall.jobs().await;
    let listed = admin("ListParticipants", &format!("w_{}_1", call.id)).await;
    let there = listed["participants"].as_array().unwrap();
    for token in [&theirs, &visiting] {
        let identity = &claims(token)["sub"];
        assert!(there.iter().any(|person| person["identity"] == *identity));
    }

    let yes = JoinMeeting {
        meeting,
        client: theo.client.clone(),
        takeover: false,
        decodes: vec![],
        claim: Some(claim),
    };
    let (_, generation) = Hall::entered(hall.run(&theo, &yes).await.unwrap());
    let mine = token(&hall, &theo, &call.id, generation).await;
    let _theo = connect(&mine).await.expect("the invited one gets in");
    hall.jobs().await;
    assert!(is_ended(signal).await && is_ended(visit).await);
    refused(&hall, &theirs).await;
    refused(&hall, &visiting).await;
    let out = hall.see(&sam, &call.id).await.put_out.unwrap();
    assert_eq!(out.because, PutOutBecause::Meeting);
    assert_eq!(visitor.look(&hall).await.status, GuestStatus::Displaced);
    let back = hall.run(&sam, &voice(&sam, "voice")).await;
    assert_eq!(code(back), Code::Denied);
    assert!(connect(&mine).await.is_some());
    hall.close().await;
}
