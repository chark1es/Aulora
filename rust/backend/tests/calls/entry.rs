//! Starting, ringing, answering, moving and leaving.
use crate::{
    support::call,
    world::{
        MINUTE, Person, SECOND, World, code, enter, id, joined, media, settings, share, users,
        voice,
    },
};
use aulora_api::{Code, Config, calls::*};
use aulora_backend::execute;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_channel_has_one_call_that_rings_nobody() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, _) = world.start(&mira, "voice").await;
    assert_eq!(call.status, CallStatus::Active);
    assert!(call.ringing.is_empty());
    let entry = world.run(&theo, &voice(&theo, "voice")).await.unwrap();
    let Entry::Joined {
        call: same,
        created,
        ..
    } = entry
    else {
        panic!("{entry:?}");
    };
    assert_eq!((same.id.clone(), created), (call.id.clone(), false));
    assert_eq!(users(&same), ["mira", "theo"]);
    // Only one's own row says which device it is.
    let clients: Vec<_> = same.participants.iter().map(|p| p.client.clone()).collect();
    assert_eq!(clients, [None, Some(theo.client.clone())]);
    assert!(same.version > call.version);

    let refused = world.run(&mira, &voice(&mira, "text")).await;
    assert_eq!(code(refused), Code::Invalid);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_who_start_at_once_meet_in_one_call() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut people = Vec::new();
    for name in ["mira", "theo", "sam", "chair", "ears"] {
        people.push(world.person(name).await);
    }
    for round in 1..=3 {
        let [a, b, c, d, e] = &people[..] else {
            unreachable!()
        };
        let calls = tokio::join!(
            world.start(a, "voice"),
            world.start(b, "voice"),
            world.start(c, "voice"),
            world.start(d, "voice"),
            world.start(e, "voice"),
        );
        let ids = [
            &calls.0.0.id,
            &calls.1.0.id,
            &calls.2.0.id,
            &calls.3.0.id,
            &calls.4.0.id,
        ];
        assert!(ids.iter().all(|id| *id == ids[0]), "round {round}");
        assert_eq!(world.see(a, ids[0]).await.participants.len(), 5);
        let live = "SELECT count(*) FROM calls WHERE status <> 'ended'";
        assert_eq!(world.count(live).await, 1);
        let end = EndCall {
            call: ids[0].clone(),
        };
        world.run(a, &end).await.unwrap();
    }
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_command_gets_its_first_answer() {
    let Some(world) = World::new().await else {
        return;
    };
    let mira = world.person("mira").await;
    let start = call("op", world.server.now(), &voice(&mira, "voice"));
    let first = execute(world.state(), &mira.caller, &start).await.unwrap();
    // The answer was lost, and the retry reaches another process.
    let again = execute(&world.other, &mira.caller, &start).await.unwrap();
    assert_eq!(first, again);
    assert_eq!(world.count("SELECT count(*) FROM calls").await, 1);
    assert_eq!(world.count("SELECT last_seat FROM calls").await, 1);

    // Two copies at once.
    let twice = call("op-2", world.server.now(), &voice(&mira, "other"));
    let (one, two) = tokio::join!(
        execute(world.state(), &mira.caller, &twice),
        execute(&world.other, &mira.caller, &twice),
    );
    assert_eq!(one.unwrap(), two.unwrap());
    let seats = "SELECT sum(last_seat)::bigint FROM calls WHERE channel_id = 'other'";
    assert_eq!(world.count(seats).await, 1);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_can_be_turned_off_and_need_a_media_server() {
    let Some(world) = World::new().await else {
        return;
    };
    let owner = world.person("owner").await;
    let video = StartCall {
        kind: CallKind::Video,
        ..voice(&owner, "voice")
    };
    world
        .sql("UPDATE workspace SET settings = '{\"videoEnabled\": false}'")
        .await;
    assert_eq!(world.run(&owner, &video).await.unwrap(), Entry::Off);
    world.start(&owner, "voice").await;
    world
        .sql("UPDATE workspace SET settings = '{\"voiceEnabled\": false}'")
        .await;
    let refused = world.run(&owner, &voice(&owner, "other")).await;
    assert_eq!(refused.unwrap(), Entry::Off);
    assert!(capabilities(&world).await.contains(&"calls".into()));
    world.close().await;

    let world = World::with(Vec::new, |env| env.clone()).await.unwrap();
    let mira = world.person("mira").await;
    let refused = world.run(&mira, &voice(&mira, "voice")).await;
    assert_eq!(refused.unwrap(), Entry::Off);
    assert!(!capabilities(&world).await.contains(&"calls".into()));
    assert_eq!(world.post("{}", "").await, 404);
    world.close().await;
}

async fn capabilities(world: &World) -> Vec<String> {
    let url = format!("http://{}/v2/config", world.server.address);
    let body = reqwest::get(url).await.unwrap().bytes().await.unwrap();
    let config: Config = serde_json::from_slice(&body).unwrap();
    config.capabilities
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_rings_until_someone_answers() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let sam = world.person("sam").await;
    let (call, _) = world.start(&mira, "group").await;
    assert_eq!(call.status, CallStatus::Ringing);
    assert_eq!(call.ringing, [id("sam"), id("theo")]);
    // Their app started again. That doesn't answer for the others.
    let (call, generation) = world.start(&mira, "group").await;
    assert_eq!((call.status, generation), (CallStatus::Ringing, 2));

    let (call, _) = world.join(&theo, &call.id).await;
    assert_eq!(call.status, CallStatus::Active);
    // Everyone stops ringing, and can still come.
    assert!(call.ringing.is_empty());
    let (call, _) = world.join(&sam, &call.id).await;
    assert_eq!(users(&call), ["mira", "theo", "sam"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ring_ends_when_everyone_declines_or_after_a_minute() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, ears) = (world.person("sam").await, world.person("ears").await);
    let (call, _) = world.start(&mira, "group").await;
    let decline = DeclineCall {
        call: call.id.clone(),
    };
    // Whoever isn't rung can't decline for others.
    world.run(&ears, &decline).await.unwrap();
    world.run(&mira, &decline).await.unwrap();
    world.run(&theo, &decline).await.unwrap();
    let seen = world.see(&mira, &call.id).await;
    assert_eq!(
        (seen.status, seen.ringing),
        (CallStatus::Ringing, vec![id("sam")])
    );
    world.run(&sam, &decline).await.unwrap();
    let ended = world.see(&mira, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Unanswered));
    assert!(ended.participants.is_empty());
    // Too late, and harmless.
    world.run(&theo, &decline).await.unwrap();
    let late = world.run(&theo, &enter(&theo, &call.id)).await.unwrap();
    assert_eq!(late, Entry::Ended);

    let (call, generation) = world.start(&mira, "dm").await;
    world.connect(&mira, &call.id, generation).await;
    world.server.advance(RING_MS - 1);
    world.jobs().await;
    let status = world.see(&theo, &call.id).await.status;
    assert_eq!(status, CallStatus::Ringing);
    world.server.advance(1);
    // Two workers of two processes.
    tokio::join!(world.jobs(), world.jobs_of(&world.other));
    let ended = world.see(&theo, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Unanswered));
    world.jobs().await;
    assert!(world.livekit.people().is_empty());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_people_who_could_answer_are_rung() {
    let Some(world) = World::new().await else {
        return;
    };
    let mira = world.person("mira").await;
    let chosen = StartCall {
        ring: Some(vec![id("sam"), id("ears"), id("nobody"), id("mira")]),
        ..voice(&mira, "group")
    };
    let (call, _) = joined(world.run(&mira, &chosen).await.unwrap());
    assert_eq!(call.ringing, [id("sam")]);
    let leave = LeaveCall {
        call: call.id.clone(),
        generation: 1,
    };
    world.run(&mira, &leave).await.unwrap();
    let ended = world.see(&mira, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Unanswered));

    let until = world.server.now() + MINUTE;
    let timeout = format!("UPDATE members SET timeout_until = {until} WHERE user_id = 'theo'");
    world.sql(&timeout).await;
    let (call, _) = world.start(&mira, "dm").await;
    assert_eq!((call.status, call.ringing), (CallStatus::Active, vec![]));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_device_moves_and_another_has_to_ask() {
    let Some(world) = World::new().await else {
        return;
    };
    let (laptop, phone) = (world.person("mira").await, world.person("mira").await);
    let theo = world.person("theo").await;
    let (first, old, _) = world.arrive(&laptop, "voice").await;
    world.arrive(&theo, "voice").await;
    // The same device goes to another call and leaves this one.
    let (second, generation, old_token) = world.arrive(&laptop, "other").await;
    assert_eq!(users(&world.see(&theo, &first).await), ["theo"]);
    let gone = world.grant(&laptop, &first, old).await.unwrap();
    assert_eq!(gone, Granted::Gone);

    let quiet = SetMedia {
        muted: Some(true),
        ..media(&second, generation)
    };
    world.run(&laptop, &quiet).await.unwrap();
    let begin = share(&second, generation, "one");
    world.run(&laptop, &begin).await.unwrap();
    let ask = world.run(&phone, &voice(&phone, "voice")).await.unwrap();
    let elsewhere = Entry::Elsewhere {
        call: second.clone(),
        channel: Some(id("other")),
    };
    assert_eq!(ask, elsewhere);
    // Nothing happened yet.
    assert_eq!(users(&world.see(&theo, &second).await), ["mira"]);

    let take = JoinCall {
        takeover: true,
        ..enter(&phone, &second)
    };
    let (call, taken) = joined(world.run(&phone, &take).await.unwrap());
    assert!(taken > generation);
    // What the other device sent is over.
    assert_eq!(call.sharer, None);
    assert_eq!(call.participants[0].media, Media::default());
    world.connect(&phone, &second, taken).await;
    world.jobs().await;
    assert_eq!(world.livekit.sources(&laptop.seat(generation)), None);
    assert!(!world.livekit.connect(&old_token));

    // The laptop hears late that it's out.
    let leave = LeaveCall {
        call: second.clone(),
        generation,
    };
    world.run(&laptop, &leave).await.unwrap();
    let flags = SetMedia {
        muted: Some(true),
        ..media(&second, generation)
    };
    let state = world.run(&laptop, &flags).await.unwrap();
    assert_eq!(state, SeatState::Taken);
    // Knowing the generation isn't enough: it is another sign-in.
    for guess in [generation, taken] {
        let granted = world.grant(&laptop, &second, guess).await.unwrap();
        assert_eq!(granted, Granted::Taken);
    }
    assert!(!world.see(&phone, &second).await.participants[0].media.muted);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_devices_at_once_still_get_one_seat() {
    let Some(world) = World::new().await else {
        return;
    };
    let (laptop, phone) = (world.person("mira").await, world.person("mira").await);
    let take = |person, channel| StartCall {
        takeover: true,
        ..voice(person, channel)
    };
    for _ in 0..5 {
        let (one, two) = (take(&laptop, "voice"), take(&phone, "other"));
        let (one, two) = tokio::join!(world.run(&laptop, &one), world.run(&phone, &two));
        joined(one.unwrap());
        joined(two.unwrap());
        let seats = "SELECT count(*) FROM call_seats WHERE user_id = 'mira'";
        assert_eq!(world.count(seats).await, 1);
        let live = "SELECT count(*) FROM calls WHERE status <> 'ended'";
        assert_eq!(world.count(live).await, 1);
    }
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn people_can_swap_calls_at_the_same_moment() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, ears) = (world.person("sam").await, world.person("ears").await);
    let (voice_call, _) = world.start(&sam, "voice").await;
    let (other_call, _) = world.start(&ears, "other").await;
    world.join(&mira, &voice_call.id).await;
    world.join(&theo, &other_call.id).await;
    for _ in 0..5 {
        tokio::join!(
            world.join(&mira, &other_call.id),
            world.join(&theo, &voice_call.id),
        );
        tokio::join!(
            world.join(&mira, &voice_call.id),
            world.join(&theo, &other_call.id),
        );
    }
    let seen = world.see(&sam, &voice_call.id).await;
    assert_eq!(users(&seen), ["sam", "mira"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_call_takes_nobody_else() {
    let Some(world) = World::new().await else {
        return;
    };
    world
        .sql("UPDATE workspace SET settings = '{\"maxCallParticipants\": 2}'")
        .await;
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let sam = world.person("sam").await;
    let (call, _) = world.start(&mira, "voice").await;
    world.join(&theo, &call.id).await;
    let (other, _) = world.start(&sam, "other").await;
    let full = world.run(&sam, &enter(&sam, &call.id)).await.unwrap();
    assert_eq!(full, Entry::Full);
    // They keep the seat that they have.
    assert_eq!(users(&world.see(&sam, &other.id).await), ["sam"]);
    // Whoever is in it can come back.
    world.join(&theo, &call.id).await;
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_alone_is_disconnected_after_five_minutes() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, generation, _) = world.arrive(&mira, "voice").await;
    let seen = world.see(&mira, &call).await;
    assert_eq!(seen.alone_deadline, Some(world.server.now() + 5 * MINUTE));
    assert_eq!(seen.alone_timeout_seconds, Some(300));
    // Company at 4:59 ends the wait, and it starts again when they leave.
    world.pass(5 * MINUTE - SECOND).await;
    let (_, second) = world.join(&theo, &call).await;
    assert_eq!(world.see(&mira, &call).await.alone_deadline, None);
    world.pass(MINUTE).await;
    let leave = LeaveCall {
        call: call.clone(),
        generation: second,
    };
    world.run(&theo, &leave).await.unwrap();
    world.pass(4 * MINUTE).await;
    // Pressing Stay gives them the whole time again.
    let stay = StayInCall {
        call: call.clone(),
        generation,
    };
    assert_eq!(world.run(&mira, &stay).await.unwrap(), SeatState::Held);
    let deadline = world.see(&mira, &call).await.alone_deadline;
    assert_eq!(deadline, Some(world.server.now() + 5 * MINUTE));
    world.pass(5 * MINUTE - SECOND).await;
    assert_eq!(world.see(&mira, &call).await.status, CallStatus::Active);
    world.server.advance(SECOND);
    tokio::join!(world.jobs(), world.jobs_of(&world.other));
    let ended = world.see(&mira, &call).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Alone));
    // So that the notice can say how long it was.
    assert_eq!(ended.alone_timeout_seconds, Some(300));
    world.jobs().await;
    assert!(world.livekit.rooms().is_empty());
    assert_eq!(world.run(&mira, &stay).await.unwrap(), SeatState::Gone);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_whose_time_is_over_takes_nobody_even_before_a_job_ends_it() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, generation) = world.start(&mira, "voice").await;
    // No job runs from here on, as if this server were busy.
    world.server.advance(5 * MINUTE);
    let stay = StayInCall {
        call: call.id.clone(),
        generation,
    };
    assert_eq!(world.run(&mira, &stay).await.unwrap(), SeatState::Gone);
    let ended = world.see(&mira, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Alone));

    // The same for one who comes, and for a call that nobody answered.
    let (call, _) = world.start(&mira, "voice").await;
    world.server.advance(5 * MINUTE);
    let late = world.run(&theo, &enter(&theo, &call.id)).await.unwrap();
    assert_eq!(late, Entry::Ended);
    let ended = world.see(&theo, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Alone));
    let (call, _) = world.start(&mira, "dm").await;
    world.server.advance(RING_MS);
    let late = world.run(&theo, &enter(&theo, &call.id)).await.unwrap();
    assert_eq!(late, Entry::Ended);
    let ended = world.see(&theo, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Unanswered));
    // Whoever joins its channel starts another one.
    let (next, _) = world.start(&theo, "voice").await;
    world.server.advance(5 * MINUTE);
    let (other, _) = world.start(&mira, "voice").await;
    assert_ne!(other.id, next.id);
    assert_eq!(users(&other), ["mira"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wait_can_be_set_and_stay_is_limited() {
    let env = |env: &_| settings(env).with("AULORA_CALL_ALONE_TIMEOUT_SECONDS", "60");
    let Some(world) = World::with(Vec::new, env).await else {
        return;
    };
    let mira = world.person("mira").await;
    let (call, generation, _) = world.arrive(&mira, "voice").await;
    let stay = StayInCall {
        call: call.clone(),
        generation,
    };
    let before = world.see(&mira, &call).await;
    assert_eq!(before.alone_timeout_seconds, Some(60));
    // Too soon to matter, so nothing is announced.
    world.server.advance(2 * SECOND);
    world.run(&mira, &stay).await.unwrap();
    assert_eq!(world.see(&mira, &call).await.version, before.version);
    let mut refused = 0;
    for _ in 0..60 {
        world.server.advance(3 * SECOND);
        match world.run(&mira, &stay).await {
            Ok(state) => assert_eq!(state, SeatState::Held),
            Err(e) => {
                assert_eq!(e.code(), Code::RateLimited);
                refused += 1;
            }
        }
    }
    // Twelve at once, and then one every five seconds.
    assert!((5..=20).contains(&refused), "{refused}");
    // The countdown of a call that isn't alone can't be changed.
    let theo = world.person("theo").await;
    let (_, other) = world.join(&theo, &call).await;
    let stay = StayInCall {
        call: call.clone(),
        generation: other,
    };
    world.run(&theo, &stay).await.unwrap();
    assert_eq!(world.see(&mira, &call).await.alone_deadline, None);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_person_shares_at_a_time() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, first) = world.start(&mira, "voice").await;
    let (_, second) = world.join(&theo, &call.id).await;
    let begin = |generation, name| share(&call.id, generation, name);
    let end = |generation, name| ShareScreen {
        on: false,
        ..share(&call.id, generation, name)
    };
    let one = world.run(&mira, &begin(first, "one")).await.unwrap();
    assert_eq!(one, ShareState::Shares);
    assert_eq!(world.see(&theo, &call.id).await.sharer, Some(id("mira")));
    let two = world.run(&theo, &begin(second, "two")).await.unwrap();
    assert_eq!(two, ShareState::Shares);
    let seen = world.see(&mira, &call.id).await;
    assert_eq!(seen.sharer, Some(id("theo")));
    let sharing: Vec<_> = seen.participants.iter().map(|p| p.media.sharing).collect();
    assert_eq!(sharing, [false, true]);
    // Mira can tell that she was replaced, even if this is the first that she hears.
    assert_eq!(seen.participants[0].share, Some(id("one")));
    // Nothing that she says about anything else takes the screen back, and neither does the
    // same share, whose answer can have been lost.
    let quiet = SetMedia {
        muted: Some(true),
        ..media(&call.id, first)
    };
    world.run(&mira, &quiet).await.unwrap();
    let again = world.run(&mira, &begin(first, "one")).await.unwrap();
    assert_eq!(again, ShareState::Over);
    let late = world.run(&mira, &end(first, "one")).await.unwrap();
    assert_eq!(late, ShareState::Over);
    let seen = world.see(&mira, &call.id).await;
    assert_eq!(seen.sharer, Some(id("theo")));
    // Repeating the one that runs changes nothing and is announced to nobody.
    let again = world.run(&theo, &begin(second, "two")).await.unwrap();
    assert_eq!(again, ShareState::Shares);
    assert_eq!(world.see(&mira, &call.id).await.version, seen.version);
    // The end of one that the server never heard of doesn't end this one.
    world.run(&theo, &end(second, "lost")).await.unwrap();
    assert_eq!(world.see(&mira, &call.id).await.sharer, Some(id("theo")));
    let over = world.run(&theo, &end(second, "two")).await.unwrap();
    assert_eq!(over, ShareState::Over);
    assert_eq!(world.see(&mira, &call.id).await.sharer, None);
    let again = world.run(&theo, &begin(second, "two")).await.unwrap();
    assert_eq!(again, ShareState::Over, "it doesn't begin a second time");

    // A new seat of the same app has no pictures yet, and has shared nothing.
    world.run(&theo, &begin(second, "three")).await.unwrap();
    let (call, _) = world.join(&theo, &call.id).await;
    let own = &call.participants[1];
    assert_eq!((&call.sharer, &own.share), (&None, &None));
    assert!(!own.media.sharing);
    let gone = world.run(&theo, &share(&call.id, second, "three")).await;
    assert_eq!(gone.unwrap(), ShareState::Taken);
    let nothing = serde_json::from_value::<SetMedia>(json!({"call": call.id, "generation": 1}));
    assert_eq!(nothing.unwrap(), media(&call.id, 1));
    world.close().await;
}

/// Whoever calls again and again would wake everyone else's phones each time.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_make_phones_ring_without_an_end() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let ring = async |person: &Person| {
        let entry = world.run(person, &voice(person, "dm")).await?;
        let (call, generation) = joined(entry);
        assert_eq!(call.status, CallStatus::Ringing);
        let call = call.id;
        world.run(person, &LeaveCall { call, generation }).await
    };
    for _ in 0..10 {
        ring(&mira).await.unwrap();
    }
    // The call begins, she hears why nobody comes, and Theo can still join her.
    let (call, generation) = world.start(&mira, "dm").await;
    assert_eq!((call.status, call.unrung), (CallStatus::Active, true));
    assert!(call.ringing.is_empty());
    assert!(
        !world.see(&theo, &call.id).await.unrung,
        "it is her business"
    );
    let (joined, theirs) = world.join(&theo, &call.id).await;
    assert_eq!(users(&joined), ["mira", "theo"]);
    assert!(!world.see(&mira, &call.id).await.unrung);
    for (person, generation) in [(&theo, theirs), (&mira, generation)] {
        let call = call.id.clone();
        world
            .run(person, &LeaveCall { call, generation })
            .await
            .unwrap();
    }
    // It counts for each person by themselves.
    ring(&theo).await.unwrap();
    // A voice channel rings nobody.
    let (call, generation) = world.start(&mira, "voice").await;
    let call = call.id;
    let leave = LeaveCall { call, generation };
    world.run(&mira, &leave).await.unwrap();
    world.server.advance(MINUTE);
    ring(&mira).await.unwrap();
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn who_may_end_a_call() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, chair) = (world.person("sam").await, world.person("chair").await);
    let (call, _) = world.start(&mira, "voice").await;
    world.join(&theo, &call.id).await;
    let end = EndCall {
        call: call.id.clone(),
    };
    assert_eq!(code(world.run(&sam, &end).await), Code::Denied);
    world.run(&theo, &end).await.unwrap();
    let ended = world.see(&mira, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Finished));
    world.run(&theo, &end).await.unwrap();
    let audited = "SELECT count(*) FROM audit_log WHERE action = 'call.end'";
    assert_eq!(world.count(audited).await, 0);

    // A moderator doesn't have to be in it. That is written down.
    let (call, _) = world.start(&mira, "voice").await;
    let end = EndCall { call: call.id };
    world.run(&chair, &end).await.unwrap();
    assert_eq!(world.count(audited).await, 1);
    // Ended calls are forgotten after a while.
    world.pass(6 * MINUTE).await;
    assert_eq!(world.count("SELECT count(*) FROM calls").await, 0);
    assert_eq!(code(world.run(&mira, &end).await), Code::NotFound);
    world.close().await;
}
