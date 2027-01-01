//! For you.

use aulora_account::fixtures::id;
use aulora_api::Code;
use serde_json::json;

use super::world::{App, HOME, MINUTE, START, meeting, no, preferences};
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
    app.waits("meeting", "t", "planned", None);
    app
}

#[test]
fn the_list_has_what_is_meant_for_someone() {
    let mut app = busy();
    app.list();
    let expected = [
        "* Trail plan",
        "* Theo Park commented on a card",
        "* Nina Finch in #trips",
        "* Theo Park",
    ];
    assert_eq!(app.rows(), expected);
    let inbox = app.inbox();
    let texts: Vec<_> = inbox
        .entries
        .iter()
        .map(|one| one.text.as_deref())
        .collect();
    let expected = [
        Some("You are invited"),
        Some("Paint the signs"),
        Some("@Mira look"),
        Some("there?"),
    ];
    assert_eq!(texts, expected);
    // Two messages, one entry. It leads to the first of them.
    assert_eq!(inbox.entries[3].count, 2);
    let first = Place::Channel {
        channel: id("dm"),
        message: Some(id("m1")),
    };
    assert_eq!(inbox.entries[3].place, first);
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
    let at = app.server_now() - 1_000;
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "notifications.see_for_you");
    assert_eq!(args, json!({"entries": ["card-k1"], "until": at}));
    assert_eq!(app.badge().0, 4);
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
        json!({"entries": null, "until": at}),
    ];
    assert_eq!(marked, expected);
    app.world.read.insert("trips".into(), 4);
    app.read_elsewhere("dm");
    app.emit("user:mira", "read", json!({"id": "trips", "seq": 4}));
    assert_eq!(app.badge(), (0, false));
    // What was seen and is still true stays in the list, below everything new.
    assert_eq!(app.rows(), ["Trail plan", "Theo Park commented on a card"]);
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

fn closes(app: &mut App) {
    let number = app.number();
    app.call(|notices, accounts, now| notices.list(accounts, number, false, now));
}

/// Nobody has the list open when that happens.
#[test]
fn a_list_that_is_opened_again_has_the_words_of_now() {
    let mut app = App::start();
    app.say("dm", "theo", "one");
    let gone = app.say("dm", "theo", "two");
    app.list();
    let text = |app: &App| app.inbox().entries[0].text.clone();
    assert_eq!(text(&app).as_deref(), Some("two"));
    closes(&mut app);
    app.delete(&gone);
    app.list();
    assert_eq!(text(&app).as_deref(), Some("one"));
    closes(&mut app);
    app.say("dm", "theo", "three");
    app.list();
    assert_eq!(text(&app).as_deref(), Some("three"));
}

/// No count says that a message is another one now, and nobody tells.
#[test]
fn words_that_were_edited_dont_stay() {
    let mut app = App::start();
    let own = app.say("dm", "theo", "Meet at 10");
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    let reply = app.write("general", "theo", "@Mira at 10", |message| {
        message.thread = Some(id(&root));
        message.mentions_me = true;
    });
    app.list();
    app.pass(3_000);
    let texts = |app: &App| {
        let entries = app.inbox().entries.into_iter();
        let mut texts: Vec<_> = entries.filter_map(|one| one.text).collect();
        texts.sort();
        texts
    };
    assert_eq!(texts(&app), ["@Mira at 10", "Meet at 10"]);
    closes(&mut app);
    app.edit(&own, "Meet at 11");
    app.edit(&reply, "@Mira at 11");
    app.list();
    assert_eq!(texts(&app), ["@Mira at 11", "Meet at 11"]);
    // The same while somebody has it open.
    app.edit(&own, "Meet at 12");
    app.edit(&reply, "@Mira at 12");
    app.pass(MINUTE);
    assert_eq!(texts(&app), ["@Mira at 12", "Meet at 12"]);
}

/// The list of threads from before is still on its way.
#[test]
fn an_older_answer_brings_no_deleted_thread_back() {
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    let only = app.write("general", "theo", "@Mira you?", |message| {
        message.thread = Some(id(&root));
        message.mentions_me = true;
    });
    app.list();
    app.pass(3_000);
    assert_eq!(app.rows().len(), 1);
    app.slow.insert("chat.threads");
    app.emit("user:mira", "threads", json!({}));
    app.pass(1_000);
    app.slow.clear();
    app.delete(&only);
    app.pass(3_000);
    assert!(app.rows().is_empty());
    app.answer_all();
    assert!(app.rows().is_empty());
}

/// More than the server counts, so the numbers are the same afterwards.
#[test]
fn a_deleted_message_among_a_hundred_doesnt_stay() {
    for is_open in [true, false] {
        let mut app = App::start();
        for at in 1..=100 {
            app.add("dm", "theo", &format!("line {at}"), |_| {});
        }
        app.say("dm", "theo", "line 101");
        app.list();
        let text = |app: &App| app.inbox().entries[0].text.clone();
        assert_eq!(text(&app).as_deref(), Some("line 100"));
        if !is_open {
            closes(&mut app);
        }
        app.delete("m100");
        assert_ne!(text(&app).as_deref(), Some("line 100"));
        app.list();
        assert_ne!(text(&app).as_deref(), Some("line 100"));
    }
}

/// What the server refuses to say again isn't there any more.
#[test]
fn words_without_an_answer_dont_stay() {
    let mut app = App::start();
    app.say("dm", "theo", "one");
    app.list();
    app.slow.insert("chat.history");
    closes(&mut app);
    app.list();
    let text = |app: &App| app.inbox().entries[0].text.clone();
    assert_eq!(text(&app).as_deref(), Some("one"));
    app.refuse_all();
    assert_eq!(text(&app), None);
}

/// The answer for what was there before is still on its way.
#[test]
fn an_older_answer_takes_the_place_of_no_newer_one() {
    let mut app = App::start();
    app.say("dm", "theo", "one");
    let gone = app.say("dm", "theo", "two");
    app.slow.insert("chat.history");
    app.list();
    app.slow.clear();
    app.delete(&gone);
    let text = |app: &App| app.inbox().entries[0].text.clone();
    assert_eq!(text(&app).as_deref(), Some("one"));
    app.answer_all();
    assert_eq!(text(&app).as_deref(), Some("one"));
}

#[test]
fn a_deleted_reply_leaves_the_row_of_its_thread() {
    for is_open in [true, false] {
        let mut app = App::start();
        let root = app.say("general", "mira", "who comes?");
        app.world.threads.insert(root, 0);
        let reply = |app: &mut App, text: &str, named: bool| {
            app.write("general", "theo", text, |message| {
                message.thread = Some(id("m1"));
                message.mentions_me = named;
            })
        };
        reply(&mut app, "bring shoes", false);
        let gone = reply(&mut app, "@Mira you?", true);
        app.list();
        app.pass(3_000);
        let has = |app: &App, words: &str| {
            let entries = app.inbox().entries;
            let mut texts = entries.iter().filter_map(|one| one.text.as_deref());
            texts.any(|text| text == words)
        };
        assert!(has(&app, "@Mira you?"));
        if !is_open {
            closes(&mut app);
        }
        app.delete(&gone);
        app.pass(3_000);
        assert!(!has(&app, "@Mira you?"));
        app.list();
        app.pass(3_000);
        assert!(!has(&app, "@Mira you?"));
    }
}

/// Somebody has older threads open too, and nothing of the first page may stay there.
#[test]
fn a_deleted_reply_leaves_no_thread_among_the_older_ones() {
    let mut app = App::world(|world| world.page = 2);
    let mut replies = vec![];
    for at in 0..5 {
        let root = app.say("general", "mira", &format!("root {at}"));
        app.pass(MINUTE);
        app.world.threads.insert(root.clone(), 0);
        replies.push(
            app.write("general", "theo", &format!("reply {at}"), |message| {
                message.thread = Some(id(&root));
            }),
        );
    }
    app.list();
    app.pass(5_000);
    let number = app.number();
    app.call(|notices, accounts, now| notices.older(accounts, number, now));
    let count = |app: &App| {
        let entries = app.inbox().entries.into_iter();
        entries.filter(|one| one.kind == Kind::Thread).count()
    };
    assert_eq!(count(&app), 4);
    let has = |app: &App, words: &str| {
        let entries = app.inbox().entries.into_iter();
        let mut texts = entries.filter_map(|one| one.text);
        texts.any(|text| text == words)
    };
    // The first is on the first page, and the other one isn't.
    for (at, left) in [(4, 4), (1, 3)] {
        app.delete(&replies[at]);
        app.pass(5_000);
        assert_eq!(count(&app), left);
        for words in [format!("reply {at}"), format!("root {at}")] {
            assert!(!has(&app, &words), "{words}");
        }
    }
    assert!(!app.inbox().loading_threads);
}

/// The list has the words of thirty.
#[test]
fn a_thread_without_words_can_be_seen_too() {
    for others in [0, 19, 25, 150] {
        sees_a_bare_thread(others);
    }
}

/// So many others reply right after a new mention, which the list doesn't have yet.
fn sees_a_bare_thread(others: usize) {
    let mut app = App::start();
    app.quit();
    for _ in 0..31 {
        let root = app.say("general", "mira", "who comes?");
        app.world.threads.insert(root.clone(), 0);
        app.write("general", "theo", "@Mira you?", |message| {
            message.thread = Some(id(&root));
            message.mentions_me = true;
        });
    }
    // Too old to be announced.
    app.pass(20 * MINUTE);
    app.launch();
    app.list();
    app.pass(3_000);
    let entries = app.inbox().entries.into_iter();
    let bare: Vec<_> = entries
        .filter(|one| one.text.as_deref() == Some("who comes?"))
        .collect();
    let [bare] = &bare[..] else {
        panic!("{bare:?}");
    };
    let Place::Thread { thread, .. } = &bare.place else {
        panic!("{bare:?}");
    };
    // This one isn't in the list yet, so nobody has seen it.
    app.add("general", "theo", "@Mira hello?", |message| {
        message.thread = Some(thread.clone());
        message.mentions_me = true;
    });
    // One answer has the newest twenty, and then the mention isn't among them.
    for _ in 0..others {
        app.add("general", "nina", "and on", |message| {
            message.thread = Some(thread.clone());
        });
    }
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, &bare.id, now));
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "chat.see_thread");
    let root: i64 = thread.as_str()[1..].parse().unwrap();
    assert_eq!(args, json!({"thread": thread, "seq": root + 1}), "{others}");
}

/// More than one answer has, and the mention is the last of them.
#[test]
fn a_mention_behind_a_hundred_messages_is_seen_with_the_others() {
    for one in [true, false] {
        let mut app = App::start();
        for _ in 0..100 {
            app.add("trips", "nina", "and on", |_| {});
        }
        app.write("trips", "theo", "@Mira look", |message| {
            message.mentions_me = true;
        });
        app.list();
        assert_eq!(app.rows(), ["* 1 mention in #trips"]);
        let number = app.number();
        app.call(|notices, accounts, now| match one {
            true => notices.see(accounts, number, "channel:trips", now),
            false => notices.see_all(accounts, number, now),
        });
        let (name, args) = app.settle_change(None);
        assert_eq!(name, "chat.mark_read");
        assert_eq!(args, json!({"channel": "trips", "seq": 101}));
    }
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
    let access = json!({"me": null, "channels": [], "more": false});
    app.emit("workspace", "access", access);
    app.pass(1_000);
    assert!(app.screen.is_empty());
    assert!(app.rows().is_empty());
    assert_eq!(app.badge(), (0, false));
}

#[test]
fn file_notices_are_listed_and_never_in_the_badge() {
    let mut app = App::start();
    app.world.files = json!([
        {"id": "f", "entry": "e1", "kind": "conflict", "file": "d1", "at": START + 1,
            "lines": ["“Budget” changed in two places", "Both versions are kept."]},
        // From before the server had them on its list.
        {"id": "g", "kind": "conflict", "file": "d2", "at": START, "lines": ["An old one"]},
    ]);
    app.waits("file", "e1", "told", None);
    app.emit("user:mira", "file_notice", json!({"id": "f", "file": "d1"}));
    app.list();
    let inbox = app.inbox();
    assert_eq!(inbox.entries[0].title, "“Budget” changed in two places");
    let text = inbox.entries[0].text.as_deref();
    assert_eq!(text, Some("Both versions are kept."));
    let rows = ["* “Budget” changed in two places", "An old one"];
    assert_eq!(app.rows(), rows);
    assert_eq!(app.badge().0, 0);
    // Seen here is seen on every device, as with everything else.
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "file:f", now));
    assert_eq!(app.rows(), ["“Budget” changed in two places", "An old one"]);
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "notifications.see_for_you");
    assert_eq!(args["entries"], json!(["file-e1"]));
}

#[test]
fn what_was_seen_on_another_device_is_seen_here() {
    let mut app = App::start();
    app.world.cards.insert("k1".into(), "Paint the signs");
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice);
    assert_eq!((app.screen.len(), app.badge().0), (1, 1));
    let until = app.server_now();
    app.emit(
        "for_you:mira",
        "seen",
        json!({"entries": null, "until": until}),
    );
    assert_eq!((app.screen.len(), app.badge().0), (0, 0));
    assert_eq!(app.rows(), ["Theo Park assigned a card to you"]);
    // Something new about the same card is new everywhere.
    app.pass(2 * MINUTE);
    app.waits("card", "k1", "commented", Some("nina"));
    assert_eq!(app.rows(), ["* Nina Finch commented on a card"]);
    // The card is deleted.
    app.world.waits.clear();
    app.emit(
        "for_you:mira",
        "entry",
        json!({"id": "card-k1", "entry": null}),
    );
    assert!(app.rows().is_empty());
    assert!(app.changes.is_empty(), "nobody has seen anything here");
}

#[test]
fn whatever_someone_looks_at_is_seen_when_it_comes() {
    let mut app = App::start();
    app.world.cards.insert("k1".into(), "Paint the signs");
    app.front(vec![Place::Card {
        board: None,
        card: id("k1"),
    }]);
    app.waits("card", "k1", "commented", Some("theo"));
    assert_eq!(app.badge().0, 0);
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "notifications.see_for_you");
    assert_eq!(args["entries"], json!(["card-k1"]));
}

#[test]
fn a_mark_that_the_server_refuses_goes_back() {
    let mut app = busy();
    let (number, before) = (app.number(), app.badge());
    app.call(|notices, accounts, now| notices.see(accounts, number, "card:k1", now));
    assert_eq!(app.badge().0, before.0 - 1);
    app.settle_change(Some(no(Code::Denied, "Not now.")));
    assert_eq!(app.badge(), before);
    assert_eq!(app.says.len(), 1);
}

#[test]
fn the_last_list_is_there_without_a_connection() {
    let mut app = busy();
    app.list();
    app.pass(10_000);
    let before = app.rows();
    app.quit();
    app.online = false;
    app.launch();
    let inbox = app.inbox();
    assert_eq!(app.rows(), before);
    assert!(!inbox.loading && !inbox.more_threads);
    let at = inbox.as_of.expect("it says how old it is");
    assert!(at < app.server_now());
    let texts = inbox.entries.iter().map(|one| one.text.as_deref());
    assert!(texts.into_iter().any(|text| text == Some("@Mira look")));
    // What the server keeps can be marked now, and it hears of that later. Messages can't.
    let can: Vec<bool> = inbox.entries.iter().map(|one| one.can_be_seen).collect();
    assert_eq!(can, [true, true, false, false]);
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "card:k1", now));
    assert_eq!(app.rows()[1], "Theo Park commented on a card");
    app.quit();
    app.launch();
    assert_eq!(app.rows()[1], "Theo Park commented on a card");
    app.reconnect();
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "notifications.see_for_you");
    assert_eq!(args["entries"], json!(["card-k1"]));
    assert_eq!(app.inbox().as_of, None);
}

/// The store can't be read for a while, and the app goes on without it. That isn't an empty store.
#[test]
fn a_mark_waits_in_a_store_that_cant_be_read_at_first() {
    let mut app = busy();
    app.list();
    app.pass(10_000);
    app.quit();
    app.online = false;
    app.launch();
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "card:k1", now));
    app.quit();
    app.lets_leases_run_out();
    app.launch();
    // Long enough for the app to give up waiting, and to have something of its own to write.
    app.pass(MINUTE);
    app.store(HOME).authorize().unwrap();
    app.reconnect();
    app.pass(MINUTE);
    let marks = |app: &App| {
        let all = app.changes.iter();
        let all = all.filter(|(_, _, name, _)| name == "notifications.see_for_you");
        all.map(|(.., args)| args["entries"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(marks(&app), [json!(["card-k1"])]);
}

#[test]
fn older_threads_come_when_someone_wants_them() {
    let mut app = App::world(|world| world.page = 2);
    let mut roots = vec![];
    for at in 0..5 {
        let root = app.say("general", "theo", &format!("root {at}"));
        app.pass(MINUTE);
        app.write("general", "mira", "me too", |message| {
            message.thread = Some(id(&root));
        });
        app.world.threads.insert(root.clone(), 0);
        roots.push(root);
    }
    app.list();
    app.pass(5_000);
    let threads = |app: &App| {
        let all = app.inbox().entries.into_iter();
        let all = all.filter(|one| one.kind == Kind::Thread);
        all.map(|one| one.id).collect::<Vec<_>>()
    };
    let named = |wanted: &[usize]| {
        let all = wanted.iter().map(|at| format!("thread:{}", roots[*at]));
        all.collect::<Vec<_>>()
    };
    let older = |app: &mut App| {
        let number = app.number();
        app.call(|notices, accounts, now| notices.older(accounts, number, now));
    };
    assert_eq!(threads(&app), named(&[4, 3]));
    assert!(app.inbox().more_threads);
    older(&mut app);
    assert_eq!(threads(&app), named(&[4, 3, 2, 1]));
    assert!(app.inbox().more_threads && !app.inbox().loading_threads);
    // One of them is the newest now, and the one that it pushed off its page stays.
    app.pass(MINUTE);
    app.write("general", "theo", "still?", |message| {
        message.thread = Some(id(&roots[1]));
    });
    app.emit("user:mira", "threads", json!({}));
    app.pass(5_000);
    assert_eq!(threads(&app), named(&[1, 4, 3, 2]));
    older(&mut app);
    assert_eq!(threads(&app), named(&[1, 4, 3, 2, 0]));
    assert!(!app.inbox().more_threads);
    // Whoever comes back begins with the newest.
    let number = app.number();
    app.call(|notices, accounts, now| notices.list(accounts, number, false, now));
    assert_eq!(threads(&app), named(&[1, 4]));
}
