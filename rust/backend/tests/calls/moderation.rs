//! What moderators do to others.
use crate::world::{World, code, enter, id, media, users};
use aulora_api::{
    Code,
    access::{Permission, Permissions},
    calls::*,
};
use serde_json::json;

fn silence(call: &Call, user: &str, silenced: bool) -> Silence {
    Silence {
        call: call.id.clone(),
        user: id(user),
        silenced,
    }
}

fn remove(call: &Call, user: &str, removed: bool) -> RemoveFromCall {
    RemoveFromCall {
        call: call.id.clone(),
        user: id(user),
        removed,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_someone_named_for_it_can_take_a_microphone_away() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let ears = world.person("ears").await;
    let (call, _) = world.start(&theo, "voice").await;
    let (_, generation) = world.join(&mira, &call.id).await;
    let token = world.connect(&mira, &call.id, generation).await;
    // Bit 50 isn't part of being an owner or an administrator, and `chair` holds
    // the old permission, which only ends calls.
    assert!(!Permissions::ALL.has(Permission::ModerateAudio));
    for name in ["owner", "boss", "chair", "sam"] {
        let person = world.person(name).await;
        let refused = world.run(&person, &silence(&call, "mira", true)).await;
        assert_eq!(code(refused), Code::Denied, "{name}");
    }
    world
        .run(&ears, &silence(&call, "mira", true))
        .await
        .unwrap();
    // The same again changes nothing.
    world
        .run(&ears, &silence(&call, "mira", true))
        .await
        .unwrap();
    let seen = world.see(&theo, &call.id).await;
    let row = &seen.participants[1];
    assert!(row.silenced && row.media.muted);
    world.jobs().await;
    let seat = mira.seat(generation);
    let left = json!(["CAMERA", "SCREEN_SHARE", "SCREEN_SHARE_AUDIO"]);
    assert_eq!(world.livekit.sources(&seat), Some(left));
    let unmute = |generation| SetMedia {
        muted: Some(false),
        ..media(&call.id, generation)
    };
    let refused = world.run(&mira, &unmute(generation)).await;
    assert_eq!(code(refused), Code::Denied);

    // Leaving and coming back doesn't help, and neither does the old token.
    let (_, generation) = world.join(&mira, &call.id).await;
    let granted = world.grant(&mira, &call.id, generation).await.unwrap();
    let Granted::Grant { grant } = granted else {
        panic!("{granted:?}");
    };
    assert!(!grant.rights.speak);
    world.jobs().await;
    assert!(!world.livekit.connect(&token));

    // Giving it back doesn't turn it on.
    let lift = silence(&call, "mira", false);
    world.run(&ears, &lift).await.unwrap();
    let seen = world.see(&theo, &call.id).await;
    assert!(!seen.participants[1].silenced && seen.participants[1].media.muted);
    world.run(&mira, &unmute(generation)).await.unwrap();
    let audited = "SELECT count(*) FROM audit_log WHERE action = 'call.silence'
        AND actor = 'ears' AND target = 'mira'";
    assert_eq!(world.count(audited).await, 2);

    // Rank counts, and so does being here.
    let boss = world.person("boss").await;
    world.join(&boss, &call.id).await;
    let refused = world.run(&ears, &silence(&call, "boss", true)).await;
    assert_eq!(code(refused), Code::Denied);
    let refused = world.run(&ears, &silence(&call, "sam", true)).await;
    assert_eq!(code(refused), Code::NotFound);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_was_removed_stays_out_of_this_call() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (chair, sam) = (world.person("chair").await, world.person("sam").await);
    let (call, _) = world.start(&theo, "voice").await;
    let (_, generation) = world.join(&mira, &call.id).await;
    let token = world.connect(&mira, &call.id, generation).await;
    for person in [&sam, &mira] {
        let refused = world.run(person, &remove(&call, "theo", true)).await;
        assert_eq!(code(refused), Code::Denied);
    }
    world
        .run(&chair, &remove(&call, "mira", true))
        .await
        .unwrap();
    assert_eq!(users(&world.see(&theo, &call.id).await), ["theo"]);
    world.jobs().await;
    assert!(!world.livekit.connect(&token));
    let refused = world.run(&mira, &enter(&mira, &call.id)).await;
    assert_eq!(code(refused), Code::Denied);
    // Whoever could let her in again learns who is out, and nobody else.
    let question = GetRemoved {
        call: call.id.clone(),
    };
    assert_eq!(world.ask(&chair, &question).await.unwrap(), [id("mira")]);
    for person in [&sam, &mira, &theo] {
        assert_eq!(code(world.ask(person, &question).await), Code::Denied);
    }
    let out = world.see(&chair, &call.id).await;
    world
        .run(&chair, &remove(&call, "mira", false))
        .await
        .unwrap();
    // Nobody's seat has changed, and the others still have to ask again.
    let back = world.see(&chair, &call.id).await;
    assert!(back.version > out.version && users(&back) == users(&out));
    assert!(world.ask(&chair, &question).await.unwrap().is_empty());
    world.join(&mira, &call.id).await;
    let audited = "SELECT count(*) FROM audit_log WHERE action = 'call.remove'";
    assert_eq!(world.count(audited).await, 2);

    let boss = world.person("boss").await;
    world.join(&boss, &call.id).await;
    let refused = world.run(&chair, &remove(&call, "boss", true)).await;
    assert_eq!(code(refused), Code::Denied);
    // Someone who is the last one in it ends it that way.
    let (other, _) = world.start(&sam, "other").await;
    world
        .run(&chair, &remove(&other, "sam", true))
        .await
        .unwrap();
    let ended = world.see(&theo, &other.id).await;
    assert_eq!(ended.ended_because, Some(EndedBecause::Finished));
    let question = GetRemoved { call: other.id };
    assert!(world.ask(&chair, &question).await.unwrap().is_empty());
    world.close().await;
}

/// Taking a removal back needs no rank.
#[tokio::test(flavor = "multi_thread")]
async fn a_moderator_who_was_put_out_does_not_let_themselves_in() {
    let Some(world) = World::new().await else {
        return;
    };
    let (theo, chair) = (world.person("theo").await, world.person("chair").await);
    let boss = world.person("boss").await;
    let (call, _) = world.start(&theo, "voice").await;
    world.join(&chair, &call.id).await;
    world
        .run(&boss, &remove(&call, "chair", true))
        .await
        .unwrap();
    let refused = world.run(&chair, &remove(&call, "chair", false)).await;
    assert_eq!(code(refused), Code::Denied);
    let refused = world.run(&chair, &enter(&chair, &call.id)).await;
    assert_eq!(code(refused), Code::Denied);
    world
        .run(&boss, &remove(&call, "chair", false))
        .await
        .unwrap();
    world.join(&chair, &call.id).await;
    world.close().await;
}

/// They would hear everything through it.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_goes_out_with_whoever_holds_it() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let boss = world.person("boss").await;
    let bot = world.person("bot_b").await;
    let rights = Permissions::of(&[
        Permission::ViewChannel,
        Permission::Connect,
        Permission::MuteMembers,
    ]);
    // `theo` may end calls too, and made its token.
    world
        .sql(&format!(
            "INSERT INTO member_roles VALUES ('theo', 'chairs');
             INSERT INTO members (user_id, joined_at, bot_grants) VALUES ('bot_b', 8, {});
             INSERT INTO bots (id, user_id, name, created_by, created_at, revision, status_at)
                VALUES ('b', 'bot_b', 'Helper', 'theo', 8, 1, 8);
             INSERT INTO bot_holders (bot_id, held, user_id, beyond, above)
                VALUES ('b', 'token', 'theo', '{{}}', 0)",
            rights.bits()
        ))
        .await;
    let (call, _) = world.start(&mira, "voice").await;
    world.join(&theo, &call.id).await;
    world.join(&bot, &call.id).await;
    world
        .run(&boss, &remove(&call, "theo", true))
        .await
        .unwrap();
    assert_eq!(users(&world.see(&mira, &call.id).await), ["mira"]);
    let refused = world.run(&bot, &enter(&bot, &call.id)).await;
    assert_eq!(code(refused), Code::Denied);
    let refused = world.run(&bot, &remove(&call, "theo", false)).await;
    assert_eq!(code(refused), Code::Denied);
    world
        .run(&boss, &remove(&call, "theo", false))
        .await
        .unwrap();
    world.join(&bot, &call.id).await;
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn conversations_have_no_moderators() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    world
        .sql("INSERT INTO member_roles VALUES ('mira', 'ears'), ('mira', 'chairs')")
        .await;
    let (call, _) = world.start(&mira, "dm").await;
    world.join(&theo, &call.id).await;
    let question = GetRemoved {
        call: call.id.clone(),
    };
    assert_eq!(code(world.ask(&mira, &question).await), Code::Invalid);
    let refused = world.run(&mira, &silence(&call, "theo", true)).await;
    assert_eq!(code(refused), Code::Invalid);
    let refused = world.run(&mira, &remove(&call, "theo", true)).await;
    assert_eq!(code(refused), Code::Invalid);
    world.close().await;
}
