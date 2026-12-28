//! For you.

use aulora_account::fixtures::id;
use serde_json::json;

use super::world::{App, MINUTE, START, meeting, preferences};
use crate::*;

/// Something of each kind.
fn busy() -> App {
    let mut app = App::start();
    app.world.cards.insert("k1".into(), "Paint the signs");
    app.say("dm", "theo", "hi");
    app.say("dm", "theo", "there?");
    app.write("trips", "nina", "@Mira look", |message| {
        message.mentions_me = true
    });
    app.say("trips", "nina", "never mind");
    app.pass(MINUTE);
    let notice = json!({"board": "b1", "card": "k1", "comment": "o", "actor": "theo"});
    app.emit("user:mira", "board.commented", notice);
    app.meet(meeting("t", START + 3_600_000, "scheduled"));
    app
}

#[test]
fn the_list_has_what_is_meant_for_someone() {
    let mut app = busy();
    app.list();
    let expected = [
        "* Theo Park commented on a card",
        "* Nina Finch in #trips",
        "* Theo Park",
        "* Trail plan",
    ];
    assert_eq!(app.rows(), expected);
    let inbox = app.inbox();
    let texts: Vec<_> = inbox
        .entries
        .iter()
        .map(|one| one.text.as_deref())
        .collect();
    let expected = [
        Some("Paint the signs"),
        Some("@Mira look"),
        Some("there?"),
        Some("You are invited"),
    ];
    assert_eq!(texts, expected);
    // Two messages, one entry. It leads to the first of them.
    assert_eq!(inbox.entries[2].count, 2);
    let first = Place::Channel {
        channel: id("dm"),
        message: Some(id("m1")),
    };
    assert_eq!(inbox.entries[2].place, first);
    assert!(!inbox.loading);
    assert_eq!(inbox.as_of, None);
    // Two messages, a mention, a card and a meeting.
    assert_eq!(app.badge(), (5, true));
}

#[test]
fn an_old_list_says_how_old_it_is() {
    let mut app = busy();
    app.list();
    let before = app.rows();
    app.cut();
    let inbox = app.inbox();
    assert!(inbox.as_of.is_some_and(|at| at >= START));
    assert!(!inbox.loading);
    assert_eq!(app.rows(), before);
    app.reconnect();
    assert_eq!(app.inbox().as_of, None);
}

#[test]
fn one_entry_can_be_seen_and_then_all() {
    let mut app = busy();
    app.list();
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "card:k1", now));
    assert_eq!(app.badge().0, 4);
    assert!(app.changes.is_empty(), "the server knows nothing of it");
    app.call(|notices, accounts, now| notices.see(accounts, number, "message:m3", now));
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "chat.mark_read");
    // Up to the mention, and not to what came after it.
    assert_eq!(args, json!({"channel": "trips", "seq": 3}));
    app.call(|notices, accounts, now| notices.see_all(accounts, number, now));
    let mut marked: Vec<_> = app.changes.iter().map(|one| one.3.clone()).collect();
    marked.sort_by_key(|args| args["channel"].to_string());
    let expected = [
        json!({"channel": "dm", "seq": 2}),
        json!({"channel": "trips", "seq": 4}),
    ];
    assert_eq!(marked, expected);
    app.world.read.insert("trips".into(), 4);
    app.read_elsewhere("dm");
    app.emit("user:mira", "read", json!({"id": "trips", "seq": 4}));
    assert_eq!(app.badge(), (0, false));
    // What was seen and is still true stays in the list, below everything new.
    assert_eq!(app.rows(), ["Theo Park commented on a card", "Trail plan"]);
}

#[test]
fn what_is_muted_is_there_and_quiet() {
    let mut app = App::world(|world| {
        world.preferences = preferences(
            &json!({}),
            &json!([{"channel": "general", "preference": {"mute": {"type": "forever"}}}]),
        );
    });
    app.write("general", "theo", "@Mira", |message| {
        message.mentions_me = true
    });
    app.list();
    let inbox = app.inbox();
    assert_eq!(inbox.entries.len(), 1);
    assert!(inbox.entries[0].quiet && inbox.entries[0].new);
    assert_eq!(app.badge(), (0, false));
}

#[test]
fn a_thread_waits_with_the_words_that_name_someone() {
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root, 0);
    let reply = |app: &mut App, text: &str, named: bool| {
        app.write("general", "theo", text, |message| {
            message.thread = Some(id("m1"));
            message.mentions_me = named;
        });
    };
    reply(&mut app, "@Mira you?", true);
    reply(&mut app, "bring shoes", false);
    app.list();
    app.pass(3_000);
    let inbox = app.inbox();
    assert_eq!(inbox.entries.len(), 1);
    assert_eq!(inbox.entries[0].text.as_deref(), Some("@Mira you?"));
    assert_eq!(inbox.entries[0].count, 2);
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "thread:m1", now));
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "chat.see_thread");
    assert_eq!(args, json!({"thread": "m1", "seq": 2}));
}

#[test]
fn a_lost_channel_leaves_the_list_at_once() {
    let mut app = busy();
    app.list();
    app.lose("trips");
    assert!(!app.rows().iter().any(|row| row.contains("trips")));
    // The rest stays.
    assert_eq!(app.rows().len(), 3);
}

#[test]
fn a_lost_workspace_leaves_nothing() {
    let mut app = busy();
    app.list();
    assert!(!app.screen.is_empty());
    let user = aulora_account::fixtures::user(false, &[], false);
    // The next connection says that Mira isn't in it any more.
    app.world.directs.clear();
    let access = json!({"me": null, "channels": [], "more": false});
    app.emit("workspace", "access", access);
    app.pass(1_000);
    assert_eq!(user["member"], false);
    assert!(app.screen.is_empty());
    assert!(app.rows().is_empty());
    assert_eq!(app.badge(), (0, false));
}

#[test]
fn file_notices_are_listed_and_never_in_the_badge() {
    let mut app = App::start();
    app.world.files = json!([{"id": "f", "kind": "conflict", "file": "d1",
        "lines": ["“Budget” changed in two places", "Both versions are kept."], "at": START}]);
    app.emit("user:mira", "file_notice", json!({"id": "f", "file": "d1"}));
    app.list();
    let inbox = app.inbox();
    assert_eq!(inbox.entries[0].title, "“Budget” changed in two places");
    let text = inbox.entries[0].text.as_deref();
    assert_eq!(text, Some("Both versions are kept."));
    assert_eq!(app.badge().0, 0);
}
