//! People without an account, through the routes that their browser uses.
use crate::{
    hall::{Guest, Hall, event, open, secret},
    livekit::claims,
    world::{MINUTE, code, id, users},
};
use aulora_api::{
    Code, Id,
    access::{AddChannelMember, Kick, Permission, Permissions, RemoveChannelMember},
    calls::{Granted, LeaveCall, Relay, RemoveFromCall, SeatState, Silence, VideoCodec},
    guests::*,
    meetings::{CancelMeeting, JoinMeeting, LockMeeting, MeetingEntry, Meetings, UpdateMeeting},
};
use aulora_backend::Env;
use aulora_crypto::{Context, scope};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const HOUR: i64 = 60 * MINUTE;

fn revoke(link: &Id) -> RevokeGuestLink {
    RevokeGuestLink { link: link.clone() }
}

async fn links(hall: &Hall, person: &crate::world::Person, call: &Id) -> Vec<GuestLink> {
    let links = GuestLinks {
        call: Some(call.clone()),
        meeting: None,
    };
    hall.ask(person, &links).await.unwrap()
}

/// Gets a grant and connects with it, under this name.
async fn connect(hall: &Hall, guest: &Guest, name: &str) -> String {
    let granted: Granted = guest.send(hall, path::GRANT, json!({})).await;
    let Granted::Grant { grant } = granted else {
        panic!("{granted:?}");
    };
    hall.livekit.name(&grant.token, name.to_owned());
    assert!(hall.livekit.connect(&grant.token));
    grant.token
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_knocks_waits_and_comes_in() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    hall.arrive(&theo, "voice").await;
    let code_of_link = hall.link(&mira, |_| {}).await;
    let link = json!({"code": code_of_link});
    let (status, preview) = hall.post(path::PREVIEW, "", &link).await;
    // The name of a channel stays inside.
    assert_eq!(
        (status, &preview["open"], &preview["title"]),
        (200, &json!(true), &Value::Null)
    );
    assert!(!preview.to_string().contains("voice"));

    let mut host = hall.server.connect(&mira.token).await;
    open::<Meetings>(&mut host, "meetings").await;
    let guest = Guest::new("Sam Smith");
    assert_eq!(guest.knock(&hall, &code_of_link).await.0, 200);
    // The answer was lost, so the browser sends it again.
    assert_eq!(guest.knock(&hall, &code_of_link).await.0, 200);
    let change: LobbyChange = event(&mut host, "lobby").await;
    let there = change.lobby.unwrap();
    assert_eq!((change.call, there.pending.len()), (call.clone(), 1));
    let view = guest.look(&hall).await;
    assert_eq!(
        (view.status, view.name.as_str()),
        (GuestStatus::Pending, "Sam Smith")
    );
    assert!(view.room.is_none());
    // Nothing else works from the lobby.
    let asked = json!({"transcript": "t"});
    for path in [path::GRANT, path::RELAY, path::REPORT, path::TICKET] {
        assert_eq!(hall.post(path, &guest.token, &asked).await.0, 404, "{path}");
    }
    // Theo is in the call, but made no link and doesn't manage guests.
    let lobby = GetLobby { call: call.clone() };
    assert_eq!(hall.ask(&theo, &lobby).await.unwrap(), None);
    let waiting = hall.lobby(&mira, &call).await.pop().unwrap().guest;
    let admit = AdmitGuest {
        guest: waiting.clone(),
    };
    assert_eq!(code(hall.run(&theo, &admit).await), Code::NotFound);
    for answer in hall.twice(&mira, &admit).await {
        answer.unwrap();
    }

    let view = guest.look(&hall).await;
    assert_eq!(view.status, GuestStatus::Admitted);
    let room = view.room.unwrap();
    let names: Vec<_> = room
        .people
        .iter()
        .map(|p| (p.name.as_str(), p.guest, p.own))
        .collect();
    assert_eq!(
        names,
        [
            ("Mira", false, false),
            ("Theo", false, false),
            ("Sam Smith", true, true)
        ]
    );
    assert_eq!(
        (room.rights.speak, room.rights.share, room.title),
        (true, false, None)
    );
    // No account and no channel is in anything that a guest gets.
    let raw = hall
        .post(path::WATCH, &guest.token, &json!({}))
        .await
        .1
        .to_string();
    for inside in ["mira", "theo", "voice", call.as_str(), waiting.as_str()] {
        assert!(!raw.contains(&format!("\"{inside}\"")), "{inside}");
    }
    let token = connect(&hall, &guest, "guest").await;
    assert!(!claims(&token).to_string().contains("Sam"));
    let sources = hall.livekit.sources("guest").unwrap().to_string();
    assert!(!sources.contains("SCREEN"), "{sources}");
    let seen = hall.see(&theo, &call).await;
    assert_eq!(seen.participants[2].guest.as_deref(), Some("Sam Smith"));
    assert_eq!(links(&hall, &mira, &call).await[0].uses, 1);
    // What a stranger typed is sealed, and neither secret is stored.
    let stored = "SELECT (SELECT string_agg(g::text, '') FROM guests g)
        || (SELECT string_agg(l::text, '') FROM guest_links l)
        || (SELECT string_agg(s::text, '') FROM call_seats s)";
    let stored = hall.text(stored).await.unwrap();
    for hidden in ["Sam Smith", &guest.token[4..], &code_of_link[4..]] {
        assert!(!stored.contains(hidden));
    }

    let mute = json!({"muted": true});
    let state: SeatState = guest.send(&hall, path::MEDIA, &mute).await;
    assert_eq!(state, SeatState::Held);
    assert!(hall.see(&theo, &call).await.participants[2].media.muted);
    guest.send::<Value>(&hall, path::LEAVE, json!({})).await;
    guest.send::<Value>(&hall, path::LEAVE, json!({})).await;
    assert_eq!(users(&hall.see(&theo, &call).await), ["mira", "theo"]);
    let view = guest.look(&hall).await;
    assert_eq!((view.status, view.room), (GuestStatus::Left, None));
    assert_eq!(
        hall.post(path::GRANT, &guest.token, &json!({})).await.0,
        404
    );
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_signs_in_to_the_relay_that_an_owner_set() {
    // Only the secret is the deployment's: an owner can't set that one.
    let hall = Hall::build(Vec::new, |env: &Env| {
        env.with("TURN_SECRET", "fixture-not-secret")
    });
    let Some(hall) = hall.await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam Smith");
    hall.receive(&mira, &call, &link, &guest).await;
    let relay: Option<Relay> = guest.send(&hall, path::RELAY, json!({})).await;
    assert!(relay.is_none());

    let state = &hall.server.state;
    for (key, value) in [
        ("TURN_URLS", "turns:own.example"),
        ("TURN_TTL_SECONDS", "900"),
    ] {
        let context = Context::new(scope::ENV_OVERRIDE).record(key);
        let sealed = state.keys().seal_string(&context, value).unwrap();
        sqlx::query(
            "INSERT INTO instance_overrides (key, sealed, updated_at, updated_by)
             VALUES ($1, $2, 1, 'mira')",
        )
        .bind(key)
        .bind(sealed)
        .execute(state.pool())
        .await
        .unwrap();
    }
    let relay: Option<Relay> = guest.send(&hall, path::RELAY, json!({})).await;
    let relay = relay.unwrap();
    assert_eq!(relay.urls, ["turns:own.example"]);
    assert_eq!(relay.ttl_seconds, 900);
    assert!(relay.username.contains("guest:"), "{}", relay.username);
    hall.close().await;
}

/// Someone may have typed something private into the wrong field.
#[tokio::test(flavor = "multi_thread")]
async fn no_route_for_guests_repeats_what_it_could_not_read() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let sent = "typed-typed-typed";
    for path in [
        path::PREVIEW,
        path::KNOCK,
        path::WATCH,
        path::MEDIA,
        path::TICKET,
        path::OPT_OUT,
    ] {
        let (status, answer) = hall.post(path, "", &json!(sent)).await;
        assert_eq!(
            (status, &answer["code"]),
            (400, &json!("invalid")),
            "{path}"
        );
        assert!(!answer.to_string().contains(sent), "{path}: {answer}");
    }
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_link_that_does_not_work_gets_the_same_answer() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let short = hall.link(&mira, |link| link.life_ms = Some(MINUTE)).await;
    let once = hall.link(&mira, |link| link.max_uses = Some(1)).await;
    let guest = Guest::new("Sam");
    hall.receive(&mira, &call, &once, &guest).await;
    let label = "For revoking";
    let revoked = hall
        .link(&mira, |link| link.label = Some(label.into()))
        .await;
    // By its label: these links are of the same moment, so none is the newest.
    let mut made = links(&hall, &mira, &call).await.into_iter();
    let made = made.find(|link| link.label.as_deref() == Some(label));
    let made = made.unwrap();
    hall.run(&mira, &revoke(&made.id)).await.unwrap();
    hall.run(&mira, &revoke(&made.id)).await.unwrap();
    hall.server.advance(MINUTE);
    let unknown = secret("agu_");
    let mut answers = Vec::new();
    for link in [&short, &once, &revoked, &unknown, "", "agu_123"] {
        answers.push(hall.post(path::PREVIEW, "", &json!({"code": link})).await);
        answers.push(Guest::new("Mo").knock(&hall, link).await);
    }
    // Neither does a token that nobody has.
    answers.push(hall.post(path::WATCH, &secret("ags_"), &json!({})).await);
    answers.push(hall.post(path::WATCH, "", &json!({})).await);
    assert_eq!(answers[0].0, 404);
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{answers:?}"
    );
    // The one who used up the link is still in, and may ask again.
    assert_eq!(guest.knock(&hall, &once).await.0, 200);
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Admitted);

    // Turning guests off puts out those who are here.
    let good = hall.link(&mira, |_| {}).await;
    let boss = hall.person("boss").await;
    let off = aulora_api::access::SetAddon {
        addon: aulora_api::access::Addon::GuestCalls,
        enabled: false,
    };
    hall.run(&boss, &off).await.unwrap();
    assert_eq!(users(&hall.see(&mira, &call).await), ["mira"]);
    let answer = hall.post(path::PREVIEW, "", &json!({"code": good})).await;
    assert_eq!(answer, answers[0]);
    assert_eq!(
        hall.post(path::WATCH, &guest.token, &json!({})).await,
        answers[0]
    );
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_stops_with_whoever_made_it() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (boss, mira) = (hall.person("boss").await, hall.person("mira").await);
    let theirs = hall.link(&mira, |_| {}).await;
    let own = hall.link(&boss, |_| {}).await;
    let preview = async |code: &str| {
        let answer = hall.post(path::PREVIEW, "", &json!({"code": code})).await;
        answer.0
    };
    assert_eq!((preview(&theirs).await, preview(&own).await), (200, 200));
    let kick = aulora_api::access::Kick { user: id("mira") };
    hall.run(&boss, &kick).await.unwrap();
    assert_ne!(preview(&theirs).await, 200);
    assert_eq!(preview(&own).await, 200);
    hall.close().await;
}

/// Whoever holds this role manages guests from now on.
async fn doorkeepers(hall: &Hall, role: &str) {
    let bits = Permissions::of(&[Permission::CreateGuestLinks, Permission::ManageGuestAccess]);
    let bits = bits.bits();
    hall.sql(&format!(
        "UPDATE roles SET permissions = permissions | {bits} WHERE id = '{role}'"
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_lost_a_channel_lets_nobody_into_its_call() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    doorkeepers(&hall, "planners").await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (boss, owner) = (hall.person("boss").await, hall.person("owner").await);
    let (call, _, _) = hall.arrive(&theo, "den").await;
    let link = hall
        .link(&mira, |link| link.channel = Some(id("den")))
        .await;
    let preview = async || {
        let answer = hall.post(path::PREVIEW, "", &json!({"code": link})).await;
        answer.0
    };
    let mut screen = hall.server.connect(&mira.token).await;
    open::<Meetings>(&mut screen, "meetings").await;
    let anna = Guest::new("Anna");
    assert_eq!(anna.knock(&hall, &link).await.0, 200);
    let change: LobbyChange = event(&mut screen, "lobby").await;
    let there = change.lobby.unwrap().pending.remove(0);
    assert_eq!(
        (there.name.as_str(), there.link_by),
        ("Anna", Some(id("mira")))
    );
    let waiting = hall.lobby(&mira, &call).await.pop().unwrap().guest;
    let lobby = GetLobby { call: call.clone() };
    // An owner holds every right and isn't in this channel.
    assert_eq!(hall.ask(&owner, &lobby).await.unwrap(), None);

    let remove = RemoveChannelMember {
        channel: id("den"),
        user: id("mira"),
    };
    hall.run(&boss, &remove).await.unwrap();
    // It goes from the screen that shows it.
    let gone: LobbyChange = event(&mut screen, "lobby").await;
    assert_eq!((gone.call, gone.lobby), (call.clone(), None));
    assert_eq!(hall.ask(&mira, &lobby).await.unwrap(), None);
    let admit = AdmitGuest {
        guest: waiting.clone(),
    };
    let deny = DenyGuest {
        guest: waiting.clone(),
    };
    let put_out = RemoveGuest { guest: waiting };
    for person in [&mira, &owner] {
        assert_eq!(code(hall.run(person, &admit).await), Code::NotFound);
        assert_eq!(code(hall.run(person, &deny).await), Code::NotFound);
        assert_eq!(code(hall.run(person, &put_out).await), Code::NotFound);
    }
    let of_call = GuestLinks {
        call: Some(call.clone()),
        meeting: None,
    };
    assert_eq!(code(hall.ask(&mira, &of_call).await), Code::Denied);
    // Their link leads nowhere, also for whoever waits already.
    assert_eq!(preview().await, 404);
    assert_eq!(Guest::new("Mo").knock(&hall, &link).await.0, 404);
    assert_eq!(code(hall.run(&boss, &admit).await), Code::Conflict);
    assert_eq!(anna.look(&hall).await.status, GuestStatus::Pending);
    assert!(links(&hall, &boss, &call).await[0].paused);

    let add = AddChannelMember {
        channel: id("den"),
        user: id("mira"),
    };
    hall.run(&boss, &add).await.unwrap();
    let back: LobbyChange = event(&mut screen, "lobby").await;
    assert_eq!(back.lobby.unwrap().pending.len(), 1);
    assert_eq!(preview().await, 200);
    assert!(!links(&hall, &mira, &call).await[0].paused);
    hall.run(&mira, &admit).await.unwrap();
    assert_eq!(anna.look(&hall).await.status, GuestStatus::Admitted);

    // Whoever answers for the server ends every link, also one that they can't list.
    let made = links(&hall, &mira, &call).await.remove(0);
    assert_eq!(code(hall.ask(&owner, &of_call).await), Code::Denied);
    hall.run(&owner, &revoke(&made.id)).await.unwrap();
    assert_eq!(preview().await, 404);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_goes_with_whoever_let_them_in() {
    for way in ["channel", "after leaving", "moderator", "kick"] {
        let Some(hall) = Hall::new().await else {
            return;
        };
        doorkeepers(&hall, "planners").await;
        let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
        let boss = hall.person("boss").await;
        let (call, _, _) = hall.arrive(&theo, "den").await;
        let (_, generation, _) = hall.arrive(&mira, "den").await;
        // Whose link it is doesn't matter.
        let link = hall
            .link(&boss, |link| link.channel = Some(id("den")))
            .await;
        let (own, other) = (Guest::new("Anna"), Guest::new("Kim"));
        let anna = hall.receive(&mira, &call, &link, &own).await;
        hall.receive(&boss, &call, &link, &other).await;
        let token = connect(&hall, &own, "anna").await;
        if way == "after leaving" {
            let leave = LeaveCall {
                call: call.clone(),
                generation,
            };
            hall.run(&mira, &leave).await.unwrap();
        }
        assert_eq!(own.look(&hall).await.status, GuestStatus::Admitted, "{way}");

        match way {
            "moderator" => {
                let remove = RemoveFromCall {
                    call: call.clone(),
                    user: id("mira"),
                    removed: true,
                };
                hall.run(&boss, &remove).await.unwrap();
            }
            "kick" => {
                let kick = Kick { user: id("mira") };
                hall.run(&boss, &kick).await.unwrap();
            }
            _ => {
                let remove = RemoveChannelMember {
                    channel: id("den"),
                    user: id("mira"),
                };
                hall.run(&boss, &remove).await.unwrap();
            }
        }
        assert_eq!(own.look(&hall).await.status, GuestStatus::PutOut, "{way}");
        assert_eq!(
            other.look(&hall).await.status,
            GuestStatus::Admitted,
            "{way}"
        );
        let there = hall.see(&theo, &call).await.participants;
        let guests: Vec<_> = there.iter().filter_map(|p| p.guest.as_deref()).collect();
        assert_eq!(guests, ["Kim"], "{way}");
        hall.jobs().await;
        assert!(!hall.livekit.connect(&token), "{way}");
        let log = format!(
            "SELECT count(*) FROM audit_log WHERE action = 'guestCall.remove'
                AND actor = 'boss' AND target = '{anna}'
                AND metadata->>'because' = 'hostLostPlace' AND metadata->>'admittedBy' = 'mira'"
        );
        assert_eq!(hall.count(&log).await, 1, "{way}");
        // The link is somebody else's and works, so they can ask again.
        assert_eq!(Guest::new("Anna").knock(&hall, &link).await.0, 200, "{way}");
        hall.close().await;
    }
}

/// No bot lets guests in any more, and one can have brought some from 1.x.
#[tokio::test(flavor = "multi_thread")]
async fn guests_of_a_bot_go_when_its_holder_does() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (boss, theo) = (hall.person("boss").await, hall.person("theo").await);
    let (call, _, _) = hall.arrive(&theo, "voice").await;
    hall.arrive(&boss, "voice").await;
    let link = hall.link(&boss, |_| {}).await;
    let (own, other) = (Guest::new("Anna"), Guest::new("Kim"));
    let anna = hall.receive(&boss, &call, &link, &own).await;
    hall.receive(&boss, &call, &link, &other).await;
    let rights = Permissions::of(&[Permission::ViewChannel, Permission::Connect]);
    hall.sql(&format!(
        "INSERT INTO users (id, created_at) VALUES ('bot_b', 8);
         INSERT INTO members (user_id, joined_at, bot_grants) VALUES ('bot_b', 8, {});
         INSERT INTO bots (id, user_id, name, created_by, created_at, revision, status_at)
            VALUES ('b', 'bot_b', 'Helper', 'mira', 8, 1, 8);
         INSERT INTO bot_holders (bot_id, held, user_id, beyond, above)
            VALUES ('b', 'token', 'mira', '{{}}', 0);
         UPDATE guest_links SET created_by = 'bot_b';
         UPDATE guests SET admitted_by = 'bot_b' WHERE id = '{anna}'",
        rights.bits()
    ))
    .await;
    let kick = |user: &str| Kick { user: id(user) };
    // The bot itself could still be there, whoever goes.
    hall.run(&boss, &kick("sam")).await.unwrap();
    assert_eq!(own.look(&hall).await.status, GuestStatus::Admitted);
    hall.run(&boss, &kick("mira")).await.unwrap();
    assert_eq!(own.look(&hall).await.status, GuestStatus::PutOut);
    assert_eq!(other.look(&hall).await.status, GuestStatus::Admitted);
    let answer = hall.post(path::PREVIEW, "", &json!({"code": link})).await;
    assert_ne!(answer.0, 200);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn guests_of_a_meeting_concern_only_whoever_may_join_it() {
    for (channel, refused) in [(None, Code::NotFound), (Some(id("voice")), Code::Denied)] {
        let Some(hall) = Hall::new().await else {
            return;
        };
        // They manage guests, and aren't invited.
        doorkeepers(&hall, "ears").await;
        let (mira, ears) = (hall.person("mira").await, hall.person("ears").await);
        let meeting = hall
            .plan(&mira, |plan| {
                (plan.channel, plan.invite_only) = (channel, true);
                (plan.people, plan.starts_at) = (vec![id("theo")], plan.starts_at - 6 * MINUTE);
            })
            .await;
        let own = CreateGuestLink {
            code: secret("agu_"),
            channel: None,
            meeting: Some(meeting.clone()),
            label: None,
            life_ms: None,
            max_uses: None,
        };
        assert_eq!(code(hall.run(&ears, &own).await), refused);
        let of_meeting = GuestLinks {
            call: None,
            meeting: Some(meeting.clone()),
        };
        let (call, generation) = hall.enter(&mira, &meeting).await;
        hall.connect(&mira, &call.id, generation).await;
        let link = hall
            .link(&mira, |link| {
                (link.channel, link.meeting) = (None, Some(meeting.clone()));
            })
            .await;
        let (first, second) = (Guest::new("Sam"), Guest::new("Mo"));
        // Mira is in the call and made its link.
        hall.receive(&mira, &call.id, &link, &first).await;
        assert_eq!(second.knock(&hall, &link).await.0, 200);
        let guest = hall.lobby(&mira, &call.id).await.pop().unwrap().guest;
        let admit = AdmitGuest { guest };
        let lobby = GetLobby {
            call: call.id.clone(),
        };
        assert_eq!(hall.ask(&ears, &lobby).await.unwrap(), None);
        assert_eq!(code(hall.run(&ears, &admit).await), Code::NotFound);
        // In a channel they see the meeting, and still no link of somebody else.
        match hall.ask(&ears, &of_meeting).await {
            Ok(links) => assert!(refused == Code::Denied && links.is_empty()),
            Err(e) => assert_eq!((refused, e.code()), (Code::NotFound, Code::NotFound)),
        }

        // On the list, and off it again.
        let mut screen = hall.server.connect(&ears.token).await;
        open::<Meetings>(&mut screen, "meetings").await;
        let invite = |people: &[&str]| -> UpdateMeeting {
            let change = json!({"meeting": meeting, "people": people});
            serde_json::from_value(change).unwrap()
        };
        hall.run(&mira, &invite(&["theo", "ears"])).await.unwrap();
        let there: LobbyChange = event(&mut screen, "lobby").await;
        let there = there.lobby.unwrap();
        assert_eq!((there.pending.len(), there.admitted.len()), (1, 1));
        let made = hall.ask(&ears, &of_meeting).await.unwrap().remove(0);
        hall.run(&mira, &invite(&["theo"])).await.unwrap();
        let gone: LobbyChange = event(&mut screen, "lobby").await;
        assert_eq!((gone.call, gone.lobby), (call.id.clone(), None));
        assert_eq!(code(hall.run(&ears, &admit).await), Code::NotFound);

        // Mira manages no guests, and answers for them only from inside.
        let mut screen = hall.server.connect(&mira.token).await;
        open::<Meetings>(&mut screen, "meetings").await;
        hall.run(&mira, &invite(&["theo", "sam"])).await.unwrap();
        let there: LobbyChange = event(&mut screen, "lobby").await;
        assert!(there.lobby.is_some());
        hall.run(&mira, &admit).await.unwrap();
        let there: LobbyChange = event(&mut screen, "lobby").await;
        assert_eq!(there.lobby.unwrap().admitted.len(), 2);
        let leave = LeaveCall {
            call: call.id.clone(),
            generation,
        };
        hall.run(&mira, &leave).await.unwrap();
        let gone: LobbyChange = event(&mut screen, "lobby").await;
        assert_eq!(gone.lobby, None);
        // Whoever manages guests and knows its ID ends a link that they can't list.
        hall.run(&ears, &revoke(&made.id)).await.unwrap();
        let ended = hall.ask(&mira, &of_meeting).await.unwrap();
        assert!(ended[0].revoked);
        hall.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_brings_guests_to_a_meeting_that_they_may_not_join() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    doorkeepers(&hall, "ears").await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (ears, boss) = (hall.person("ears").await, hall.person("boss").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")]);
            plan.starts_at -= 6 * MINUTE;
        })
        .await;
    // Nobody has joined the meeting yet, so this is still the call of the channel.
    let (call, _, _) = hall.arrive(&theo, "voice").await;
    let link = hall
        .link(&mira, |link| {
            (link.channel, link.meeting) = (None, Some(meeting.clone()));
        })
        .await;
    let guest = Guest::new("Anna");
    assert_eq!(guest.knock(&hall, &link).await.0, 200);
    let waiting = hall.lobby(&ears, &call).await.pop().unwrap().guest;
    let admit = AdmitGuest { guest: waiting };
    assert_eq!(code(hall.run(&ears, &admit).await), Code::Conflict);
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Pending);
    hall.run(&boss, &admit).await.unwrap();
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Admitted);
    // It is the meeting's now, so the channel isn't enough to see who is there.
    let lobby = GetLobby { call };
    assert_eq!(hall.ask(&ears, &lobby).await.unwrap(), None);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn links_have_limits_and_an_owner() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let make = |change: fn(&mut CreateGuestLink)| {
        let mut link = CreateGuestLink {
            code: secret("agu_"),
            channel: Some(id("voice")),
            meeting: None,
            label: Some("Customer".into()),
            life_ms: Some(400 * HOUR),
            max_uses: Some(1000),
        };
        change(&mut link);
        link
    };
    assert_eq!(code(hall.run(&theo, &make(|_| {})).await), Code::Denied);
    let wrong: [fn(&mut CreateGuestLink); 4] = [
        |link| link.code = "agu_guessable".into(),
        |link| link.channel = None,
        |link| link.meeting = Some(id("m")),
        |link| link.label = Some("a".repeat(MAX_LABEL + 1)),
    ];
    for change in wrong {
        assert_eq!(code(hall.run(&mira, &make(change)).await), Code::Invalid);
    }
    let first = make(|_| {});
    let link = hall.run(&mira, &first).await.unwrap();
    assert_eq!(
        (link.max_uses, link.expires_at),
        (MAX_USES, hall.now() + MAX_LIFE_MS)
    );
    // Nobody gets a link with a code that somebody has already.
    assert_eq!(code(hall.run(&mira, &first).await), Code::Conflict);
    assert_eq!(code(hall.run(&theo, &revoke(&link.id)).await), Code::Denied);
    for _ in 0..4 {
        hall.run(&mira, &make(|_| {})).await.unwrap();
    }
    assert_eq!(code(hall.run(&mira, &make(|_| {})).await), Code::Conflict);
    hall.run(&mira, &revoke(&link.id)).await.unwrap();
    hall.run(&mira, &make(|_| {})).await.unwrap();
    // Those that let nobody in any more take nobody's place.
    hall.sql("UPDATE guest_links SET uses = max_uses").await;
    hall.run(&mira, &make(|_| {})).await.unwrap();
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_link_that_works_is_listed_before_newer_ones_that_do_not() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    hall.link(&mira, |link| link.label = Some("Roofers".into()))
        .await;
    for _ in 0..21 {
        hall.server.advance(1);
        hall.link(&mira, |_| {}).await;
        let newest = links(&hall, &mira, &call).await.remove(0);
        assert_eq!(newest.label, None);
        hall.run(&mira, &revoke(&newest.id)).await.unwrap();
    }
    let all = links(&hall, &mira, &call).await;
    assert_eq!(all[0].label.as_deref(), Some("Roofers"));
    assert!(!all[0].revoked);
    // And not more of the others than before.
    assert_eq!(all.iter().filter(|link| link.revoked).count(), 20);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_is_one_plain_line() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let long: &str = Box::leak("a".repeat(MAX_NAME + 1).into_boxed_str());
    for bad in ["", " \u{200b}\u{202e} ", long] {
        assert_eq!(Guest::new(bad).knock(&hall, &link).await.0, 400, "{bad:?}");
    }
    let odd = Guest::new(" Mira\u{202e}\n (host) ");
    assert_eq!(odd.knock(&hall, &link).await.0, 200);
    assert_eq!(hall.lobby(&mira, &call).await[0].name, "Mira (host)");
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lobby_and_a_call_take_only_so_many() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let owner = hall.person("owner").await;
    hall.sql("UPDATE workspace SET settings = jsonb_set(settings, '{maxCallParticipants}', '50')")
        .await;
    let (call, _, _) = hall.arrive(&owner, "voice").await;
    let link = hall.link(&owner, |link| link.max_uses = Some(25)).await;
    for _ in 0..10 {
        assert_eq!(Guest::new("Mo").knock(&hall, &link).await.0, 200);
    }
    // Ten a minute for one link.
    assert_eq!(Guest::new("Mo").knock(&hall, &link).await.0, 429);
    hall.server.advance(MINUTE);
    // And ten in the lobby.
    assert_eq!(Guest::new("Mo").knock(&hall, &link).await.0, 409);
    let waiting = hall.lobby(&owner, &call).await;
    let admit = |at: usize| AdmitGuest {
        guest: waiting[at].guest.clone(),
    };
    for at in 0..MAX_GUESTS - 1 {
        hall.run(&owner, &admit(at)).await.unwrap();
    }
    // Two for the last place.
    let (one, two) = (admit(MAX_GUESTS - 1), admit(MAX_GUESTS));
    let both = tokio::join!(hall.run(&owner, &one), hall.run(&owner, &two));
    let let_in = [both.0.is_ok(), both.1.is_ok()];
    assert_eq!(let_in.iter().filter(|ok| **ok).count(), 1);
    let guests = "SELECT count(*) FROM guests WHERE status = 'admitted'";
    assert_eq!(hall.count(guests).await, MAX_GUESTS as i64);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hosts_who_answer_at_once_make_one_seat() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, owner) = (hall.person("mira").await, hall.person("owner").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam");
    guest.knock(&hall, &link).await;
    let waiting = hall.lobby(&mira, &call).await.pop().unwrap().guest;
    let admit = AdmitGuest {
        guest: waiting.clone(),
    };
    let deny = DenyGuest { guest: waiting };
    let answers = tokio::join!(
        hall.run(&mira, &admit),
        hall.run(&owner, &admit),
        hall.run(&owner, &deny)
    );
    answers.2.unwrap();
    let admitted = guest.look(&hall).await.status == GuestStatus::Admitted;
    assert_eq!(answers.0.is_ok() ^ answers.1.is_ok(), admitted);
    let seats = hall.see(&mira, &call).await.participants.len();
    assert_eq!(seats, 1 + usize::from(admitted));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_guest_is_out_at_once_and_stays_out() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam");
    let session = hall.receive(&mira, &call, &link, &guest).await;
    let token = connect(&hall, &guest, "guest").await;
    let remove = RemoveGuest { guest: session };
    hall.run(&mira, &remove).await.unwrap();
    hall.run(&mira, &remove).await.unwrap();
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Removed);
    assert_eq!(users(&hall.see(&mira, &call).await), ["mira"]);
    hall.jobs().await;
    assert_eq!(hall.livekit.people(), ["mira#1"]);
    assert!(!hall.livekit.connect(&token));
    // The same browser gets the answer of a link that doesn't exist.
    let again = Guest {
        token: secret("ags_"),
        ..guest.clone()
    };
    assert_eq!(again.knock(&hall, &link).await.0, 404);
    assert_eq!(Guest::new("Mo").knock(&hall, &link).await.0, 200);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_guest_can_show_counts_once_they_are_in() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall.plan(&mira, |_| {}).await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    // Through the door of a meeting, which also hands the list on.
    let join = |person: &crate::world::Person, decodes| JoinMeeting {
        meeting: meeting.clone(),
        client: person.client.clone(),
        takeover: false,
        decodes,
        claim: None,
    };
    let all = vec![VideoCodec::Vp9, VideoCodec::Av1];
    let first = hall.run(&theo, &join(&theo, all.clone())).await;
    let (call, _) = Hall::entered(first.unwrap());
    assert_eq!(call.codecs, VideoCodec::USED);
    let second = hall.run(&mira, &join(&mira, all)).await;
    assert_eq!(Hall::entered(second.unwrap()).0.codecs, VideoCodec::USED);

    let link = hall
        .link(&mira, |link| {
            (link.channel, link.meeting) = (None, Some(meeting.clone()));
        })
        .await;
    let guest = Guest::new("Ada");
    let knock = json!({
        "code": link, "name": guest.name, "client": guest.client,
        "decodes": ["vp9", "h264", "vp8"],
    });
    let (status, _) = hall.post(path::KNOCK, &guest.token, &knock).await;
    assert_eq!(status, 200);
    // Nobody has to give up a sharper picture for someone in the lobby.
    assert_eq!(hall.see(&mira, &call.id).await.codecs, VideoCodec::USED);
    let waiting = hall.lobby(&mira, &call.id).await.remove(0).guest;
    hall.run(&mira, &AdmitGuest { guest: waiting })
        .await
        .unwrap();
    let common = [VideoCodec::Vp8, VideoCodec::Vp9];
    assert_eq!(hall.see(&mira, &call.id).await.codecs, common);
    guest.send::<Value>(&hall, path::LEAVE, json!({})).await;
    assert_eq!(hall.see(&mira, &call.id).await.codecs, VideoCodec::USED);

    // An older page doesn't say anything.
    let older = Guest::new("Grace");
    hall.receive(&mira, &call.id, &link, &older).await;
    assert_eq!(hall.see(&mira, &call.id).await.codecs, [VideoCodec::Vp8]);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moderators_can_silence_a_guest() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, ears) = (hall.person("mira").await, hall.person("ears").await);
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam");
    let session = hall.receive(&mira, &call, &link, &guest).await;
    connect(&hall, &guest, "guest").await;
    let silence = Silence {
        call: call.clone(),
        user: session,
        silenced: true,
    };
    hall.run(&ears, &silence).await.unwrap();
    hall.jobs().await;
    let sources = hall.livekit.sources("guest").unwrap().to_string();
    assert!(!sources.contains("MICROPHONE"), "{sources}");
    let room = guest.look(&hall).await.room.unwrap();
    assert!(!room.rights.speak && room.people[1].silenced);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_waits_or_stays_forever() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |link| link.life_ms = Some(8 * HOUR)).await;
    let (guest, other) = (Guest::new("Sam"), Guest::new("Mo"));
    hall.receive(&mira, &call, &link, &guest).await;
    connect(&hall, &guest, "guest").await;
    other.knock(&hall, &link).await;
    hall.server.advance(LOBBY_MS);
    assert_eq!(other.look(&hall).await.status, GuestStatus::Expired);
    assert!(hall.lobby(&mira, &call).await.is_empty());
    hall.server.advance(STAY_MS - LOBBY_MS);
    assert_eq!(
        hall.post(path::GRANT, &guest.token, &json!({})).await.0,
        404
    );
    hall.both().await;
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Left);
    assert_eq!(users(&hall.see(&mira, &call).await), ["mira"]);
    hall.jobs().await;
    assert_eq!(hall.livekit.people(), ["mira#1"]);
    // Nothing of a visit is kept for long.
    hall.pass(61 * MINUTE).await;
    assert_eq!(hall.count("SELECT count(*) FROM guests").await, 0);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_answers_as_soon_as_something_changes() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam");
    guest.knock(&hall, &link).await;
    let known = guest.look(&hall).await.version;
    let wait = async {
        let body = json!({"known": known});
        let view: GuestView = guest.send(&hall, path::WATCH, body).await;
        view.status
    };
    let answer = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let guest = hall.lobby(&mira, &call).await.pop().unwrap().guest;
        hall.run(&mira, &AdmitGuest { guest }).await.unwrap();
    };
    let both = async { tokio::join!(wait, answer).0 };
    let status = tokio::time::timeout(Duration::from_secs(15), both).await;
    assert_eq!(status.unwrap(), GuestStatus::Admitted);
    hall.close().await;
}

/// The lobby is enough to ask, so anybody with a link could.
#[tokio::test(flavor = "multi_thread")]
async fn many_watches_of_one_guest_end_each_other_and_hold_up_nobody_else() {
    const MANY: usize = 200;
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let link = hall.link(&mira, |_| {}).await;
    let guest = Guest::new("Sam");
    guest.knock(&hall, &link).await;
    let known = guest.look(&hall).await.version;

    let client = reqwest::Client::new();
    let mut watches = tokio::task::JoinSet::new();
    for _ in 0..MANY {
        let request = client
            .post(format!("http://{}{}", hall.server.address, path::WATCH))
            .bearer_auth(&guest.token)
            .header("content-type", "application/json")
            .body(json!({"known": known}).to_string());
        watches.spawn(async move {
            let reply = request.send().await.unwrap();
            (reply.status().as_u16(), reply.text().await.unwrap())
        });
    }
    // Mira works on meanwhile.
    let lobby = GetLobby { call: call.clone() };
    for _ in 0..20 {
        let asked = Instant::now();
        hall.ask(&mira, &lobby).await.unwrap();
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
    let mut next = async |time| tokio::time::timeout(time, watches.join_next()).await;
    for _ in 0..MANY - 3 {
        let ended = next(Duration::from_secs(15)).await.unwrap();
        let (status, answer) = ended.unwrap().unwrap();
        assert_eq!(status, 429, "{answer}");
    }
    // The three newest go on, and hear of what happens in their call.
    assert!(next(Duration::from_millis(500)).await.is_err());
    let waiting = hall.lobby(&mira, &call).await.pop().unwrap().guest;
    let admit = AdmitGuest { guest: waiting };
    hall.run(&mira, &admit).await.unwrap();
    for _ in 0..3 {
        let told = next(Duration::from_secs(5)).await.unwrap();
        let (status, view) = told.unwrap().unwrap();
        let view: GuestView = serde_json::from_str(&view).unwrap();
        assert_eq!((status, view.status), (200, GuestStatus::Admitted));
    }
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_to_a_meeting_follows_the_meeting() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.channel, plan.people) = (None, vec![id("theo")])
        })
        .await;
    let ends_at = hall.now() + 40 * MINUTE;
    let link = hall
        .link(&mira, |link| {
            link.channel = None;
            link.meeting = Some(meeting.clone());
            link.life_ms = Some(MAX_LIFE_MS);
        })
        .await;
    let look = json!({"code": link});
    let preview = async || -> Preview {
        serde_json::from_value(hall.post(path::PREVIEW, "", &look).await.1).unwrap()
    };
    let early = preview().await;
    assert_eq!((early.title.as_deref(), early.open), (Some("Plan"), false));
    assert_eq!(early.opens_at, Some(hall.now() + 5 * MINUTE));
    let guest = Guest::new("Sam");
    assert_eq!(guest.knock(&hall, &link).await.0, 409);
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    // Open, but nobody is there who could answer.
    assert!(!preview().await.open);
    let (call, generation) = hall.enter(&mira, &meeting).await;
    hall.connect(&mira, &call.id, generation).await;
    assert!(preview().await.open);
    hall.receive(&mira, &call.id, &link, &guest).await;
    let room = guest.look(&hall).await.room.unwrap();
    assert_eq!(room.title.as_deref(), Some("Plan"));
    let links = GuestLinks {
        call: None,
        meeting: Some(meeting.clone()),
    };
    let made = hall.ask(&mira, &links).await.unwrap();
    assert_eq!(made[0].expires_at, ends_at + 10 * MINUTE);

    hall.run(&mira, &CancelMeeting { meeting }).await.unwrap();
    assert_eq!(guest.look(&hall).await.status, GuestStatus::Left);
    assert_eq!(hall.post(path::PREVIEW, "", &look).await.0, 404);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visitor_of_the_channel_is_no_guest_of_the_meeting() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let (call, _, _) = hall.arrive(&mira, "voice").await;
    let open = hall.link(&mira, |_| {}).await;
    let (visitor, invited) = (Guest::new("Sam"), Guest::new("Mo"));
    hall.receive(&mira, &call, &open, &visitor).await;
    let token = connect(&hall, &visitor, "guest").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.starts_at) = (true, plan.starts_at - 6 * MINUTE);
        })
        .await;
    let link = hall
        .link(&mira, |link| {
            (link.channel, link.meeting) = (None, Some(meeting.clone()));
        })
        .await;
    // Letting a guest of the meeting in would take the room over without a question.
    let owner = hall.person("owner").await;
    assert_eq!(invited.knock(&hall, &link).await.0, 200);
    let waiting = hall.lobby(&owner, &call).await.pop().unwrap().guest;
    let admit = AdmitGuest { guest: waiting };
    assert_eq!(code(hall.run(&owner, &admit).await), Code::Conflict);
    assert_eq!(visitor.look(&hall).await.status, GuestStatus::Admitted);
    let late = Guest::new("Kim");
    assert_eq!(late.knock(&hall, &open).await.0, 200);
    let mut lobby = hall.lobby(&owner, &call).await.into_iter();
    let late_one = lobby.find(|one| one.name == late.name).unwrap().guest;

    let MeetingEntry::InUse {
        claim,
        count,
        people,
    } = hall.try_join(&mira, &meeting).await.unwrap()
    else {
        panic!("nobody asked");
    };
    // Counted, and not named: there is no account.
    assert_eq!((count, people), (1, Vec::new()));
    let yes = JoinMeeting {
        meeting,
        client: mira.client.clone(),
        takeover: false,
        decodes: vec![],
        claim: Some(claim),
    };
    Hall::entered(hall.run(&mira, &yes).await.unwrap());
    assert_eq!(visitor.look(&hall).await.status, GuestStatus::Displaced);
    hall.jobs().await;
    assert!(!hall.livekit.connect(&token));
    // The link of the channel doesn't lead back, not even for whoever waits already.
    let again = Guest::new("Sam");
    assert_eq!(again.knock(&hall, &open).await.0, 409);
    let admit_late = AdmitGuest { guest: late_one };
    for host in [&mira, &owner] {
        assert_eq!(code(hall.run(host, &admit_late).await), Code::Conflict);
    }
    assert_eq!(late.look(&hall).await.status, GuestStatus::Pending);
    // Now there is nobody to put out.
    hall.run(&owner, &admit).await.unwrap();
    assert_eq!(invited.look(&hall).await.status, GuestStatus::Admitted);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn behind_a_closed_door_only_hosts_let_guests_in() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    // Theo may plan and make links now, and hosts only what is his own.
    hall.sql("INSERT INTO member_roles VALUES ('theo', 'planners')")
        .await;
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall.plan(&mira, |plan| plan.starts_at -= 6 * MINUTE).await;
    hall.server.advance(MINUTE);
    hall.jobs().await;
    let (call, generation) = hall.enter(&theo, &meeting).await;
    hall.connect(&theo, &call.id, generation).await;
    let link = hall.link(&theo, |_| {}).await;
    let (first, second) = (Guest::new("Sam"), Guest::new("Mo"));
    hall.receive(&theo, &call.id, &link, &first).await;

    let lock = LockMeeting {
        meeting,
        locked: true,
    };
    hall.run(&mira, &lock).await.unwrap();
    assert_eq!(second.knock(&hall, &link).await.0, 200);
    let guest = hall.lobby(&theo, &call.id).await.pop().unwrap().guest;
    let admit = AdmitGuest { guest };
    assert_eq!(code(hall.run(&theo, &admit).await), Code::Conflict);
    assert_eq!(second.look(&hall).await.status, GuestStatus::Pending);
    // Whoever is in already stays.
    assert_eq!(first.look(&hall).await.status, GuestStatus::Admitted);
    let (_, generation) = hall.enter(&mira, &lock.meeting).await;
    hall.connect(&mira, &call.id, generation).await;
    hall.link(&mira, |_| {}).await;
    hall.run(&mira, &admit).await.unwrap();
    assert_eq!(second.look(&hall).await.status, GuestStatus::Admitted);
    hall.close().await;
}
