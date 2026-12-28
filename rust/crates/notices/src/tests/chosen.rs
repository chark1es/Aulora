//! What someone chose, on the server and on this device.

use aulora_account::fixtures::id;
use aulora_api::{
    Code,
    notifications::{Dnd, Level, Mute},
    people::Choice,
};
use serde_json::{Value, json};

use super::world::{App, MINUTE, START, call, channel, direct, no, preferences};
use crate::*;

fn general() -> Scope {
    Scope::Channel(id("general"))
}

/// Who hears of which message. The server's test of its pushes has the same table, so that a
/// phone in a pocket and an open app agree.
const HEARD: &str = include_str!("../../../api/fixtures/heard.json");

#[test]
fn a_message_is_heard_as_the_table_says() {
    let rows: Vec<Value> = serde_json::from_str(HEARD).unwrap();
    for row in rows {
        let place = match row["where"].as_str().unwrap() {
            "channel" => "general",
            other => other,
        };
        let mute = if row["muted"] == true {
            json!({"type": "forever"})
        } else {
            Value::Null
        };
        let mut app = App::world(|world| {
            let mut group = direct("group", &["mira", "theo", "nina"]);
            group["kind"] = json!("group_dm");
            world.directs.push(group);
            world.preferences = preferences(
                &json!({"level": row["everywhere"]}),
                &json!([{"channel": place, "preference": {"level": row["here"], "mute": mute}}]),
            );
            if !row["dnd"].is_null() {
                world.preferences["dnd"] = row["dnd"].clone();
                world.status = "dnd";
            }
        });
        let thread = (row["thread"] == true).then(|| {
            let root = app.say(place, "mira", "who comes?");
            app.world.threads.insert(root.clone(), 0);
            app.pass(5_000);
            id(&root)
        });
        assert!(app.shown.is_empty(), "{row}");
        app.write(place, "theo", "hi", |message| {
            message.thread = thread;
            message.mentions_me = row["named"] == true;
        });
        app.pass(5_000);
        assert_eq!(app.shown.len(), usize::from(row["heard"] == true), "{row}");
    }
}

#[test]
fn what_is_meant_for_someone_has_conversations_too() {
    let mut app = App::world(|world| {
        world.preferences = preferences(&json!({"level": "mentions"}), &json!([]));
    });
    app.say("general", "theo", "one");
    assert!(app.shown.is_empty());
    assert_eq!(app.badge(), (0, false));
    app.write("general", "theo", "@Mira two", |message| {
        message.mentions_me = true
    });
    assert_eq!(app.sees(), [("Theo Park in #general", "@Mira two")]);
    assert_eq!(app.screen[0].cue, Some(Cue::Mention));
    assert_eq!(app.badge(), (1, false));
    // It counts, and still sounds and looks like an ordinary message.
    app.pass(MINUTE);
    app.say("dm", "theo", "three");
    let last = app.shown.last().unwrap();
    assert_eq!((last.body.as_str(), last.kind), ("three", Kind::Message));
    assert_eq!(last.cue, Some(Cue::Message));
    assert_eq!(app.badge(), (2, true));
}

#[test]
fn a_muted_channel_is_silent_until_its_time() {
    let mut app = App::start();
    let until = app.server_now() + MINUTE as i64;
    app.world.preferences = preferences(
        &json!({}),
        &json!([{"channel": "general", "preference": {"mute": {"type": "until", "at": until}}}]),
    );
    app.emit("user:mira", "notifications", json!({"id": "general"}));
    app.write("general", "theo", "one", |message| {
        message.mentions_me = true
    });
    app.say("trips", "theo", "two");
    assert_eq!(app.sees(), [("Theo Park in #trips", "two")]);
    assert_eq!(app.badge(), (0, true));
    // The mute ends. The badge has it, and nobody is told of the old one.
    app.pass(2 * MINUTE);
    assert_eq!(app.badge(), (1, true));
    assert_eq!(app.shown.len(), 1);
    app.say("general", "theo", "three");
    assert_eq!(app.shown.last().unwrap().body, "three");
}

#[test]
fn everyone_can_be_left_out() {
    let mut app = App::start();
    app.choose(Edit::NoBroadcasts(Scope::Workspace, Some(true)));
    app.write("general", "theo", "@everyone lunch", |message| {
        message.mentions.everyone = true;
    });
    assert!(app.shown.is_empty());
    assert_eq!(app.badge().0, 0);
}

#[test]
fn do_not_disturb_says_what_it_silences() {
    let mut app = App::start();
    app.choose(Edit::Status(Choice::Dnd));
    app.write("general", "theo", "@everyone lunch", |message| {
        message.mentions.everyone = true;
    });
    assert!(app.shown.is_empty());
    app.write("general", "theo", "@Mira", |message| {
        message.mentions_me = true
    });
    assert_eq!(app.shown.len(), 1);
    app.choose(Edit::Dnd(Dnd::AllButCalls));
    app.write("general", "theo", "@Mira", |message| {
        message.mentions_me = true
    });
    assert_eq!(app.shown.len(), 1);
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    assert_eq!(app.shown.len(), 2);
}

#[test]
fn quiet_hours_keep_the_badge_and_let_calls_through() {
    let mut app = App::start();
    // The test begins on a Friday at eight in the morning.
    app.set(|settings| {
        settings.hours = Hours {
            on: true,
            from: 7 * 60,
            to: 9 * 60,
            ..Hours::default()
        };
    });
    app.write("general", "theo", "one", |message| {
        message.mentions_me = true
    });
    assert!(app.shown.is_empty());
    assert_eq!(app.badge(), (1, true));
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    assert_eq!(app.sees(), [("Theo Park is calling", "Video call")]);
    app.pass(60 * MINUTE);
    assert!(app.notices.quiet_until(app.now()).is_none());
    app.say("trips", "theo", "two");
    assert_eq!(app.shown.len(), 2);
}

#[test]
fn a_pause_is_for_this_device() {
    let mut app = App::start();
    let until = app.now().unix + 30 * MINUTE as i64;
    app.set(|settings| settings.paused_until = Some(until));
    app.say("general", "theo", "one");
    assert!(app.shown.is_empty());
    assert!(app.changes.is_empty());
    app.pass(31 * MINUTE);
    app.say("general", "theo", "two");
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn the_screen_shows_no_more_than_someone_wants() {
    let mut app = App::start();
    app.set(|settings| settings.content = Content::Who);
    app.say("general", "theo", "secret");
    assert_eq!(app.sees(), [("Theo Park in #general", "New message")]);
    app.set(|settings| settings.content = Content::Nothing);
    app.say("trips", "theo", "secret");
    app.world.cards.insert("k1".into(), "secret");
    let notice = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
    app.emit("user:mira", "board.assigned", notice);
    for (title, body) in &app.sees()[1..] {
        assert_eq!(*title, "Aulora");
        assert_eq!(*body, "Something new is waiting for you.");
    }
    assert_eq!(app.screen.len(), 3);
    let printed = format!("{:?}", app.shown);
    assert!(!printed.contains("secret"));
}

#[test]
fn sounds_and_the_badge_can_be_off() {
    let mut app = App::start();
    app.set(|settings| {
        settings.sounds.message = false;
        settings.badge = false;
    });
    app.say("general", "theo", "one");
    assert_eq!(app.screen[0].cue, None);
    assert_eq!(app.badge(), (0, false));
    app.set(|settings| settings.on = false);
    app.say("general", "theo", "two");
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_choice_counts_at_once_and_goes_back_if_it_is_refused() {
    let mut app = App::start();
    app.choose(Edit::Level(general(), Some(Level::Nothing)));
    let chosen = |app: &App| {
        let account = app.accounts.account(app.number()).unwrap();
        let choices = app.notices.choices(app.number()).unwrap();
        let now = app.server_now();
        choices.of(&account.lists, &general(), now).unwrap()
    };
    assert!(chosen(&app).saving);
    app.say("general", "theo", "one");
    assert!(app.shown.is_empty());
    let (name, args) = app.settle_change(Some(no(Code::Denied, "Not now.")));
    assert_eq!(name, "notifications.set_level");
    assert_eq!(args, json!({"channel": "general", "level": "nothing"}));
    assert_eq!(app.says, ["This couldn’t be saved. Not now."]);
    assert_eq!(chosen(&app).level, Same::Yes(None));
    assert!(!chosen(&app).saving);
    app.say("general", "theo", "two");
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_change_on_another_device_at_the_same_time_keeps_both() {
    let mut app = App::start();
    app.choose(Edit::Level(general(), Some(Level::Mentions)));
    // Their phone mutes the same channel before the server has the first one.
    app.world.preferences = preferences(
        &json!({}),
        &json!([{"channel": "general", "preference": {"mute": {"type": "forever"}}}]),
    );
    app.slow.insert("notifications.preferences");
    app.emit("user:mira", "notifications", json!({"id": "general"}));
    // The answer is from before the change that the server takes now.
    app.world.preferences = preferences(
        &json!({}),
        &json!([{"channel": "general",
            "preference": {"level": "mentions", "mute": {"type": "forever"}}}]),
    );
    app.settle_change(None);
    app.answer_all();
    let account = app.accounts.account(app.number()).unwrap();
    let choices = app.notices.choices(app.number()).unwrap();
    let now = app.server_now();
    let chosen = choices.of(&account.lists, &general(), now).unwrap();
    assert_eq!(chosen.level, Same::Yes(Some(Level::Mentions)));
    assert_eq!(chosen.mute, Same::Yes(Some(Mute::Forever)));
    assert!(!chosen.saving);
}

#[test]
fn offline_a_choice_waits_and_says_so() {
    let mut app = App::start();
    app.cut();
    app.choose(Edit::Mute(general(), Some(Mute::Forever)));
    assert!(app.notices.choices(app.number()).unwrap().is_busy());
    assert!(app.changes.is_empty());
    app.reconnect();
    assert_eq!(app.changes.len(), 1);
    app.settle_change(None);
    assert!(!app.notices.choices(app.number()).unwrap().is_busy());
}

fn joins_at(app: &App, scope: &Scope, now: i64) -> Joins {
    let account = app.accounts.account(app.number()).unwrap();
    let choices = app.notices.choices(app.number()).unwrap();
    choices.of(&account.lists, scope, now).unwrap().joins
}

fn joins(app: &App, scope: &Scope) -> Joins {
    joins_at(app, scope, app.server_now())
}

#[test]
fn everything_of_a_channel_joins_it_and_says_so_before() {
    let mut app = App::world(|world| {
        world.categories = vec![json!({"id": "g", "name": "Outside", "position": 0})];
        for channel in &mut world.channels {
            channel["category"] = json!("g");
        }
        // They see it and aren't in it.
        world.channels[0]["joined"] = json!(false);
    });
    let trips = Scope::Channel(id("trips"));
    let category = Scope::Category(id("g"));
    assert_eq!(joins(&app, &general()), Joins::Channel);
    assert_eq!(joins(&app, &category), Joins::Channels);
    for scope in [&trips, &Scope::Channel(id("dm")), &Scope::Workspace] {
        assert_eq!(joins(&app, scope), Joins::Nothing);
        assert_eq!(joins(&app, scope).words(), None);
    }
    app.say("general", "theo", "one");
    assert!(app.shown.is_empty());

    // The server does both.
    app.choose(Edit::Level(general(), Some(Level::All)));
    let (name, args) = app.settle_change(None);
    assert_eq!(name, "notifications.set_level");
    assert_eq!(args, json!({"channel": "general", "level": "all"}));
    app.world.channels[0]["joined"] = json!(true);
    app.change_rights();
    assert_eq!(joins(&app, &general()), Joins::Nothing);
    app.say("general", "theo", "two");
    assert_eq!(app.sees(), [("Theo Park in #general", "two")]);
}

#[test]
fn nobody_is_offered_to_join_in_a_timeout() {
    let app = App::world(|world| {
        world.channels[0]["joined"] = json!(false);
        world.timeout = Some(START + MINUTE as i64);
    });
    assert_eq!(joins(&app, &general()), Joins::Refused);
    // Where they are already, everything can be chosen.
    let trips = Scope::Channel(id("trips"));
    assert_eq!(joins(&app, &trips), Joins::Nothing);
    let after = START + 2 * MINUTE as i64;
    assert_eq!(joins_at(&app, &general(), after), Joins::Channel);
}

#[test]
fn a_category_is_all_channels_in_it() {
    let mut app = App::world(|world| {
        world.categories = vec![json!({"id": "g", "name": "Outside", "position": 0})];
        world.channels = ["general", "trips", "other"]
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let mut one = channel(name, at as i32);
                if *name != "other" {
                    one["category"] = json!("g");
                }
                one
            })
            .collect();
        world.preferences = preferences(
            &json!({}),
            &json!([{"channel": "trips", "preference": {"level": "nothing"}}]),
        );
    });
    let scope = Scope::Category(id("g"));
    let chosen = |app: &App| {
        let account = app.accounts.account(app.number()).unwrap();
        let choices = app.notices.choices(app.number()).unwrap();
        let now = app.server_now();
        choices.of(&account.lists, &scope, now).unwrap()
    };
    assert_eq!(chosen(&app).level, Same::Mixed);
    assert_eq!(chosen(&app).mute, Same::Yes(None));
    app.choose(Edit::Level(scope.clone(), Some(Level::Nothing)));
    // One of the two had it already.
    assert_eq!(app.changes.len(), 1);
    assert_eq!(app.changes[0].3["channel"], "general");
    assert_eq!(chosen(&app).level, Same::Yes(Some(Level::Nothing)));
    app.say("other", "theo", "still here");
    assert_eq!(app.shown.len(), 1);
}
