//! What is announced, and that it is announced once.

use aulora_account::fixtures::id;
use aulora_api::Code;
use serde_json::json;

use super::world::{App, MINUTE, START, at, no};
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

#[test]
fn what_was_there_before_the_first_sign_in_is_only_unread() {
    let mut app = App::world(|_| {});
    app.quit();
    // Another device, on which nobody has signed in yet.
    let mut fresh = App::world(|world| {
        world.messages = std::mem::take(&mut app.world.messages);
    });
    fresh.add("general", "theo", "before", |_| {});
    let first = fresh.shown.len();
    assert_eq!(first, 0);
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
        app.pass(10);
        app.add("general", "theo", text, |_| {});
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
    app.pass(10);
    app.add("general", "nina", "two", |_| {});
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
    // The answers were on their way.
    app.world.lost.clear();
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
    app.say("general", "theo", "one");
    assert!(app.shown.is_empty());
    app.pass(5_000);
    assert_eq!(app.sees(), [("Someone in #general", "one")]);
    app.answer_all();
    app.say("general", "theo", "two");
    assert_eq!(app.sees()[1].0, "Theo Park in #general");
}

#[test]
fn a_reply_that_names_someone_leads_into_its_thread() {
    let mut app = App::start();
    let root = app.say("general", "mira", "who comes?");
    app.write("general", "theo", "@Mira me", |message| {
        message.thread = Some(id("m1"));
        message.mentions_me = true;
    });
    app.world.threads.insert(root.clone(), 0);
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
    // Nobody knows when it was.
    assert_eq!(inbox.entries[0].at, None);
    assert_eq!(app.badge().0, 1);
    // The next start doesn't bring it back once it was seen.
    let number = app.number();
    app.call(|notices, accounts, now| notices.see_all(accounts, number, now));
    app.quit();
    app.launch();
    assert_eq!(app.badge().0, 0);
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
fn a_question_that_is_refused_for_good_isnt_asked_forever() {
    let mut app = App::start();
    app.world.status = "dnd";
    app.emit("user:mira", "status", json!({}));
    let asked = app.asked.len();
    app.pass(10 * MINUTE);
    // Nothing is due, so nothing is asked.
    let own = app.asked[asked..].iter();
    assert_eq!(own.filter(|query| *query == "people.status").count(), 0);
    assert_eq!(no(Code::Denied, "").code, Code::Denied);
    assert!(app.server_now() > START);
}
