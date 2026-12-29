//! Calls and meetings.

use aulora_account::fixtures::id;
use aulora_api::{notifications::Dnd, people::Choice};
use serde_json::json;

use super::world::{App, HOME, MINUTE, START, call, meeting};
use crate::*;

#[test]
fn a_call_rings_until_someone_answers_it() {
    let mut app = App::start();
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    assert_eq!(app.sees(), [("Theo Park is calling", "Video call")]);
    assert_eq!(app.screen[0].cue, Some(Cue::Ring));
    assert!(app.screen[0].until.is_some());
    // On another device.
    app.ring(call("k", "dm", 2, &[], &["theo", "mira"]));
    assert!(app.screen.is_empty());
    app.hang_up("k");
    assert_eq!(app.shown.len(), 1);
    assert_eq!(app.badge().0, 0);
}

#[test]
fn a_call_that_nobody_answers_was_missed() {
    let mut app = App::start();
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    app.pass(10_000);
    app.waits("missedCall", "k", "missed", Some("theo"));
    app.hang_up("k");
    assert_eq!(app.sees(), [("Missed call from Theo Park", "")]);
    assert_eq!(app.badge().0, 1);
    app.list();
    assert_eq!(app.rows(), ["* Missed call from Theo Park"]);
    let number = app.number();
    app.call(|notices, accounts, now| notices.see(accounts, number, "missed:k", now));
    assert_eq!(app.badge().0, 0);
    assert!(app.screen.is_empty());
}

#[test]
fn calls_of_one_person_are_one_entry_and_one_notice() {
    let mut app = App::start();
    for own in ["k", "l", "n"] {
        app.ring(call(own, "dm", 1, &["mira"], &["theo"]));
        app.pass(10_000);
        app.waits("missedCall", own, "missed", Some("theo"));
        app.hang_up(own);
    }
    assert_eq!(app.sees(), [("Missed call from Theo Park", "")]);
    assert!(app.screen[0].id.ends_with("missed:n"));
    assert_eq!(app.badge().0, 1);
    app.list();
    assert_eq!(app.rows(), ["* 3 missed calls from Theo Park"]);
}

#[test]
fn whoever_declines_a_call_didnt_miss_it() {
    let mut app = App::start();
    let number = app.number();
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    app.call(|notices, accounts, now| notices.declined(accounts, number, &id("k"), now));
    assert!(app.screen.is_empty());
    app.hang_up("k");
    // On another device, while the others go on.
    app.ring(call("l", "dm", 1, &["mira", "nina"], &["theo"]));
    app.pass(5_000);
    app.ring(call("l", "dm", 2, &["nina"], &["theo"]));
    app.hang_up("l");
    assert_eq!(app.shown.len(), 2);
    assert_eq!(app.badge().0, 0);
}

#[test]
fn how_loud_a_call_rings_can_change_while_it_does() {
    let mut app = App::start();
    let number = app.number();
    let loud = |app: &App| app.notices.ringtone(number, app.now());
    assert_eq!(loud(&app), Some(70));
    app.set(|own| own.sounds.volume = 40);
    assert_eq!(loud(&app), Some(40));
    app.set(|own| own.sounds.ring = false);
    assert_eq!(loud(&app), None);
    app.set(|own| own.sounds.ring = true);
    let pause = app.now().unix + MINUTE as i64;
    // Calls come through a pause, unless someone chose otherwise.
    app.set(|own| own.paused_until = Some(pause));
    assert_eq!(loud(&app), Some(40));
    app.set(|own| own.calls_ring = false);
    assert_eq!(loud(&app), None);
    app.pass(MINUTE);
    assert_eq!(loud(&app), Some(40));
    app.choose(Edit::Status(Choice::Dnd));
    assert_eq!(loud(&app), Some(40));
    app.choose(Edit::Dnd(Dnd::Everything));
    assert_eq!(loud(&app), None);
    assert_eq!(app.notices.ringtone(number + 1, app.now()), None);
}

#[test]
fn a_ring_ends_by_itself() {
    let mut app = App::start();
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    app.pass(2 * MINUTE);
    assert!(app.screen.is_empty());
}

#[test]
fn a_call_rings_as_soon_as_the_app_knows_enough() {
    let mut app = App::start();
    app.quit();
    app.world
        .calls
        .insert("k".into(), call("k", "dm", 1, &["mira"], &["theo"]));
    app.slow.insert("notifications.preferences");
    app.launch();
    assert!(app.shown.is_empty());
    app.answer_all();
    assert_eq!(app.sees()[0].0, "Theo Park is calling");
}

/// A store can take a while to open. Nobody knows what was decided until then.
#[test]
fn a_call_rings_that_came_before_the_store_was_there() {
    let mut app = App::start();
    app.quit();
    app.wipe_and_close();
    app.launch();
    app.ring(call("k", "dm", 1, &["mira"], &["theo"]));
    // This one is answered on another device before that.
    app.ring(call("l", "dm", 1, &["mira"], &["theo"]));
    app.ring(call("l", "dm", 2, &[], &["theo", "mira"]));
    assert!(app.shown.is_empty());
    app.store(HOME).authorize().unwrap();
    app.pass(5_000);
    assert_eq!(app.sees(), [("Theo Park is calling", "Video call")]);
    assert_eq!(app.screen[0].cue, Some(Cue::Ring));
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_meeting_is_announced_when_it_is_planned_moved_and_open() {
    let mut app = App::start();
    let starts = START + 60 * 60_000;
    app.meet(meeting("t", starts, "scheduled"));
    assert_eq!(app.sees(), [("Trail plan is planned", "You are invited.")]);
    assert_eq!(app.screen[0].when, Some(starts));
    // The same again is no news.
    app.meet(meeting("t", starts, "scheduled"));
    assert_eq!(app.shown.len(), 1);
    app.meet(meeting("t", starts + 1, "scheduled"));
    assert_eq!(app.shown[1].title, "Trail plan has another time");
    app.meet(meeting("t", starts + 1, "open"));
    assert_eq!(app.shown[2].title, "Trail plan is open");
    // Only the newest still holds.
    assert_eq!(app.sees(), [("Trail plan is open", "You can join now.")]);
    // It is over, and nobody can join any more.
    app.meet(meeting("t", starts + 1, "ended"));
    assert!(app.screen.is_empty());
}

#[test]
fn a_meeting_that_opened_while_the_app_was_away_is_announced_if_it_is_recent() {
    let mut app = App::start();
    app.quit();
    app.pass(60 * MINUTE);
    // Both open five minutes before they start.
    let now = app.server_now();
    let old = meeting("old", now - 40 * 60_000, "open");
    let new = meeting("new", now + 4 * 60_000, "open");
    app.world.meetings.insert("old".into(), old);
    app.world.meetings.insert("new".into(), new);
    app.launch();
    assert_eq!(app.shown.len(), 1);
    assert!(app.shown[0].id.ends_with("meeting:new:open"));
}

#[test]
fn a_host_hears_who_waits_at_the_door() {
    let mut app = App::start();
    let mut own = meeting("t", START, "open");
    own["hosts"] = json!(true);
    own["createdBy"] = json!("mira");
    app.meet(own);
    let knock = json!({"meeting": "t", "user": "nina", "kind": "knock", "state": "waiting",
        "requestedAt": app.server_now(), "expiresAt": app.server_now() + 600_000});
    let door =
        |waiting: serde_json::Value| json!({"meeting": "t", "own": null, "waiting": waiting});
    app.emit("meetings", "waiting", door(json!([knock])));
    let last = app.sees().pop().unwrap();
    assert_eq!(
        last,
        (
            "Nina Finch wants to join",
            "They wait at the door of Trail plan."
        )
    );
    app.emit("meetings", "waiting", door(json!([])));
    let titles: Vec<&str> = app.sees().into_iter().map(|(title, _)| title).collect();
    assert!(!titles.contains(&"Nina Finch wants to join"));
}
