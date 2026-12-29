//! Who may be in a call, what their token allows, and how fast that ends.
use crate::{
    livekit::claims,
    support::ORIGIN,
    world::{
        MINUTE, Person, SECOND, World, code, enter, event, id, media, settings, share, users, voice,
    },
};
use aulora_api::{
    Code, Id,
    access::{
        ArchiveChannel, BanUser, Kick, LeaveChannel, Override, Permission, Permissions,
        RemoveChannelMember, Scope, SetOverrides, SetPrivate, SetRolePermissions, Staying, Target,
        TimeOut, UpdateSettings,
    },
    calls::*,
    identity::RevokeSession,
};
use aulora_backend::{Silencer, Unheard, without_speak};
use aulora_crypto::{Context, scope};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn nothing_works_without_the_right_for_it() {
    let Some(world) = World::new().await else {
        return;
    };
    let (theo, sam) = (world.person("theo").await, world.person("sam").await);
    let stranger = world.person("stranger").await;
    let (den, _) = world.start(&theo, "den").await;
    // Hidden, missing and forbidden to outsiders all look the same.
    for person in [&sam, &stranger] {
        for call in [den.id.clone(), id("missing")] {
            let join = world.run(person, &enter(person, &call)).await;
            assert_eq!(code(join), Code::NotFound);
            let end = EndCall { call: call.clone() };
            assert_eq!(code(world.run(person, &end).await), Code::NotFound);
            let silence = Silence {
                call: call.clone(),
                user: id("theo"),
                silenced: true,
            };
            assert_eq!(code(world.run(person, &silence).await), Code::NotFound);
            let remove = RemoveFromCall {
                call: call.clone(),
                user: id("theo"),
                removed: true,
            };
            assert_eq!(code(world.run(person, &remove).await), Code::NotFound);
            // These speak for a seat that they don't have.
            let state = world.run(person, &media(&call, 1)).await.unwrap();
            assert_eq!(state, SeatState::Gone);
            let granted = world.grant(person, &call, 1).await.unwrap();
            assert_eq!(granted, Granted::Gone);
            let decline = DeclineCall { call: call.clone() };
            world.run(person, &decline).await.unwrap();
        }
        let start = world.run(person, &voice(person, "den")).await;
        assert_eq!(code(start), Code::NotFound);
    }
    let hidden = GetCall {
        call: den.id.clone(),
    };
    assert_eq!(code(world.ask(&sam, &hidden).await), Code::NotFound);
    assert_eq!(code(world.ask(&stranger, &GetRelay {}).await), Code::Denied);

    let voice_only = Permissions::of(&[Permission::ViewChannel, Permission::ReadHistory]);
    let sql = format!(
        "UPDATE roles SET permissions = {} WHERE id = 'everyone'",
        voice_only.bits()
    );
    world.sql(&sql).await;
    let refused = world.run(&sam, &voice(&sam, "voice")).await;
    assert_eq!(code(refused), Code::Denied);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_is_for_one_seat_and_allows_what_its_holder_may_send() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (call, generation, token) = world.arrive(&mira, "voice").await;
    let now = world.server.now() / 1000;
    let read = claims(&token);
    // Guests see each other's identities in LiveKit, so there is no account in it.
    let own = world.see(&mira, &call).await.participants.remove(0);
    assert_eq!(read["sub"], own.identity);
    assert!(own.identity.ends_with(&format!("#{generation}")));
    assert!(!own.identity.contains("mira"));
    assert_eq!(
        (read["nbf"].clone(), read["exp"].clone()),
        (json!(now), json!(now + 600))
    );
    let video = &read["video"];
    assert_eq!(video["room"], format!("w_{call}_1"));
    let all = json!(["camera", "microphone", "screen_share", "screen_share_audio"]);
    assert_eq!(video["canPublishSources"], all);
    // Neither an administrator of the room nor able to send data.
    for name in ["roomAdmin", "roomCreate", "roomList", "canPublishData"] {
        assert_ne!(video[name], json!(true), "{name}");
    }

    // An override of this channel takes the camera and the voice.
    let overrides = SetOverrides {
        scope: Scope::Channel(id("voice")),
        overrides: vec![Override {
            target: Target::Member(id("theo")),
            allow: Permissions::NONE,
            deny: Permissions::of(&[Permission::UseVideo, Permission::Speak]),
        }],
        before: None,
    };
    let owner = world.person("owner").await;
    world.run(&owner, &overrides).await.unwrap();
    let (_, generation, token) = world.arrive(&theo, "voice").await;
    let allowed = claims(&token)["video"]["canPublishSources"].clone();
    assert_eq!(allowed, json!(["screen_share", "screen_share_audio"]));
    let seen = world.see(&theo, &call).await;
    let own = seen.participants.iter().find(|p| p.user == id("theo"));
    let own = own.unwrap();
    assert!(own.media.muted && !own.rights.unwrap().speak);
    for change in [
        SetMedia {
            muted: Some(false),
            ..media(&call, generation)
        },
        SetMedia {
            camera: Some(true),
            ..media(&call, generation)
        },
    ] {
        assert_eq!(code(world.run(&theo, &change).await), Code::Denied);
    }
    // What they may, they can, although nobody hears them.
    let begin = share(&call, generation, "one");
    let begun = world.run(&theo, &begin).await.unwrap();
    assert_eq!(begun, ShareState::Shares);
    // The server keeps the answers of commands, and none of them has a token.
    let kept = "SELECT count(*) FROM receipts WHERE output::text LIKE '%eyJ%'";
    assert_eq!(world.count(kept).await, 0);
    let everywhere = "SELECT count(*) FROM stream_events WHERE data::text LIKE '%eyJ%'";
    assert_eq!(world.count(everywhere).await, 0);
    world.close().await;
}

/// They are out of LiveKit and can't return with what they have.
async fn is_out(world: &World, person: &Person, call: &Id, generation: i64, token: &str) {
    world.jobs().await;
    let who = person.user();
    let seats = format!("SELECT count(*) FROM call_seats WHERE user_id = '{who}'");
    assert_eq!(world.count(&seats).await, 0, "{who}");
    assert_eq!(world.livekit.sources(&person.seat(generation)), None);
    assert!(!world.livekit.connect(token), "{who}");
    // Their session can be over too.
    if let Ok(granted) = world.grant(person, call, generation).await {
        assert_eq!(granted, Granted::Gone, "{who}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_access_is_out_at_once() {
    let Some(world) = World::new().await else {
        return;
    };
    let owner = world.person("owner").await;
    let boss = world.person("boss").await;
    let (call, _, _) = world.arrive(&boss, "voice").await;

    let kicked = world.person("mira").await;
    let (_, seat, token) = world.arrive(&kicked, "voice").await;
    let kick = Kick { user: id("mira") };
    world.run(&owner, &kick).await.unwrap();
    is_out(&world, &kicked, &call, seat, &token).await;

    let banned = world.person("theo").await;
    let (_, seat, token) = world.arrive(&banned, "voice").await;
    let ban = BanUser {
        user: id("theo"),
        reason: None,
        duration_ms: None,
    };
    world.run(&owner, &ban).await.unwrap();
    is_out(&world, &banned, &call, seat, &token).await;

    let quiet = world.person("sam").await;
    let (_, seat, token) = world.arrive(&quiet, "voice").await;
    let time_out = TimeOut {
        user: id("sam"),
        duration_ms: Some(60_000),
    };
    world.run(&owner, &time_out).await.unwrap();
    is_out(&world, &quiet, &call, seat, &token).await;

    // One sign-in ends, and the person's other device goes on.
    let (laptop, phone) = (world.person("chair").await, world.person("chair").await);
    let (_, seat, token) = world.arrive(&laptop, "voice").await;
    let revoke = RevokeSession {
        session: laptop.caller.session.clone(),
    };
    world.run(&phone, &revoke).await.unwrap();
    is_out(&world, &laptop, &call, seat, &token).await;
    let (_, seat, token) = world.arrive(&phone, "voice").await;
    let signed_out = reqwest::Client::new()
        .post(format!("http://{}/v2/auth/sign-out", world.server.address))
        .header("authorization", format!("Bearer {}", phone.token))
        .header("origin", ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(signed_out.status().as_u16(), 200);
    is_out(&world, &phone, &call, seat, &token).await;

    // The others never noticed.
    assert_eq!(users(&world.see(&boss, &call).await), ["boss"]);
    assert_eq!(world.livekit.people(), ["boss#1"]);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_the_channel_is_out_at_once() {
    let Some(world) = World::new().await else {
        return;
    };
    let boss = world.person("boss").await;
    let (den, _, _) = world.arrive(&boss, "den").await;
    let mira = world.person("mira").await;
    let (_, seat, token) = world.arrive(&mira, "den").await;
    let remove = RemoveChannelMember {
        channel: id("den"),
        user: id("mira"),
    };
    world.run(&boss, &remove).await.unwrap();
    is_out(&world, &mira, &den, seat, &token).await;
    let theo = world.person("theo").await;
    let (_, seat, token) = world.arrive(&theo, "den").await;
    let leave = LeaveChannel { channel: id("den") };
    world.run(&theo, &leave).await.unwrap();
    is_out(&world, &theo, &den, seat, &token).await;

    // An owner changes what everyone may do. Administrators still may.
    let owner = world.person("owner").await;
    let (call, _, _) = world.arrive(&boss, "voice").await;
    let sam = world.person("sam").await;
    let (_, seat, token) = world.arrive(&sam, "voice").await;
    let role = SetRolePermissions {
        role: id("everyone"),
        permissions: Permissions::of(&[Permission::ViewChannel]),
        before: None,
    };
    world.run(&owner, &role).await.unwrap();
    is_out(&world, &sam, &call, seat, &token).await;
    assert_eq!(users(&world.see(&boss, &call).await), ["boss"]);

    let archive = ArchiveChannel {
        channel: id("voice"),
        archived: true,
    };
    world.run(&boss, &archive).await.unwrap();
    let ended = world.see(&boss, &call).await;
    assert_eq!(ended.status, CallStatus::Ended);

    let (_, seat, token) = world.arrive(&boss, "other").await;
    let mut off: UpdateSettings = serde_json::from_value(json!({})).unwrap();
    off.voice_enabled = Some(false);
    world.run(&boss, &off).await.unwrap();
    is_out(&world, &boss, &call, seat, &token).await;
    world.jobs().await;
    assert!(world.livekit.rooms().is_empty());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_goes_on_when_its_channel_becomes_private_or_public() {
    let Some(world) = World::new().await else {
        return;
    };
    let (boss, sam) = (world.person("boss").await, world.person("sam").await);
    // Nobody has to join a public channel for its call.
    let (call, _, _) = world.arrive(&boss, "voice").await;
    world.arrive(&sam, "voice").await;
    let staying = Staying {
        channel: id("voice"),
    };
    let staying = world.ask(&boss, &staying).await.unwrap();
    assert_eq!(staying, [id("boss"), id("sam")]);
    let private = |private: bool| SetPrivate {
        channel: id("voice"),
        private,
        members: vec![],
    };
    world.run(&boss, &private(true)).await.unwrap();
    assert_eq!(users(&world.see(&boss, &call).await), ["boss", "sam"]);
    assert_eq!(world.see(&sam, &call).await.status, CallStatus::Active);
    // For everybody else it is gone.
    let theo = world.person("theo").await;
    let start = world.run(&theo, &voice(&theo, "voice")).await;
    assert_eq!(code(start), Code::NotFound);

    world.run(&boss, &private(false)).await.unwrap();
    assert_eq!(users(&world.see(&theo, &call).await), ["boss", "sam"]);
    world.jobs().await;
    assert_eq!(world.livekit.people().len(), 2);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_can_no_longer_answer_stops_ringing() {
    let Some(world) = World::new().await else {
        return;
    };
    let (owner, mira) = (world.person("owner").await, world.person("mira").await);
    let (call, _) = world.start(&mira, "group").await;
    for (name, left) in [("theo", vec![id("sam")]), ("sam", vec![])] {
        let time_out = TimeOut {
            user: id(name),
            duration_ms: Some(60_000),
        };
        world.run(&owner, &time_out).await.unwrap();
        assert_eq!(world.see(&mira, &call.id).await.ringing, left);
    }
    // Nobody is left who could answer.
    let ended = world.see(&mira, &call.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Unanswered));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn losing_the_camera_ends_only_the_camera() {
    let Some(world) = World::new().await else {
        return;
    };
    let (owner, mira) = (world.person("owner").await, world.person("mira").await);
    let (call, generation, token) = world.arrive(&mira, "voice").await;
    let camera = SetMedia {
        camera: Some(true),
        ..media(&call, generation)
    };
    world.run(&mira, &camera).await.unwrap();
    let mut off: UpdateSettings = serde_json::from_value(json!({})).unwrap();
    off.video_enabled = Some(false);
    world.run(&owner, &off).await.unwrap();
    let seen = world.see(&mira, &call).await;
    assert!(!seen.participants[0].media.camera);
    let seat = mira.seat(generation);
    let left = json!(["MICROPHONE", "SCREEN_SHARE", "SCREEN_SHARE_AUDIO"]);
    world.jobs().await;
    assert_eq!(world.livekit.sources(&seat), Some(left.clone()));

    // LiveKit still takes a token from the last minute, and says that they came.
    assert!(world.livekit.connect(&token));
    assert_ne!(world.livekit.sources(&seat), Some(left.clone()));
    let room = format!("w_{call}_1");
    let joined = event("participant_joined", &room, &seat);
    let status = world.hook(&joined, crate::livekit::SECRET).await;
    assert_eq!(status, 200);
    world.jobs().await;
    assert_eq!(world.livekit.sources(&seat), Some(left.clone()));
    // A minute later no token from before the change works, and nobody was cut
    // off for it.
    let removals = world.livekit.count("RemoveParticipant");
    world.server.advance(61 * SECOND);
    world.jobs().await;
    assert!(world.livekit.connect(&token));
    world.server.advance(SECOND);
    world.jobs().await;
    assert!(!world.livekit.connect(&token));
    assert_eq!(world.livekit.sources(&seat), Some(left));
    assert_eq!(world.livekit.count("RemoveParticipant"), removals);
    let updates = world.livekit.count("UpdateParticipant");
    world.pass(MINUTE).await;
    assert_eq!(world.livekit.count("UpdateParticipant"), updates);

    // It comes back the same way, without a new connection.
    off.video_enabled = Some(true);
    world.run(&owner, &off).await.unwrap();
    world.jobs().await;
    let sources = world.livekit.sources(&seat).unwrap();
    assert_eq!(sources.as_array().unwrap().len(), 4);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_and_an_entry_at_the_same_moment_leave_nobody_inside() {
    let Some(world) = World::new().await else {
        return;
    };
    let (owner, boss) = (world.person("owner").await, world.person("boss").await);
    let (call, _, _) = world.arrive(&boss, "voice").await;
    let theo = world.person("theo").await;
    let time_out = |duration_ms| TimeOut {
        user: id("theo"),
        duration_ms,
    };
    for _ in 0..5 {
        let (out, enter) = (time_out(Some(60_000)), enter(&theo, &call));
        let (done, entry) = tokio::join!(world.run(&owner, &out), world.run(&theo, &enter));
        done.unwrap();
        // Either they were refused, or they got in first and were put out.
        if let Err(e) = entry {
            assert_eq!(e.code(), Code::Denied);
        }
        assert_eq!(users(&world.see(&boss, &call).await), ["boss"]);
        world.run(&owner, &time_out(None)).await.unwrap();
    }
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_learns_whom_the_missing_speak_silences() {
    let Some(world) = World::new().await else {
        return;
    };
    let report = async || {
        let mut db = world.state().pool().acquire().await.unwrap();
        without_speak(&mut db, world.server.now()).await.unwrap()
    };
    // As 1.x sets up a workspace, it changes nothing.
    assert!(report().await.is_empty());

    let speak = Permissions::of(&[Permission::Speak]).bits();
    let both = Permissions::of(&[Permission::Speak, Permission::Connect]).bits();
    let sql = format!(
        "INSERT INTO categories VALUES ('stage', 'stage', 0);
         UPDATE channels SET category_id = 'stage' WHERE id = 'voice';
         INSERT INTO overrides (category_id, channel_id, role_id, user_id, allow, deny) VALUES
            ('stage', NULL, 'chairs', NULL, 0, {speak}), (NULL, 'den', NULL, 'theo', 0, {speak}),
            (NULL, 'other', NULL, 'sam', 0, {both}), (NULL, 'voice', NULL, 'owner', 0, {speak}),
            (NULL, 'text', NULL, 'mira', 0, {speak});"
    );
    world.sql(&sql).await;
    let set = |names: &[&str]| names.iter().map(|name| id(name)).collect();
    // Not Sam, who can't enter, not the owner, who may do everything, and not
    // Mira, because there are no calls in a text channel.
    let chairs = Unheard {
        because: Silencer::Override {
            scope: Scope::Category(id("stage")),
            target: Target::Role(id("chairs")),
        },
        people: set(&["chair"]),
        channels: set(&["voice"]),
    };
    let theo = Unheard {
        because: Silencer::Override {
            scope: Scope::Channel(id("den")),
            target: Target::Member(id("theo")),
        },
        people: set(&["theo"]),
        channels: set(&["den"]),
    };
    assert_eq!(report().await, [chairs, theo]);

    // Without it for everyone, people are grouped by the roles that they hold.
    let sql =
        format!("UPDATE roles SET permissions = permissions & ~{speak} WHERE id = 'everyone'");
    world.sql(&sql).await;
    let found = report().await;
    let groups: Vec<_> = found.iter().map(|entry| &entry.because).collect();
    let roles = |names: &[&str]| Silencer::Roles(names.iter().map(|name| id(name)).collect());
    let expected = [
        &roles(&["chairs", "everyone"]),
        &roles(&["ears", "everyone"]),
        &roles(&["everyone"]),
    ];
    assert_eq!(groups, expected);
    assert_eq!(found[2].people, set(&["mira", "sam", "theo"]));
    // It says the same as a real call.
    let theo = world.person("theo").await;
    let (call, _) = world.start(&theo, "den").await;
    assert!(!call.participants[0].rights.unwrap().speak);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_takes_a_sign_in_for_a_while() {
    let Some(world) = World::new().await else {
        return;
    };
    let mira = world.person("mira").await;
    assert_eq!(world.ask(&mira, &GetRelay {}).await.unwrap(), None);
    world.close().await;

    let env = |env: &_| {
        settings(env)
            .with("TURN_URLS", "turn:relay.example:3478")
            .with("TURN_SECRET", "fixture-not-secret")
            .with("TURN_TTL_SECONDS", "600")
    };
    let world = World::with(Vec::new, env).await.unwrap();
    let mira = world.person("mira").await;
    let relay = world.ask(&mira, &GetRelay {}).await.unwrap().unwrap();
    let expires_at = world.server.now() / 1000 + 600;
    assert_eq!(relay.username, format!("{expires_at}:mira"));
    assert_eq!((relay.ttl_seconds, relay.expires_at), (600, expires_at));
    assert_eq!(relay.urls, ["turn:relay.example:3478"]);
    let stranger = world.person("stranger").await;
    assert_eq!(code(world.ask(&stranger, &GetRelay {}).await), Code::Denied);

    // What an owner saved in the app wins, from the next request on.
    for (key, value) in [
        ("TURN_URLS", "turns:other.example"),
        ("TURN_TTL_SECONDS", "900"),
    ] {
        let context = Context::new(scope::ENV_OVERRIDE).record(key);
        let sealed = world.server.state.keys().seal_string(&context, value);
        sqlx::query(
            "INSERT INTO instance_overrides (key, sealed, updated_at, updated_by)
             VALUES ($1, $2, 1, 'mira')",
        )
        .bind(key)
        .bind(sealed.unwrap())
        .execute(world.server.state.pool())
        .await
        .unwrap();
    }
    let relay = world.ask(&mira, &GetRelay {}).await.unwrap().unwrap();
    assert_eq!(relay.urls, ["turns:other.example"]);
    assert_eq!(relay.ttl_seconds, 900);
    world.close().await;
}
