//! A push wakes a phone, whose app may not run.

use aulora_account::fixtures::id;
use serde_json::{Value, json};

use super::world::{App, HOME, MINUTE, call, meeting, review};
use crate::*;

fn woken(kind: &str, subject: &str, at: i64) -> Value {
    json!({"wake": "w1", "kind": kind, "subject": subject, "channel": null, "at": at})
}

/// The push comes, with or without its ID. Returns what came of it.
fn push(app: &mut App) -> Outcome {
    let number = app.number();
    let wake = Some(id("w1"));
    app.call(|notices, accounts, now| notices.woken(accounts, number, wake, now));
    let (own, outcome) = app.woken.pop().expect("no answer to a push");
    assert_eq!(own, Some(id("w1")));
    assert!(app.woken.is_empty());
    outcome
}

/// Nobody hears of anything over the connection.
fn asleep() -> App {
    let mut app = App::start();
    app.cut();
    app.online = true;
    app
}

#[test]
fn a_push_becomes_a_notice_without_a_live_connection() {
    let mut app = asleep();
    let own = app.say("general", "theo", "hello");
    let at = app.server_now();
    app.world
        .wakes
        .insert("w1".into(), woken("message", &own, at));
    let Outcome::Shown(notice) = push(&mut app) else {
        panic!("nothing shown");
    };
    assert_eq!(notice.title, "Theo Park in #general");
    assert_eq!(notice.body, "hello");
    // The same push again, and the live connection a little later.
    assert_eq!(push(&mut app), Outcome::Nothing);
    app.reconnect();
    assert_eq!(app.shown.len(), 1);
}

#[test]
fn a_push_for_something_that_is_gone_shows_nothing() {
    let mut app = asleep();
    let own = app.add("general", "theo", "hello", |_| {});
    let at = app.server_now();
    app.world
        .wakes
        .insert("w1".into(), woken("message", &own, at));
    app.world.lost.insert("general".into());
    assert_eq!(push(&mut app), Outcome::Nothing);
    app.world.wakes.clear();
    assert_eq!(push(&mut app), Outcome::Nothing);
}

#[test]
fn a_push_without_an_answer_says_so() {
    let mut app = asleep();
    app.online = false;
    assert_eq!(push(&mut app), Outcome::Unreachable);
}

#[test]
fn every_kind_of_push_has_words() {
    let mut app = asleep();
    let at = app.server_now();
    let world = &mut app.world;
    let ring = call("k", "dm", 1, &["mira"], &["theo"]);
    world.calls.insert("k".into(), ring);
    world.meetings.insert("t".into(), meeting("t", at, "open"));
    world.cards.insert("c1".into(), "Paint the signs");
    world.queue = json!([review(2)]);
    let expected = [
        ("ring", "k", "Theo Park is calling"),
        ("missedCall", "k", "Missed call from Theo Park"),
        ("meeting", "t", "Trail plan is open"),
        ("card", "c1", "There is news on a card"),
        ("review", "e1", "A review is waiting for you"),
    ];
    for (kind, subject, title) in expected {
        app.world
            .wakes
            .insert("w1".into(), woken(kind, subject, at));
        let Outcome::Shown(notice) = push(&mut app) else {
            panic!("nothing for {kind}");
        };
        assert_eq!(notice.title, title);
    }
}

#[test]
fn a_late_push_for_a_call_doesnt_ring() {
    let mut app = asleep();
    let ring = call("k", "dm", 1, &["mira"], &["theo"]);
    app.world.calls.insert("k".into(), ring);
    let at = app.server_now();
    app.world.wakes.insert("w1".into(), woken("ring", "k", at));
    app.online = false;
    app.pass(2 * MINUTE);
    app.online = true;
    assert_eq!(push(&mut app), Outcome::Nothing);
    assert!(app.shown.is_empty());
}

#[test]
fn a_quiet_device_stays_quiet() {
    let mut app = asleep();
    app.set(|settings| settings.on = false);
    let own = app.add("general", "theo", "hello", |_| {});
    let at = app.server_now();
    app.world
        .wakes
        .insert("w1".into(), woken("message", &own, at));
    assert_eq!(push(&mut app), Outcome::Nothing);
}

/// The process that a push wakes on an iPhone. It has no store and no connection.
#[test]
fn a_process_beside_the_app_shares_what_was_decided() {
    let mut app = App::start();
    app.say("general", "theo", "one");
    app.cut();
    app.online = true;
    let second = app.say("general", "theo", "two");
    let at = app.server_now();
    let wakes = [("w1", "m1"), ("w2", second.as_str())];
    for (wake, message) in wakes {
        app.world
            .wakes
            .insert(wake.into(), woken("message", message, at));
    }
    let ledger = app.ledger.clone();
    assert!(ledger.contains("m1") && !ledger.contains("one") && !ledger.contains("theo"));
    let left = app.beside(&ledger, "w1");
    assert_eq!(left.outcome, Outcome::Nothing, "the app has shown it");
    let left = app.beside(&ledger, "w2");
    let Outcome::Shown(notice) = left.outcome else {
        panic!("nothing shown");
    };
    assert_eq!((&*notice.title, &*notice.body), ("Theo Park", "two"));
    // The app comes back, and then its connection with the same message.
    let number = app.number();
    app.call(|notices, accounts, now| notices.reopened(accounts, number, &left.ledger, now));
    app.reconnect();
    assert_eq!(app.shown.len(), 1);
}

/// An iPhone's process for pushes left something, and the store hasn't opened when someone signs
/// out. Nobody would know of those notices any more.
#[test]
fn whoever_signs_out_takes_waiting_notices_along_and_nobody_elses() {
    let mut other = App::start();
    let first = other.say("general", "theo", "one");
    let ledger = other.ledger.clone();
    let second = other.say("general", "theo", "two");
    let later = other.ledger.clone();
    assert!(ledger.contains(&first) && later.contains(&second));

    let mut app = App::with_two();
    let now = app.now();
    let numbers: Vec<u64> = app.accounts.all().iter().map(|own| own.number).collect();
    let [gone, stays] = numbers[..] else {
        panic!("{numbers:?}")
    };
    let mut notices = Notices::new(Settings::default(), 0);
    // The jobs for the stores aren't done.
    notices.told(&mut app.accounts, &[], now);
    let begins = Notices::begins(&app.accounts);
    assert_ne!(begins[0], begins[1]);
    // Twice, because the app came to the front again.
    for text in [&ledger, &later] {
        for number in [gone, stays] {
            notices.reopened(&mut app.accounts, number, text, now);
        }
    }
    drop(app.accounts.sign_out(gone, now));
    let step = notices.told(&mut app.accounts, &[], now);
    for message in [&first, &second] {
        let own = |hidden: &&String| hidden.contains(message.as_str());
        assert_eq!(step.hides.iter().filter(own).count(), 1, "{:?}", step.hides);
    }
    assert!(step.hides.iter().all(|id| id.starts_with(&begins[0])));
    assert_eq!(step.leaves, begins[..1]);
    assert_eq!(Notices::begins(&app.accounts), begins[1..]);
}

#[test]
fn what_another_process_left_is_taken_once_the_store_has_it() {
    let mut other = App::start();
    let message = other.say("general", "theo", "one");
    let ledger = other.ledger.clone();

    let mut app = App::start();
    let (now, number) = (app.now(), app.number());
    let mut notices = Notices::new(Settings::default(), 0);
    let open = notices.told(&mut app.accounts, &[], now).jobs;
    let step = notices.reopened(&mut app.accounts, number, &ledger, now);
    let saves = |jobs: &[Job]| jobs.iter().any(|job| job.ledger().is_some());
    assert!(!saves(&step.jobs) && step.taken.is_empty());

    let mut backs = vec![];
    for job in open {
        backs.extend(job.run(app.store(HOME)));
    }
    let mut first = vec![];
    for back in backs {
        let step = notices.back(&mut app.accounts, back, now);
        assert!(step.taken.is_empty(), "nobody has saved it");
        first.extend(step.jobs);
    }
    // It comes to the front again before that save is done.
    let step = notices.reopened(&mut app.accounts, number, &ledger, now);
    let again = step.jobs;
    assert!(saves(&first) && saves(&again));
    let mut taken = vec![];
    for job in first.into_iter().chain(again) {
        assert!(taken.is_empty(), "one save was still to come");
        let is_kept = job.ledger().is_some_and(|text| text.contains(&message));
        let Some(back) = job.run(app.store(HOME)) else {
            continue;
        };
        assert!(is_kept);
        // Nothing is saved because something was saved, or it would never end.
        let step = notices.back(&mut app.accounts, back, now);
        assert!(!saves(&step.jobs), "{:?}", step.jobs);
        taken = step.taken;
    }
    assert_eq!(taken, [number]);
}

/// Runs these jobs and all that come of them. Returns how many saves said nothing, and how many said
/// that they are done.
fn saves(notices: &mut Notices, app: &mut App, mut jobs: Vec<Job>) -> (usize, usize) {
    let now = app.now();
    let (mut quiet, mut said, mut rounds) = (0, 0, 0);
    while !jobs.is_empty() {
        rounds += 1;
        assert!(rounds < 5, "it saves in a loop");
        for job in std::mem::take(&mut jobs) {
            let is_save = job.ledger().is_some();
            let back = job.run(app.store(HOME));
            if is_save {
                quiet += usize::from(back.is_none());
                said += usize::from(back.is_some());
            }
            if let Some(back) = back {
                jobs.extend(notices.back(&mut app.accounts, back, now).jobs);
            }
        }
    }
    (quiet, said)
}

/// A web page hands on whatever comes of each job, too. Only a save of what another process left
/// has to be heard of.
#[test]
fn a_save_of_its_own_says_nothing() {
    let mut other = App::start();
    other.say("general", "theo", "one");
    let (notice, ledger) = (other.screen[0].id.clone(), other.ledger.clone());

    let mut app = App::start();
    let (now, number) = (app.now(), app.number());
    let mut notices = Notices::new(Settings::default(), 0);
    let first = notices.told(&mut app.accounts, &[], now).jobs;
    assert_eq!(saves(&mut notices, &mut app, first).1, 0);
    let left = notices.reopened(&mut app.accounts, number, &ledger, now);
    assert_eq!(saves(&mut notices, &mut app, left.jobs).1, 1);
    // Someone touches that notice, so it is gone from now on.
    let (place, step) = notices.touched(&mut app.accounts, &notice, now);
    assert!(place.is_some());
    assert_eq!(saves(&mut notices, &mut app, step.jobs), (1, 0));
}

/// A silent push comes.
fn hush(app: &mut App) {
    let number = app.number();
    let wake = Some(id("w9"));
    app.call(|notices, accounts, now| notices.hushed(accounts, number, wake, now));
    assert_eq!(app.woken.pop(), Some((Some(id("w9")), Outcome::Nothing)));
    assert!(app.woken.is_empty());
}

#[test]
fn what_is_over_goes_with_a_silent_push() {
    let mut app = asleep();
    let at = app.server_now();
    let own = app.say("general", "theo", "hello");
    let other = app.say("general", "theo", "are you there?");
    let ring = call("k", "dm", 1, &["mira"], &["theo"]);
    app.world.calls.insert("k".into(), ring);
    let planned = meeting("t", at, "cancelled");
    app.world.meetings.insert("t".into(), planned);
    let all = [
        ("message", own.as_str()),
        ("message", other.as_str()),
        ("ring", "k"),
        ("meeting", "t"),
    ];
    for (kind, subject) in all {
        let about = woken(kind, subject, at);
        app.world.wakes.insert("w1".into(), about);
        assert!(matches!(push(&mut app), Outcome::Shown(_)), "{kind}");
    }
    assert_eq!(app.sees().len(), 4);
    app.world.gone = json!([
        {"kind": "message", "subject": own},
        {"kind": "ring", "subject": "k"},
        // It was taken back so that the phone could say that it is cancelled.
        {"kind": "meeting", "subject": "t"},
    ]);
    let before = app.shown.len();
    hush(&mut app);
    let left = app.sees();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&("Theo Park in #general", "are you there?")));
    // It says nothing itself, and asking again does no harm.
    hush(&mut app);
    assert_eq!((app.shown.len(), app.sees().len()), (before, 2));
    // Nobody answers. Then somebody comes back to the app, with a connection.
    app.world.gone = json!([{"kind": "message", "subject": other}]);
    app.online = false;
    hush(&mut app);
    assert_eq!(app.sees().len(), 2);
    app.online = true;
    app.reconnect();
    app.call(|notices, accounts, now| notices.came_back(accounts, now));
    assert!(!app.sees().iter().any(|(_, body)| *body == "are you there?"));
}

/// Whoever has to sign in again must not read on, and neither must anybody else who has the
/// phone. What the device has kept stays for them.
#[test]
fn an_account_without_a_session_shows_no_notice() {
    let mut app = App::start();
    app.say("general", "theo", "hello");
    assert_eq!(app.sees().len(), 1);
    let begins = Notices::begins(&app.accounts);
    app.lapse();
    assert!(app.sees().is_empty());
    assert!(Notices::begins(&app.accounts).is_empty() && begins.len() == 1);
}
