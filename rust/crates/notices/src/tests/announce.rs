//! What is announced, and that it is announced once.

use aulora_account::fixtures::id;
use aulora_api::notifications::{Level, Mute};
use serde_json::json;

use super::world::{App, MINUTE, at, preferences};
use crate::*;

#[test]
fn a_message_is_announced_with_a_way_to_it() {
    let mut app = App::start();
    let own = app.say("general", "theo", "**Lunch** at `noon`?");
    assert_eq!(app.sees(), [("Theo Park in #general", "Lunch at noon?")]);
    let notice = app.screen[0].clone();
    assert_eq!(notice.kind, Kind::Message);
    assert_eq!(notice.cue, Some(Cue::Message));
    let place = Place::Channel {
        channel: id("general"),
        message: Some(id(&own)),
    };
    assert_eq!(notice.place, place);
    // A click takes it away and leads there.
    let mut went = None;
    app.call(|notices, accounts, now| {
        let (place, step) = notices.touched(accounts, &notice.id, now);
        went = place;
        step
    });
    assert_eq!(went, Some((app.number(), place)));
    // Nobody hears of it again, whatever happens.
    app.pass(5 * MINUTE);
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_conversation_needs_no_place_and_ones_own_words_no_notice() {
    let mut app = App::start();
    app.say("dm", "theo", "hi");
    assert_eq!(app.sees(), [("Theo Park", "hi")]);
    app.say("dm", "mira", "hello");
    app.write("general", "theo", "", |message| {
        message.system = Some(aulora_api::chat::System {
            kind: "pin".into(),
            target: None,
        });
    });
    assert_eq!(app.shown.len(), 1);
}

/// They wrote on another device while this one was away.
#[test]
fn ones_own_last_words_hide_nobody_elses() {
    let mut app = App::start();
    app.cut();
    app.write("general", "theo", "@Mira look", |message| {
        message.mentions_me = true;
    });
    app.say("general", "mira", "On my way");
    app.reconnect();
    assert_eq!(app.sees(), [("Theo Park in #general", "@Mira look")]);
    // Once is enough, however much they write.
    app.say("general", "mira", "Nearly there");
    assert_eq!(app.shown.len(), 1);
}

/// Mira wants to hear only of what names them.
fn only_mentions() -> App {
    let only = preferences(&json!({"level": "mentions"}), &json!([]));
    App::world(|world| world.preferences = only)
}

fn asks(app: &App, query: &str) -> usize {
    app.asked.iter().filter(|asked| *asked == query).count()
}

/// It names them, and so many others come after it before this device hears of any.
fn burst(app: &mut App, others: usize, thread: Option<&str>, between: u64) {
    app.cut();
    app.write("general", "theo", "@Mira look", |message| {
        message.mentions_me = true;
        message.thread = thread.map(id);
    });
    app.pass(between);
    for _ in 1..others {
        app.add("general", "nina", "me too", |message| {
            message.thread = thread.map(id);
        });
    }
    app.write("general", "nina", "me too", |message| {
        message.thread = thread.map(id);
    });
    app.reconnect();
}

#[test]
fn a_mention_is_found_behind_many_other_messages() {
    let mut app = only_mentions();
    burst(&mut app, 130, None, 0);
    assert_eq!(app.sees(), [("Theo Park in #general", "@Mira look")]);
    // The newest twenty, and two pages of up to a hundred.
    assert_eq!(asks(&app, "chat.history"), 3);
    // It was looked at, and what comes next needs no way back.
    app.say("general", "nina", "and me");
    assert_eq!((app.shown.len(), asks(&app, "chat.history")), (1, 4));
}

#[test]
fn a_mention_is_found_behind_many_replies_in_its_thread() {
    let mut app = only_mentions();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    burst(&mut app, 30, Some(root.as_str()), 0);
    let title = "Theo Park in a thread in #general";
    assert_eq!(app.sees(), [(title, "@Mira look")]);
}

/// Nobody looks through a whole channel for it.
#[test]
fn the_way_back_to_a_mention_ends() {
    // It is too old to be announced, so nobody looks at what came before the page that it is on.
    let mut app = only_mentions();
    for _ in 0..150 {
        app.add("general", "nina", "earlier", |_| {});
    }
    burst(&mut app, 130, None, 11 * MINUTE);
    assert_eq!((app.shown.len(), asks(&app, "chat.history")), (0, 3));
    // There are too many.
    let mut app = only_mentions();
    burst(&mut app, 600, None, 0);
    assert_eq!((app.shown.len(), asks(&app, "chat.history")), (0, 5));
    // It still waits in the list, and counts.
    assert_eq!(app.badge().0, 1);
}

#[test]
fn two_messages_of_one_moment_are_both_announced() {
    let mut app = App::start();
    app.say("general", "mira", "Who has the key?");
    app.at_once("general", "theo", "I do");
    app.at_once("general", "nina", "Me too");
    let seen = [
        ("Theo Park in #general", "I do"),
        ("Nina Finch in #general", "Me too"),
    ];
    assert_eq!(app.sees(), seen);
}

#[test]
fn what_was_there_before_the_first_sign_in_is_only_unread() {
    let mut app = App::start();
    app.quit();
    app.wipe();
    app.pass(1_000);
    app.add("general", "theo", "before", |_| {});
    app.pass(1_000);
    app.launch();
    assert!(app.shown.is_empty());
    assert_eq!(app.badge(), (0, true));
    app.say("general", "theo", "after");
    assert_eq!(app.sees(), [("Theo Park in #general", "after")]);
}

#[test]
fn a_restart_announces_nothing_twice_and_only_what_is_recent() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    assert_eq!(app.shown.len(), 1);
    app.quit();
    app.pass(1_000);
    app.add("general", "theo", "two", |_| {});
    app.launch();
    let bodies: Vec<&str> = app.shown.iter().map(|one| one.body.as_str()).collect();
    assert_eq!(bodies, ["one", "two"]);
    app.quit();
    app.add("general", "theo", "three", |_| {});
    // The night passes. It waits, and nobody is told at breakfast.
    app.pass(8 * 60 * MINUTE);
    app.launch();
    assert_eq!(app.shown.len(), 2);
    assert_eq!(app.badge(), (0, true));
}

#[test]
fn a_notice_from_before_a_restart_still_leads_somewhere_and_goes_once_it_is_read() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.say("trips", "theo", "two");
    let old = app.screen[0].id.clone();
    app.quit();
    app.launch();
    app.call(|notices, accounts, now| {
        let (place, step) = notices.touched(accounts, &old, now);
        assert!(place.is_some());
        step
    });
    assert_eq!(
        app.screen.len(),
        2,
        "the system takes away what was clicked"
    );
    app.read_elsewhere("trips");
    assert_eq!(app.sees(), [("Theo Park in #general", "one")]);
}

#[test]
fn many_at_once_are_one_notice() {
    let mut app = App::start();
    app.cut();
    for text in ["a", "b", "c", "d", "e"] {
        app.say("general", "theo", text);
    }
    app.reconnect();
    assert_eq!(app.sees(), [("#general", "5 new messages")]);
    let first = Place::Channel {
        channel: id("general"),
        message: Some(id("m1")),
    };
    assert_eq!(app.screen[0].place, first);
}

#[test]
fn offline_nothing_is_lost_and_nothing_comes_twice() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.cut();
    app.say("general", "nina", "two");
    app.reconnect();
    assert_eq!(app.shown.len(), 2);
    app.cut();
    app.reconnect();
    assert_eq!(app.shown.len(), 2);
}

#[test]
fn what_is_in_front_of_someone_isnt_announced() {
    let mut app = App::start();
    // Two windows. Only one can have the focus, and both tabs in it are visible.
    app.front(vec![at("general"), at("trips")]);
    app.say("general", "theo", "one");
    app.say("trips", "theo", "two");
    assert!(app.shown.is_empty());
    app.say("dm", "theo", "three");
    assert_eq!(app.sees(), [("Theo Park", "three")]);
    // The conversation comes to the front, so its notice goes.
    app.front(vec![at("dm")]);
    assert!(app.screen.is_empty());
    // Nobody looks any more. What was visible before isn't news now.
    app.front(vec![]);
    app.pass(MINUTE);
    assert_eq!(app.shown.len(), 1);
    app.say("general", "theo", "four");
    assert_eq!(app.sees(), [("Theo Park in #general", "four")]);
}

#[test]
fn reading_elsewhere_takes_the_notice_away() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.say("trips", "nina", "two");
    app.read_elsewhere("general");
    assert_eq!(app.sees(), [("Nina Finch in #trips", "two")]);
}

#[test]
fn a_deleted_message_disappears_from_the_screen() {
    let mut app = App::start();
    let own = app.say("general", "theo", "oh no");
    app.delete(&own);
    app.pass(1_000);
    assert!(app.screen.is_empty());
}

#[test]
fn nothing_is_announced_after_access_was_lost() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.slow.insert("chat.history");
    app.say("trips", "theo", "secret");
    app.say("general", "theo", "secret too");
    app.lose("trips");
    app.lose("general");
    // What was shown before goes too.
    assert!(app.screen.is_empty());
    // The answers were on their way, with all of it.
    app.answer_all();
    app.pass(MINUTE);
    assert_eq!(app.shown.len(), 1);
    assert_eq!(app.badge(), (0, false));
}

#[test]
fn a_busy_server_is_asked_again() {
    let mut app = App::start();
    app.slow.insert("chat.history");
    app.say("general", "theo", "one");
    app.too_busy();
    assert!(app.shown.is_empty());
    app.pass(6_000);
    assert_eq!(app.sees(), [("Theo Park in #general", "one")]);
}

#[test]
fn a_notice_waits_for_the_name_but_not_for_long() {
    let mut app = App::start();
    app.slow.insert("people.by_id");
    app.say("general", "nina", "one");
    assert!(app.shown.is_empty());
    app.pass(5_000);
    assert_eq!(app.sees(), [("Someone in #general", "one")]);
    app.answer_all();
    app.say("general", "nina", "two");
    assert_eq!(app.sees()[1].0, "Nina Finch in #general");
}

#[test]
fn a_reply_that_names_someone_leads_into_its_thread() {
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    app.write("general", "theo", "@Mira me", |message| {
        message.thread = Some(id("m1"));
        message.mentions_me = true;
    });
    app.pass(3_000);
    assert_eq!(
        app.sees(),
        [("Theo Park in a thread in #general", "@Mira me")]
    );
    let place = Place::Thread {
        channel: id("general"),
        thread: id(&root),
        message: Some(id("m2")),
    };
    assert_eq!(app.screen[0].place, place);
    assert_eq!(app.badge(), (1, false));
    // They look at it on another device.
    app.world.threads.insert(root, 2);
    app.emit("user:mira", "threads", json!({}));
    app.pass(1_000);
    assert!(app.screen.is_empty());
    assert_eq!(app.badge(), (0, false));
}

#[test]
fn a_reply_is_announced_to_those_who_follow_the_thread() {
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    let reply = |app: &mut App| {
        app.write("general", "nina", "me", |message| {
            message.thread = Some(id("m1"));
        });
        app.pass(3_000);
    };
    reply(&mut app);
    assert_eq!(app.sees(), [("Nina Finch in a thread in #general", "me")]);
    // An open channel doesn't show its threads, and an open thread does.
    app.front(vec![at("general")]);
    reply(&mut app);
    assert_eq!(app.shown.len(), 2);
    let thread = Place::Thread {
        channel: id("general"),
        thread: id(&root),
        message: None,
    };
    app.front(vec![thread]);
    reply(&mut app);
    assert_eq!(app.shown.len(), 2);
}

/// Nobody tells the app of anything there. It only asks for the counts now and then, and none of
/// them says that there was a reply.
#[test]
fn a_reply_in_a_channel_without_a_stream_is_announced_too() {
    for is_alone in [true, false] {
        let mut app = App::start();
        let root = app.say("general", "mira", "who comes?");
        app.world.threads.insert(root.clone(), 0);
        app.pass(5_000);
        app.follows_no_more("general");
        app.write("general", "nina", "me", |message| {
            message.thread = Some(id(&root));
        });
        if !is_alone {
            app.say("general", "theo", "good morning");
        }
        app.pass(5_000);
        assert!(app.shown.is_empty());
        app.asks_for_counts("general");
        app.pass(3_000);
        let titles: Vec<&str> = app.shown.iter().map(|one| &*one.title).collect();
        let expected = "Nina Finch in a thread in #general";
        assert!(titles.contains(&expected), "{titles:?}");
        // The same counts once more are no news.
        let asked = app
            .asked
            .iter()
            .filter(|one| *one == "chat.threads")
            .count();
        app.asks_for_counts("general");
        app.pass(3_000);
        let then = app
            .asked
            .iter()
            .filter(|one| *one == "chat.threads")
            .count();
        assert_eq!(then, asked);
    }
}

/// Threads with a mention that nobody has seen come first, and a page has room for two.
#[test]
fn a_reply_is_announced_although_older_mentions_fill_the_page() {
    for mentions in [1, 3] {
        let mut app = App::world(|world| world.page = 2);
        let mut threads = vec![];
        for _ in 0..mentions + 2 {
            let root = app.say("general", "mira", "who comes?");
            app.world.threads.insert(root.clone(), 0);
            threads.push(root);
        }
        let quiet = threads.split_off(mentions);
        let reply = |app: &mut App, root: &str, text: &str, named: bool| {
            app.write("general", "nina", text, |message| {
                message.thread = Some(id(root));
                message.mentions_me = named;
            });
        };
        for root in &threads {
            reply(&mut app, root, "@Mira you?", true);
        }
        app.pass(5 * MINUTE);
        assert_eq!(app.shown.len(), mentions);
        reply(&mut app, &quiet[0], "one", false);
        reply(&mut app, &quiet[1], "two", false);
        app.pass(3_000);
        let bodies = |app: &App| {
            let new = app.shown[mentions..].iter();
            let mut bodies: Vec<String> = new.map(|one| one.body.clone()).collect();
            bodies.sort();
            bodies
        };
        assert_eq!(bodies(&app), ["one", "two"], "{mentions}");
        // Nothing comes twice, and the next one comes too.
        reply(&mut app, &quiet[0], "three", false);
        app.pass(3_000);
        app.emit("user:mira", "threads", json!({}));
        app.pass(3_000);
        assert_eq!(bodies(&app), ["one", "three", "two"], "{mentions}");
    }
}

fn replies_to(app: &mut App, root: &str, author: &str, text: &str, named: bool) -> String {
    app.write("general", author, text, |message| {
        message.thread = Some(id(root));
        message.mentions_me = named;
    })
}

/// The server has read the reply, and its answer is still on its way.
#[test]
fn a_reply_that_is_deleted_meanwhile_is_not_announced() {
    for is_alone in [true, false] {
        let mut app = App::start();
        let root = app.say("general", "mira", "who comes?");
        app.world.threads.insert(root.clone(), 0);
        if !is_alone {
            replies_to(&mut app, &root, "nina", "I do", false);
            app.pass(3_000);
        }
        let before = app.shown.len();
        app.slow.insert("chat.thread");
        let gone = replies_to(&mut app, &root, "theo", "@Mira not for you", true);
        app.pass(3_000);
        app.slow.clear();
        app.delete(&gone);
        app.pass(3_000);
        app.answer_all();
        app.pass(3_000);
        assert_eq!(app.shown.len(), before, "{is_alone}");
    }
    // Whatever else happens there keeps nothing from being announced.
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    app.slow.insert("chat.thread");
    replies_to(&mut app, &root, "theo", "@Mira you?", true);
    app.pass(3_000);
    app.slow.clear();
    app.write("general", "mira", "good morning", |_| {});
    app.pass(3_000);
    assert!(app.shown.is_empty());
    app.answer_all();
    app.pass(3_000);
    let title = "Theo Park in a thread in #general";
    assert_eq!(app.sees(), [(title, "@Mira you?")]);
}

#[test]
fn a_deleted_reply_takes_its_notice_along() {
    for named in [true, false] {
        let mut app = App::start();
        let root = app.say("general", "mira", "who comes?");
        app.world.threads.insert(root.clone(), 0);
        let gone = replies_to(&mut app, &root, "theo", "me", named);
        app.pass(3_000);
        let last = replies_to(&mut app, &root, "nina", "me too", named);
        app.pass(3_000);
        assert_eq!(app.screen.len(), 2);
        // The thread goes on without it.
        app.delete(&gone);
        app.pass(3_000);
        let left: Vec<&str> = app.screen.iter().map(|one| &*one.body).collect();
        assert_eq!(left, ["me too"], "{named}");
        // And with the last one, the thread itself is gone.
        app.delete(&last);
        app.pass(3_000);
        assert!(app.screen.is_empty(), "{named}");
    }
}

/// A page has room for two threads, and those with a mention that nobody has seen come first.
#[test]
fn a_mention_that_was_seen_elsewhere_leaves_from_any_page() {
    // Behind older mentions, and behind many newer replies.
    for (mentions, others) in [(3, 0), (0, 5)] {
        let mut app = App::world(|world| world.page = 2);
        let mut all = vec![];
        for _ in 0..=mentions + others {
            let root = app.say("general", "mira", "who comes?");
            app.world.threads.insert(root.clone(), 0);
            all.push(root);
        }
        let own = all.pop().unwrap();
        for root in &all[..mentions] {
            replies_to(&mut app, root, "nina", "@Mira you?", true);
            app.pass(3_000);
        }
        replies_to(&mut app, &own, "theo", "@Mira and you?", true);
        app.pass(3_000);
        for root in &all[mentions..] {
            replies_to(&mut app, root, "nina", "me", false);
            app.pass(3_000);
        }
        let is_shown = |app: &App| {
            let mut all = app.screen.iter();
            all.any(|one| matches!(&one.place, Place::Thread { thread, .. } if *thread == id(&own)))
        };
        assert!(is_shown(&app), "{mentions}");
        let count = app.screen.len();
        app.world.threads.insert(own.clone(), 1_000);
        app.emit("user:mira", "threads", json!({}));
        app.pass(3_000);
        assert!(!is_shown(&app), "{mentions}");
        // The others weren't seen.
        assert_eq!(app.screen.len(), count - 1);
    }
}

#[test]
fn a_followed_thread_needs_no_joined_channel() {
    let mut app = App::world(|world| world.channels[0]["joined"] = json!(false));
    let root = app.say("general", "theo", "who comes?");
    app.world.threads.insert(root.clone(), 0);
    app.write("general", "nina", "me", |message| {
        message.thread = Some(id(&root));
    });
    app.pass(3_000);
    // Nothing of the channel itself.
    assert_eq!(app.sees(), [("Nina Finch in a thread in #general", "me")]);
}

#[test]
fn whoever_wants_everything_of_a_channel_hears_of_all_its_replies() {
    // For the whole workspace it isn't enough, as with pushes.
    let mut app = App::world(|world| {
        world.preferences = preferences(
            &json!({"level": "all"}),
            &json!([{"channel": "general", "preference": {"level": "all"}}]),
        );
    });
    let reply = |app: &mut App, channel: &str, root: &str, text: &str| {
        app.write(channel, "theo", text, |message| {
            message.thread = Some(id(root));
        });
    };
    let trips = app.say("trips", "nina", "root");
    let root = app.say("general", "nina", "root");
    app.pass(5_000);
    reply(&mut app, "trips", &trips, "me too");
    reply(&mut app, "general", &root, "me too");
    app.pass(3_000);
    let expected = [
        ("Nina Finch in #trips", "root"),
        ("Nina Finch in #general", "root"),
        ("Theo Park in a thread in #general", "me too"),
    ];
    assert_eq!(app.sees(), expected);
    // Several at once in one thread are one notice, and nothing comes twice.
    reply(&mut app, "general", &root, "one");
    reply(&mut app, "general", &root, "two");
    app.pass(MINUTE);
    assert_eq!(app.shown.len(), 4);
    assert_eq!(app.shown[3].body, "two");
    let choice = Edit::Level(Scope::Channel(id("general")), Some(Level::Mentions));
    app.choose(choice);
    reply(&mut app, "general", &root, "three");
    app.pass(MINUTE);
    assert_eq!(app.shown.len(), 4);
}

#[test]
fn two_accounts_say_whose_it_is() {
    let mut app = App::with_two();
    app.say("general", "theo", "one");
    let titles: Vec<&str> = app.sees().into_iter().map(|(title, _)| title).collect();
    // The same message on both, because the test plays both servers alike.
    assert_eq!(titles, ["Theo Park in #general · Ridgeline"; 2]);
    assert_ne!(app.screen[0].id, app.screen[1].id);
    app.write("general", "theo", "two", |message| {
        message.mentions_me = true
    });
    assert_eq!(app.badge(), (2, true));
    let gone = app.number();
    let now = app.now();
    drop(app.accounts.sign_out(gone, now));
    app.settle();
    assert!(app.screen.iter().all(|one| one.account != gone));
    assert_eq!(app.screen.len(), 2);
    assert_eq!(app.badge(), (1, true));
}

/// The workspace has one name for both, so a notice has theirs too.
#[test]
fn two_people_on_one_server_are_told_apart() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    assert_eq!(app.sees()[0].0, "Theo Park in #general");
    app.quit();
    app.other_person = Some("theo");
    app.world.people.insert("mira".into(), "Mira Solen".into());
    app.slow.insert("people.by_id");
    app.launch();
    app.say("trips", "nina", "two");
    assert_eq!(app.shown.len(), 1);
    // The names don't come. That is no reason to say nothing.
    app.pass(5_000);
    let late = &app.shown[1];
    assert_eq!(late.title, "Someone in #trips · Ridgeline (mira)");
    app.answer_all();
    app.say("trips", "nina", "three");
    let named = &app.shown[2];
    assert_eq!(named.title, "Nina Finch in #trips · Ridgeline (Mira Solen)");
}

#[test]
fn sounds_dont_pile_up() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.say("trips", "theo", "two");
    app.pass(2_000);
    app.say("dm", "theo", "three");
    let cues: Vec<bool> = app.shown.iter().map(|one| one.cue.is_some()).collect();
    assert_eq!(cues, [true, false, true]);
}

#[test]
fn a_card_is_announced_with_its_title() {
    let mut app = App::start();
    app.world.cards.insert("k1".into(), "Paint the signs");
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice.clone());
    let sees = [("Theo Park assigned a card to you", "Paint the signs")];
    assert_eq!(app.sees(), sees);
    // Looking at it takes the notice away, and it isn't new any more.
    app.list();
    assert_eq!(app.badge().0, 1);
    app.front(vec![Place::Card {
        board: None,
        card: id("k1"),
    }]);
    assert!(app.screen.is_empty());
    assert_eq!(app.badge().0, 0);
    // A second one within a minute is the same news. A later one isn't.
    app.front(vec![]);
    app.emit("user:mira", "board.mentioned", notice.clone());
    assert_eq!(app.shown.len(), 1);
    app.pass(2 * MINUTE);
    app.emit("user:mira", "board.mentioned", notice);
    assert_eq!(app.sees()[0].0, "Theo Park mentioned you on a card");
}

#[test]
fn a_card_that_is_gone_is_never_shown() {
    let mut app = App::start();
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice);
    app.pass(MINUTE);
    assert!(app.shown.is_empty());
    assert_eq!(app.badge().0, 0);
}

#[test]
fn cards_from_while_the_app_was_away_wait_in_the_list() {
    let mut app = App::start();
    app.world.cards.insert("k1".into(), "Paint the signs");
    app.quit();
    app.pass(60 * MINUTE);
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice);
    app.launch();
    assert!(app.shown.is_empty());
    app.list();
    let inbox = app.inbox();
    assert_eq!(inbox.entries.len(), 1);
    assert_eq!(inbox.entries[0].text.as_deref(), Some("Paint the signs"));
    assert_eq!(inbox.entries[0].at, Some(app.server_now() - 2_000));
    assert_eq!(app.badge().0, 1);
    // The next start doesn't bring it back once it was seen.
    let number = app.number();
    app.call(|notices, accounts, now| notices.see_all(accounts, number, now));
    app.quit();
    app.launch();
    assert_eq!(app.badge().0, 0);
    // The app ended before the server had heard of it, so it says that again.
    let (name, _) = app.settle_change(None);
    assert_eq!(name, "notifications.see_for_you");
}

#[test]
fn older_events_can_be_gone_without_an_endless_question() {
    let mut app = App::start();
    app.quit();
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice);
    app.world.kept_from = 100;
    app.launch();
    app.pass(MINUTE);
    assert!(app.shown.is_empty());
}

#[test]
fn reviews_and_lost_connections_are_announced_when_they_are_new() {
    let mut app = App::world(|world| {
        world.queue = json!([super::world::review(1)]);
        world.connections = json!([super::world::connection("active")]);
    });
    // The first one was there before.
    assert!(app.shown.is_empty());
    app.world.queue = json!([super::world::review(1), super::world::review(2)]);
    app.emit("user:mira", "github.queue", json!({}));
    let review = (
        "A review is waiting for you",
        "ridge/maps#2: Draw the north trail",
    );
    assert_eq!(app.sees(), [review]);
    app.world.connections = json!([super::world::connection("lost")]);
    app.emit("user:mira", "connection", json!({"service": "github"}));
    assert_eq!(app.sees()[1].0, "GitHub has to be connected again");
    // Both are done elsewhere.
    app.world.queue = json!([]);
    app.world.connections = json!([super::world::connection("active")]);
    app.emit("user:mira", "github.queue", json!({}));
    app.emit("user:mira", "connection", json!({"service": "github"}));
    assert!(app.screen.is_empty());
    // Someone asks for the same review once more.
    app.world.queue = json!([super::world::review(2)]);
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!(app.sees(), [review]);
}

#[test]
fn a_review_is_asked_for_although_the_same_was_assigned_before() {
    let requested = super::world::review(1);
    let mut assigned = requested.clone();
    assigned["reason"] = json!("assigned");
    let mut app = App::world(|world| world.queue = json!([assigned]));
    let queue = |app: &mut App, all: &[&serde_json::Value]| {
        app.world.queue = json!(all);
        app.emit("user:mira", "github.queue", json!({}));
    };
    let review = (
        "A review is waiting for you",
        "ridge/maps#1: Draw the north trail",
    );
    // Once it is done, somebody asks for it once more. It stays assigned all the time.
    for times in 1..=2 {
        queue(&mut app, &[&assigned, &requested]);
        assert_eq!((app.sees(), app.shown.len()), (vec![review], times));
        // One row, although there are two reasons.
        assert_eq!(app.rows().len(), 1);
        queue(&mut app, &[&assigned]);
        assert!(app.screen.is_empty());
    }
}

/// More than the app remembers of what it has decided.
#[test]
fn hundreds_of_reviews_that_were_there_before_are_no_news() {
    let mut all: Vec<_> = (0..700).map(super::world::review).collect();
    let mut app = App::world(|world| world.queue = json!(all));
    let mut queue = |app: &mut App, one: serde_json::Value| {
        all.push(one);
        app.world.queue = json!(all);
        app.emit("user:mira", "github.queue", json!({}));
    };
    // Something else is in the queue, and all of it comes again.
    let mut assigned = super::world::review(800);
    assigned["reason"] = json!("assigned");
    queue(&mut app, assigned);
    assert!(app.shown.is_empty());
    queue(&mut app, super::world::review(900));
    let shown: Vec<&str> = app.shown.iter().map(|one| &*one.body).collect();
    assert_eq!(shown, ["ridge/maps#900: Draw the north trail"]);
}

/// The answer from before somebody asked for the second one is still on its way.
#[test]
fn an_older_answer_takes_no_review_away() {
    let mut app = App::start();
    let review = super::world::review;
    app.slow.insert("github.queue");
    app.world.queue = json!([]);
    app.emit("user:mira", "github.queue", json!({}));
    app.slow.clear();
    app.world.queue = json!([review(1)]);
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!(app.screen.len(), 1);
    app.answer_all();
    assert_eq!(app.screen.len(), 1);
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!((app.screen.len(), app.shown.len()), (1, 1));
}

#[test]
fn what_waits_when_github_is_connected_is_no_news() {
    let mut app = App::world(|world| world.synced_at = json!(null));
    let queue = |app: &mut App, all: serde_json::Value| {
        app.world.queue = all;
        app.world.synced_at = json!(1);
        app.emit("user:mira", "github.queue", json!({}));
    };
    let review = super::world::review;
    queue(&mut app, json!([review(1), review(2)]));
    assert!(app.shown.is_empty());
    queue(&mut app, json!([review(1), review(2), review(3)]));
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn what_waits_for_another_github_account_is_no_news() {
    let review = super::world::review;
    let connected = |id: &str| {
        let mut one = super::world::connection("active");
        one["id"] = json!(id);
        json!([one])
    };
    let mut app = App::world(|world| {
        world.queue = json!([review(1)]);
        world.connections = connected("g1");
    });
    app.world.queue = json!([review(1), review(2)]);
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!((app.shown.len(), app.rows().len()), (1, 2));

    // The server only says that the connection is another one. What waited there goes at once.
    app.world.connections = json!([]);
    (app.world.queue, app.world.synced_at) = (json!([]), json!(null));
    app.emit("user:mira", "connection", json!({"service": "github"}));
    assert!(app.rows().is_empty() && app.screen.is_empty());

    // Another account is connected, and its queue comes a moment later.
    app.world.connections = connected("g2");
    app.emit("user:mira", "connection", json!({"service": "github"}));
    (app.world.queue, app.world.synced_at) = (json!([review(3), review(4)]), json!(1));
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!((app.shown.len(), app.rows().len()), (1, 2));
    app.world.queue = json!([review(3), review(4), review(5)]);
    app.emit("user:mira", "github.queue", json!({}));
    assert_eq!(app.shown.len(), 2);

    // The same while this device was away for so long that the server doesn't repeat it.
    app.cut();
    app.world.connections = connected("g3");
    app.world.queue = json!([review(6), review(7)]);
    app.emit("user:mira", "connection", json!({"service": "github"}));
    app.world.kept_from = 100;
    app.reconnect();
    assert_eq!((app.shown.len(), app.rows().len()), (2, 2));
}

/// It was asked for before somebody connected another account, and is answered after that.
#[test]
fn a_late_answer_about_another_github_account_changes_nothing() {
    let review = super::world::review;
    let connected = |id: &str| {
        let mut one = super::world::connection("active");
        one["id"] = json!(id);
        json!([one])
    };
    for late in [App::answer_all, App::too_busy] {
        let mut app = App::world(|world| {
            world.queue = json!([review(1), review(2)]);
            world.connections = connected("g1");
        });
        app.slow.insert("github.queue");
        app.emit("user:mira", "github.queue", json!({}));
        app.slow.clear();
        app.world.connections = connected("g2");
        app.world.queue = json!([review(3)]);
        app.emit("user:mira", "connection", json!({"service": "github"}));
        assert_eq!((app.shown.len(), app.rows().len()), (0, 1));
        late(&mut app);
        app.pass(6_000);
        assert_eq!((app.shown.len(), app.rows().len()), (0, 1));
        app.world.queue = json!([review(3), review(4)]);
        app.emit("user:mira", "github.queue", json!({}));
        assert_eq!((app.shown.len(), app.rows().len()), (1, 2));
    }
}

#[test]
fn a_quiet_day_asks_the_server_nothing() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.pass(MINUTE);
    let asked = app.asked.len();
    app.pass(60 * MINUTE);
    assert_eq!(app.asked[asked..], [""; 0]);
}

/// Something that the app says itself, by the place that it leads to.
fn tell(app: &mut App, route: &str, words: &str) {
    let number = app.number();
    app.call(|notices, accounts, now| notices.tell(accounts, number, route, "Export", words, now));
}

#[test]
fn what_the_app_says_itself_follows_the_same_rules() {
    let mut app = App::start();
    tell(&mut app, "mail/letter/l1", "Half done");
    app.pass(10);
    tell(&mut app, "mail/letter/l1", "Done");
    tell(&mut app, "mail/letter/l2", "Failed");
    // The newer one has taken the place of the older one.
    assert_eq!(app.sees(), [("Export", "Done"), ("Export", "Failed")]);
    let own = Place::Own {
        route: "mail/letter/l1".into(),
    };
    assert_eq!(app.screen[0].place, own);
    // Whoever opens the page doesn't need it any more, nor the next one.
    app.front(vec![own]);
    assert_eq!(app.sees(), [("Export", "Failed")]);
    tell(&mut app, "mail/letter/l1", "Again");
    assert_eq!(app.shown.len(), 3);
    app.front(vec![]);
    let until = app.now().unix + MINUTE as i64;
    app.set(|settings| settings.paused_until = Some(until));
    tell(&mut app, "mail/letter/l1", "Quiet");
    assert_eq!(app.shown.len(), 3);
    app.pass(2 * MINUTE);
    app.set(|settings| settings.content = Content::Who);
    tell(&mut app, "mail/letter/l1", "Secret");
    assert_eq!(app.sees()[1], ("Something waits for you", ""));
    // It still leads there after a restart.
    let id = app.screen[1].id.clone();
    app.quit();
    app.launch();
    app.call(|notices, accounts, now| {
        let (place, step) = notices.touched(accounts, &id, now);
        assert!(place.is_some());
        step
    });
}

/// What the system would show so many minutes from now.
fn later(app: &mut App, minutes: u64) -> Option<Notice> {
    let number = app.number();
    let mut found = None;
    app.call(|notices, accounts, now| {
        let at = now.unix + (minutes * MINUTE) as i64;
        let said = ("Export", "Done");
        found = notices.later(&*accounts, number, "mail/letter/l1", said, at, now);
        notices.tick(accounts, now)
    });
    found
}

#[test]
fn a_notice_for_later_is_the_one_that_would_come_then() {
    let mut app = App::start();
    let early = later(&mut app, 10).unwrap();
    assert!(app.shown.is_empty());
    tell(&mut app, "mail/letter/l1", "Done");
    assert_eq!(app.shown, [early]);

    // It is quiet then, or now and not then.
    let begins = app.now().unix + 5 * MINUTE as i64;
    let minute = |unix: i64| (unix.div_euclid(MINUTE as i64).rem_euclid(24 * 60)) as u16;
    app.set(|settings| {
        settings.hours.on = true;
        settings.hours.from = minute(begins);
        settings.hours.to = minute(begins + 30 * MINUTE as i64);
    });
    assert!(later(&mut app, 1).is_some());
    assert_eq!(later(&mut app, 10), None);
    assert!(later(&mut app, 60).is_some());
    app.set(|settings| {
        settings.hours.on = false;
        settings.paused_until = Some(begins);
    });
    assert_eq!(later(&mut app, 1), None);
    assert!(later(&mut app, 10).is_some());

    app.set(|settings| settings.content = Content::Nothing);
    let hidden = later(&mut app, 10).unwrap();
    assert!(!hidden.title.contains("Export") && !hidden.body.contains("Done"));
    app.set(|settings| settings.on = false);
    assert_eq!(later(&mut app, 10), None);
}

#[test]
fn a_mute_that_ends_before_it_keeps_nothing_back() {
    let mut app = App::start();
    let until = app.server_now() + 5 * MINUTE as i64;
    app.choose(Edit::Mute(Scope::Workspace, Some(Mute::Until(until))));
    assert_eq!(later(&mut app, 1), None);
    assert!(later(&mut app, 10).is_some());
}

#[test]
fn the_app_can_take_back_what_it_said() {
    let mut app = App::start();
    let number = app.number();
    let take_back = |app: &mut App, route: &str| {
        app.call(|notices, accounts, now| notices.take_back(accounts, number, route, now));
    };
    tell(&mut app, "board/board/b1", "Ready");
    tell(&mut app, "board/board/b2", "Ready, too");
    take_back(&mut app, "board/board/b1");
    assert_eq!(app.sees(), [("Export", "Ready, too")]);
    // Nothing was said about this one.
    take_back(&mut app, "board/board/b3");
    assert_eq!(app.sees().len(), 1);
    // The choices aren't here yet, so this one waits, and is over before they are.
    app.quit();
    app.slow.insert("notifications.preferences");
    app.launch();
    let number = app.number();
    tell(&mut app, "board/board/b1", "Secret");
    app.call(|notices, accounts, now| notices.take_back(accounts, number, "board/board/b1", now));
    app.answer_all();
    app.pass(MINUTE);
    assert!(app.shown.iter().all(|one| one.body != "Secret"));
}

#[test]
fn what_the_app_said_goes_at_the_next_start_and_messages_stay() {
    let mut app = App::start();
    tell(&mut app, "calendar/event/e1", "In ten minutes");
    app.say("general", "theo", "one");
    assert_eq!(app.screen.len(), 2);
    // It ends without a word, so both stay on the screen.
    app.quit();
    app.launch();
    assert_eq!(app.sees(), [("Theo Park in #general", "one")]);
    tell(&mut app, "calendar/event/e1", "In five minutes");
    assert_eq!(app.sees()[1], ("Export", "In five minutes"));
}

#[test]
fn whoever_was_removed_while_the_app_was_away_finds_no_notice() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    assert_eq!(app.screen.len(), 1);
    app.quit();
    app.world.removed = true;
    app.launch();
    assert!(app.screen.is_empty());
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_lost_workspace_takes_what_the_app_said_and_lets_nothing_more_through() {
    let mut app = App::start();
    tell(&mut app, "board/card/c1", "Due");
    assert_eq!(app.screen.len(), 1);
    let access = json!({"me": null, "channels": [], "more": false});
    app.emit("workspace", "access", access);
    app.pass(1_000);
    assert!(app.screen.is_empty());
    // The feature hasn't heard of it yet.
    tell(&mut app, "board/card/c2", "Due, too");
    app.pass(MINUTE);
    assert!(app.screen.is_empty());
    assert_eq!(app.shown.len(), 1);
}
