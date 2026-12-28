//! What a bot is told about, and when it isn't any more.
use crate::{support::call, world::*};
use aulora_api::{Code, access::*, bots::*, chat::*};
use aulora_backend::{execute, start};
use std::collections::HashSet;

fn kinds(events: &Events) -> Vec<&'static str> {
    events
        .events
        .iter()
        .map(|event| match event.what {
            Happened::Posted { .. } => "posted",
            Happened::Edited { .. } => "edited",
            Happened::Deleted { .. } => "deleted",
            Happened::Reacted { added: true, .. } => "added",
            Happened::Reacted { added: false, .. } => "removed",
        })
        .collect()
}

fn react(message: &Sent, on: bool) -> React {
    React {
        message: message.id.clone(),
        emoji: "👍".into(),
        on,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_hears_what_happens_from_now_on() {
    let Some(server) = workspace().await else {
        return;
    };
    // Without a bot that could ask, nothing is written down.
    run(&server, "mira", text("general", "early"))
        .await
        .unwrap();
    assert_eq!(count(&server, "SELECT count(*) FROM bot_events").await, 0);
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    run(&server, "mira", text("general", "before"))
        .await
        .unwrap();
    let start = events(&server, &session, None).await;
    assert!(start.events.is_empty() && !start.missed && start.version == 1);

    let sent = run(&server, "mira", text("general", "hello"))
        .await
        .unwrap();
    let edit = Edit {
        message: sent.id.clone(),
        body: "hello bot".into(),
    };
    run(&server, "mira", edit).await.unwrap();
    run(&server, "owner", react(&sent, true)).await.unwrap();
    run(&server, "owner", react(&sent, false)).await.unwrap();
    let own = order(&server, &session, &text("general", "pong")).await;
    assert_eq!(own.0, 200);
    let heard = events(&server, &session, Some(start.cursor)).await;
    assert_eq!(
        kinds(&heard),
        ["posted", "edited", "added", "removed", "posted"]
    );
    let own: Vec<bool> = heard.events.iter().map(|event| event.own).collect();
    assert_eq!(own, [false, false, false, false, true]);
    // As it is now, also for the older event.
    let Happened::Posted { message } = &heard.events[0].what else {
        panic!()
    };
    assert_eq!(message.body.as_deref(), Some("hello bot"));
    let Happened::Reacted { user, emoji, .. } = &heard.events[2].what else {
        panic!()
    };
    assert_eq!((user, emoji.as_str()), (&id("owner"), "👍"));
    assert!(
        events(&server, &session, Some(heard.cursor))
            .await
            .events
            .is_empty()
    );

    // Deleted before the bot asked: it never learns what it said.
    let regret = run(&server, "mira", text("general", "regret"))
        .await
        .unwrap();
    let delete = Delete { message: regret.id };
    run(&server, "mira", delete).await.unwrap();
    let gone = events(&server, &session, Some(heard.cursor)).await;
    assert_eq!(kinds(&gone), ["posted", "deleted"]);
    let text = serde_json::to_string(&gone).unwrap();
    assert!(!text.contains("regret"), "{text}");
    let sealed = "SELECT count(*) FROM bot_events WHERE emoji LIKE 'aulora-sse-v1.%'";
    assert_eq!(count(&server, sealed).await, 2);

    // Only bots ask here.
    let (_, token) = server.sign_in("mira").await;
    let bearer = format!("Bearer {token}");
    let empty = Some(serde_json::json!({}));
    let refused = http(&server, "POST", path::EVENTS, &bearer, empty).await;
    assert_eq!(refused.0, 403);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_hears_only_of_what_it_may_read_when_it_asks() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let start = events(&server, &session, None).await.cursor;
    for channel in ["general", "secret", "random"] {
        run(&server, "mira", text(channel, channel)).await.unwrap();
    }
    let channels = |events: &Events| -> Vec<String> {
        let channels = events.events.iter().map(|event| event.channel.to_string());
        channels.collect()
    };
    let heard = events(&server, &session, Some(start)).await;
    assert_eq!(channels(&heard), ["general", "random"]);
    // The same question again, after some of it was taken away.
    grant(&server, "admin", &bot.id, TALKS, Some(&["random"]))
        .await
        .unwrap();
    let session = sign_in(&server, &bot.id).await;
    let heard = events(&server, &session, Some(start)).await;
    assert_eq!(channels(&heard), ["random"]);
    let blind = TALKS.without(Permissions::of(&[Permission::ReadHistory]));
    grant(&server, "admin", &bot.id, blind, None).await.unwrap();
    let heard = events(&server, &session, Some(start)).await;
    assert!(heard.events.is_empty());
    // It still moves on, and doesn't get the rest once it may read again.
    grant(&server, "admin", &bot.id, TALKS, None).await.unwrap();
    let later = events(&server, &session, Some(heard.cursor)).await;
    assert!(later.events.is_empty());
    server.close().await;
}

/// Senders on two servers don't wait for each other, and still nothing is lost.
#[tokio::test(flavor = "multi_thread")]
async fn no_event_slips_in_behind_a_cursor() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let mut cursor = events(&server, &session, None).await.cursor;
    let settings = server.state.settings().clone();
    let (_, second) = start(
        server.state.pool().clone(),
        settings,
        aulora_backend::modules(),
    )
    .await
    .unwrap();
    let mut tasks = Vec::new();
    for n in 0..120 {
        let (caller, _) = server.sign_in(["mira", "owner"][n % 2]).await;
        let state = [&server.state, &second][n / 2 % 2].clone();
        let channel = ["general", "random"][n / 4 % 2];
        let message = call(
            &format!("m-{n}"),
            server.now(),
            &text(channel, &n.to_string()),
        );
        tasks.push(tokio::spawn(async move {
            execute(&state, &caller, &message).await
        }));
    }
    // Two copies of the bot ask all the while.
    let (mut bodies, mut last) = (Vec::new(), 0);
    let sending = tokio::spawn(async move {
        for task in tasks {
            task.await.unwrap().unwrap();
        }
    });
    loop {
        let done = sending.is_finished();
        let (heard, _) = tokio::join!(
            events(&server, &session, Some(cursor)),
            events(&server, &session, Some(cursor))
        );
        for event in &heard.events {
            assert!(event.seq > last);
            last = event.seq;
            let Happened::Posted { message } = &event.what else {
                panic!()
            };
            bodies.push(message.body.clone().unwrap());
        }
        cursor = heard.cursor;
        if done && heard.events.is_empty() {
            break;
        }
    }
    sending.await.unwrap();
    assert_eq!(bodies.len(), 120);
    let distinct: HashSet<String> = bodies.into_iter().collect();
    assert_eq!(distinct.len(), 120);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_learns_that_it_missed_something() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let start = events(&server, &session, None).await.cursor;
    for n in 0..3 {
        run(&server, "mira", text("general", &n.to_string()))
            .await
            .unwrap();
    }
    server.advance(EVENTS_MS / 2);
    run(&server, "mira", text("general", "young"))
        .await
        .unwrap();
    drain(&server).await;
    let heard = events(&server, &session, Some(start)).await;
    assert_eq!((heard.events.len(), heard.missed), (4, false));
    server.advance(EVENTS_MS / 2 + 1);
    drain(&server).await;
    let session = sign_in(&server, &bot.id).await;
    let heard = events(&server, &session, Some(start)).await;
    assert_eq!((heard.events.len(), heard.missed), (1, true));
    let next = events(&server, &session, Some(heard.cursor)).await;
    assert!(!next.missed);
    // A cursor from a database that a backup has replaced.
    let ahead = events(&server, &session, Some(heard.cursor + 1000)).await;
    assert_eq!((ahead.cursor, ahead.missed), (heard.cursor, true));

    // Pages.
    for n in 0..150 {
        run(&server, "mira", text("general", &n.to_string()))
            .await
            .unwrap();
    }
    let first = events(&server, &session, Some(heard.cursor)).await;
    let rest = events(&server, &session, Some(first.cursor)).await;
    assert_eq!((first.events.len(), rest.events.len()), (100, 50));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_can_listen_like_everyone_else() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let mut program = server.connect(&session).await;
    program.subscribe("chat:general", None).await;
    program.next().await;
    program.next().await;
    run(&server, "mira", text("general", "hello"))
        .await
        .unwrap();
    let Some(aulora_api::Server::Event { data, .. }) = program.next().await else {
        panic!()
    };
    assert_eq!(data.unwrap()["body"], "hello");
    program.subscribe("chat:secret", None).await;
    assert!(matches!(
        program.next().await,
        Some(aulora_api::Server::Closed { error, .. }) if error.code == Code::NotFound
    ));
    server.close().await;
}

/// Two people write at once. The one who began first can be done last, and then the older
/// event has the higher place.
#[tokio::test(flavor = "multi_thread")]
async fn an_event_survives_an_older_one_with_a_higher_place() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let session = sign_in(&server, &bot.id).await;
    let start = events(&server, &session, None).await.cursor;
    for body in ["young", "old"] {
        run(&server, "mira", text("general", body)).await.unwrap();
    }
    let both = events(&server, &session, Some(start)).await;
    assert_eq!((both.events.len(), both.missed), (2, false));
    let half = EVENTS_MS / 2;
    let older = format!(
        "UPDATE bot_events SET at = at - {half} WHERE seq = {}",
        both.events[1].seq
    );
    sql(&server, &older).await;
    server.advance(half + 1);
    drain(&server).await;
    let session = sign_in(&server, &bot.id).await;
    let heard = events(&server, &session, Some(start)).await;
    assert!(heard.missed);
    let bodies: Vec<_> = heard
        .events
        .iter()
        .map(|event| match &event.what {
            Happened::Posted { message } => message.body.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [Some("young")]);
    // It isn't told again.
    let next = events(&server, &session, Some(heard.cursor)).await;
    assert!(next.events.is_empty() && !next.missed);
    server.close().await;
}
