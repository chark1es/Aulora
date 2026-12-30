//! What everyone else sees while it happens.
use crate::{
    support::Socket,
    world::{MINUTE, World, id, share, users},
};
use aulora_api::{
    Code, Server,
    access::{AddChannelMember, RemoveChannelMember},
    calls::*,
};

/// Subscribes, and returns the snapshot and the cursor after it.
async fn open(socket: &mut Socket, cursor: Option<i64>) -> (Option<Calls>, i64) {
    socket.subscribe("calls", cursor).await;
    let mut calls = None;
    loop {
        match socket.next().await.unwrap() {
            Server::Snapshot { data, .. } => calls = Some(serde_json::from_value(data).unwrap()),
            Server::Ready { cursor, .. } => return (calls, cursor),
            other => panic!("{other:?}"),
        }
    }
}

/// The next event that this account may see.
async fn next(socket: &mut Socket) -> (String, serde_json::Value) {
    loop {
        match socket.next().await.unwrap() {
            Server::Event {
                kind,
                data: Some(data),
                ..
            } => return (kind, data),
            Server::Event { data: None, .. } => {}
            other => panic!("{other:?}"),
        }
    }
}

async fn change(socket: &mut Socket) -> CallChange {
    let (kind, data) = next(socket).await;
    assert_eq!(kind, "call");
    serde_json::from_value(data).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn others_see_who_comes_shares_and_leaves() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let sam = world.person("sam").await;
    let mut socket = world.server.connect(&sam.token).await;
    let (calls, _) = open(&mut socket, None).await;
    let calls = calls.unwrap();
    assert!(calls.available && calls.calls.is_empty());

    let (call, _) = world.start(&mira, "voice").await;
    let seen = change(&mut socket).await.call.unwrap();
    assert_eq!((&seen.id, users(&seen)), (&call.id, vec!["mira"]));
    // Which device and what rights someone has is their own business.
    let row = &seen.participants[0];
    assert_eq!((&row.client, &row.rights), (&None, &None));
    let (_, generation) = world.join(&theo, &call.id).await;
    let seen = change(&mut socket).await.call.unwrap();
    assert_eq!(users(&seen), ["mira", "theo"]);
    let begin = share(&call.id, generation, "one");
    world.run(&theo, &begin).await.unwrap();
    let seen = change(&mut socket).await.call.unwrap();
    assert_eq!(seen.sharer, Some(id("theo")));
    // What it is called is between them and the server.
    assert!(seen.participants.iter().all(|row| row.share.is_none()));
    let end = EndCall {
        call: call.id.clone(),
    };
    world.run(&theo, &end).await.unwrap();
    let seen = change(&mut socket).await.call.unwrap();
    assert_eq!(seen.status, CallStatus::Ended);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_calls_stay_hidden_until_someone_is_let_in() {
    let Some(world) = World::new().await else {
        return;
    };
    let (theo, sam) = (world.person("theo").await, world.person("sam").await);
    let boss = world.person("boss").await;
    let mut socket = world.server.connect(&sam.token).await;
    open(&mut socket, None).await;
    let (call, _) = world.start(&theo, "den").await;
    // Only an ID that means nothing to them.
    let seen = change(&mut socket).await;
    assert_eq!((seen.id, seen.call), (call.id.clone(), None));

    let add = AddChannelMember {
        channel: id("den"),
        user: id("sam"),
    };
    world.run(&boss, &add).await.unwrap();
    let (kind, data) = next(&mut socket).await;
    assert_eq!(kind, "calls");
    let calls: Calls = serde_json::from_value(data).unwrap();
    assert_eq!(users(&calls.calls[0]), ["theo"]);
    let remove = RemoveChannelMember {
        channel: id("den"),
        user: id("sam"),
    };
    world.run(&boss, &remove).await.unwrap();
    let (kind, data) = next(&mut socket).await;
    assert_eq!(kind, "calls");
    let calls: Calls = serde_json::from_value(data).unwrap();
    assert!(calls.calls.is_empty());

    let stranger = world.person("stranger").await;
    let mut socket = world.server.connect(&stranger.token).await;
    socket.subscribe("calls", None).await;
    let Some(Server::Closed { error, .. }) = socket.next().await else {
        panic!("a stranger can listen");
    };
    assert_eq!(error.code, Code::Denied);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_was_away_forgets_calls_that_are_gone() {
    let Some(world) = World::new().await else {
        return;
    };
    let (mira, sam) = (world.person("mira").await, world.person("sam").await);
    let (call, _) = world.start(&mira, "voice").await;
    let mut socket = world.server.connect(&sam.token).await;
    let (calls, cursor) = open(&mut socket, None).await;
    assert_eq!(calls.unwrap().calls.len(), 1);
    drop(socket);
    let end = EndCall {
        call: call.id.clone(),
    };
    world.run(&mira, &end).await.unwrap();
    world.pass(6 * MINUTE).await;
    assert_eq!(world.count("SELECT count(*) FROM calls").await, 0);

    let mut socket = world.server.connect(&sam.token).await;
    socket.subscribe("calls", Some(cursor)).await;
    let gone = change(&mut socket).await;
    assert_eq!((gone.id, gone.call), (call.id, None));
    world.close().await;
}
