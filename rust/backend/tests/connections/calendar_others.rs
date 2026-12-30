//! Somebody else changes the same events in Google Calendar while a change of Mira's is under way:
//! before each request that Aulora makes, once with every answer and once with a lost one. Whatever
//! they did stays as they did it, because nobody here has seen it.
use super::{
    calendar::{MAIN, at, draft, events, hour, refresh, world, written},
    calendar_more::{change, gone, of, starts},
    google::Google,
    net::Fault,
    world::{HOUR, MINUTE, Person, World},
};
use aulora_api::{calendar::*, connections::Access};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const DAY: i64 = 24 * HOUR;
const FIRST: &str = "2027-01-18T09:00:00Z";

/// What Mira wants, from the fifth day on or of the fifth day.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wants {
    MoveOne,
    DeleteOne,
    RenameAll,
    MoveAll,
    /// Every time stays, and only the end is later.
    LengthenAll,
    DeleteAll,
    MoveLater,
    DeleteLater,
}

impl Wants {
    /// Google sets back single changes with the change of the series, without a look at them.
    fn resets(self) -> bool {
        matches!(self, Self::MoveAll | Self::LengthenAll | Self::DeleteAll)
    }
}

/// What somebody else does meanwhile.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    /// Renames the fifth day alone.
    Rename,
    /// The sixth day doesn't happen.
    Cancel,
    /// The series goes on for longer.
    Extend,
    /// Of the series that was just made, only two times are left, and somebody comes too.
    Shorten,
    /// Renames one day of the series that was just made, whose version stays the same by that. The
    /// old one goes on for longer, so the change can't be finished.
    RenameNew,
}

/// What they left behind.
#[derive(Default)]
struct Left {
    /// The events that they changed, as they are then.
    events: Vec<(String, Value)>,
    /// The old series still had all its times.
    whole: bool,
}

fn mark(id: &str, day: i64) -> String {
    let day = at(FIRST) + day * DAY;
    let day = jiff::Timestamp::from_millisecond(day).unwrap();
    format!("{id}_{}", day.strftime("%Y%m%dT%H%M%SZ"))
}

/// One time of a series that was changed on its own.
fn single(id: &str, day: i64, title: &str, later: i64) -> Value {
    let begins = at(FIRST) + day * DAY;
    let text = |at: i64| jiff::Timestamp::from_millisecond(at).unwrap().to_string();
    let mut one = hour(title, &text(begins + later));
    one["recurringEventId"] = id.into();
    one["originalStartTime"] = json!({"dateTime": text(begins), "timeZone": "Europe/Berlin"});
    one
}

fn is_whole(google: &Google, id: &str) -> bool {
    let series = google.event(MAIN, id).unwrap_or_default();
    series["recurrence"][0]
        .as_str()
        .is_some_and(|rule| rule.contains("COUNT="))
}

/// The series goes on for longer, if it is still there.
fn extend(google: &mut Google, id: &str) -> Option<String> {
    let mut series = google.event(MAIN, id)?;
    if series["status"] == "cancelled" {
        return None;
    }
    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=12"]);
    google.put(MAIN, id, series);
    Some(id.to_owned())
}

impl Does {
    fn act(self, google: &mut Google, id: &str) -> Left {
        let whole = is_whole(google, id);
        let changed = match self {
            Self::Rename => {
                let one = mark(id, 4);
                google.put(MAIN, &one, single(id, 4, "Theirs", 0));
                vec![one]
            }
            Self::Cancel => {
                let one = mark(id, 5);
                let mut gone = single(id, 5, "Gone", 0);
                gone["status"] = "cancelled".into();
                google.put(MAIN, &one, gone);
                vec![one]
            }
            Self::Extend => extend(google, id).into_iter().collect(),
            Self::Shorten => {
                let new = google.find(MAIN, &format!("New {id}"));
                let new = new.inspect(|new| {
                    let mut series = google.event(MAIN, new).unwrap();
                    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=2"]);
                    series["attendees"] = json!([{"email": "liv@elsewhere.example"}]);
                    google.put(MAIN, new, series);
                });
                new.into_iter().collect()
            }
            Self::RenameNew => {
                let mut changed = Vec::from_iter(extend(google, id));
                if let Some(new) = google.find(MAIN, &format!("New {id}")) {
                    // An hour later than the old one was.
                    let begins = at(FIRST) + 5 * DAY + HOUR;
                    let begins = jiff::Timestamp::from_millisecond(begins).unwrap();
                    let mut one = hour("Theirs", &begins.to_string());
                    one["recurringEventId"] = new.as_str().into();
                    one["originalStartTime"] =
                        json!({"dateTime": begins.to_string(), "timeZone": "Europe/Berlin"});
                    let own = format!("{new}_{}", begins.strftime("%Y%m%dT%H%M%SZ"));
                    google.put(MAIN, &own, one);
                    changed.push(own);
                    // And the series that it belongs to.
                    changed.push(new);
                }
                changed
            }
        };
        let events = changed.into_iter().map(|id| {
            let event = google.event(MAIN, &id).unwrap();
            (id, event)
        });
        Left {
            events: events.collect(),
            whole,
        }
    }
}

async fn ask(world: &World, mira: &Person, id: &str, wants: Wants) -> Write {
    let all = events(world, mira).await;
    let day = at(FIRST) + 4 * DAY;
    let own = of(&all, id).into_iter().find(|one| starts(one) == day);
    let own = own.unwrap();
    let new = |title: &str, hour: &str| draft(title, &format!("2027-01-22T{hour}:00Z"));
    let command = match wants {
        Wants::MoveOne => change(own, Reach::One, new("Mine", "15:00")),
        Wants::RenameAll => change(own, Reach::All, new(&format!("New {id}"), "09:00")),
        Wants::MoveAll => change(own, Reach::All, new(&format!("New {id}"), "10:00")),
        Wants::LengthenAll => {
            let mut longer = new(&format!("New {id}"), "09:00");
            longer.end = When::Time {
                at: day + 2 * HOUR,
                zone: "Europe/Berlin".into(),
            };
            change(own, Reach::All, longer)
        }
        Wants::MoveLater => change(own, Reach::Later, new(&format!("New {id}"), "10:00")),
        Wants::DeleteOne | Wants::DeleteAll | Wants::DeleteLater => {
            let reach = match wants {
                Wants::DeleteOne => Reach::One,
                Wants::DeleteAll => Reach::All,
                _ => Reach::Later,
            };
            return world.command(mira, &gone(own, reach)).await.read();
        }
    };
    world.command(mira, &command).await.read()
}

/// Goes through every step. `lost` is the request whose first answer never arrives.
async fn at_every_step(wants: Wants, does: Does, lost: Option<&'static str>) {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let mut gaps = 0;
    for step in 0.. {
        assert!(step < 40, "it never ends");
        let case = format!("{wants:?}, {does:?} before request {step}, lost: {lost:?}");
        let id = format!("daily{step}");
        {
            let mut google = world.net.google.lock().unwrap();
            let mut series = hour(&id, FIRST);
            series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=8"]);
            google.put(MAIN, &id, series);
            // Two that everybody knows.
            google.put(MAIN, &mark(&id, 2), single(&id, 2, &id, HOUR));
            google.put(MAIN, &mark(&id, 6), single(&id, 6, &id, HOUR));
        }
        refresh(&world, &mira).await;
        let made = ask(&world, &mira, &id, wants).await;
        world.net.calm();
        if let Some(place) = lost {
            world.net.fail(place, Fault::AnswerLost);
        }
        let left = Arc::new(Mutex::new(Left::default()));
        let (theirs, series) = (left.clone(), id.clone());
        let act = move |google: &mut Google| {
            *theirs.lock().unwrap() = does.act(google, &series);
        };
        world.net.meanwhile(step, Box::new(act));
        for _ in 0..5 {
            world.drain().await;
            world.advance(5 * MINUTE);
        }
        let end = written(&world, &mira, &made.id).await;
        assert_ne!(end, Written::Sending, "{case}");
        let Some(before) = world.net.broke_in() else {
            // Nobody came in between any more.
            let google = world.net.google.lock().unwrap();
            let is_double = lost == Some(POST) && wants == Wants::MoveLater;
            if is_double {
                // Nobody knows what Google made, so both stay.
                assert!(matches!(end, Written::Failed { .. }), "{case}: {end:?}");
                assert!(is_whole(&google, &id), "{case}");
                assert!(google.find(MAIN, &format!("New {id}")).is_some(), "{case}");
            } else {
                assert_eq!(end, Written::Done, "{case}");
            }
            // At most the moment between the last look and the request itself.
            assert!(gaps <= 2, "{case}: {gaps}");
            break;
        };
        let google = world.net.google.lock().unwrap();
        let left = left.lock().unwrap();
        // Right before the request that changes the series itself.
        let own = format!("/events/{id}?");
        let is_write = ["PATCH ", "DELETE "]
            .iter()
            .any(|how| before.starts_with(how));
        let is_last = is_write && before.contains(&own);
        let is_single = matches!(does, Does::Rename | Does::Cancel);
        if is_last && ((is_single && wants.resets()) || does == Does::Shorten) {
            gaps += 1;
            continue;
        }
        for (id, event) in &left.events {
            assert_eq!(
                google.event(MAIN, id).as_ref(),
                Some(event),
                "{case}: {before}"
            );
        }
        if does == Does::Shorten && left.whole && !left.events.is_empty() {
            // The new one has fewer times by now, so the old one has to keep its own.
            assert!(is_whole(&google, &id), "{case}: {before}");
        }
    }
    world.server.close().await;
}

const POST: &str = "POST www.googleapis.com/calendar/v3/calendars/mira";
const PATCH: &str = "PATCH ";
const DELETE: &str = "DELETE ";

#[tokio::test(flavor = "multi_thread")]
async fn one_time_that_others_change_at_any_step_stays_theirs() {
    for does in [Does::Rename, Does::Extend] {
        at_every_step(Wants::MoveOne, does, None).await;
        at_every_step(Wants::MoveOne, does, Some(PATCH)).await;
        at_every_step(Wants::DeleteOne, does, Some(DELETE)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_that_others_change_at_any_step_stays_theirs() {
    for does in [Does::Rename, Does::Cancel, Does::Extend] {
        at_every_step(Wants::MoveAll, does, None).await;
        at_every_step(Wants::MoveAll, does, Some(PATCH)).await;
    }
    at_every_step(Wants::RenameAll, Does::Rename, Some(PATCH)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_longer_or_deleted_series_takes_nothing_with_it_that_nobody_saw() {
    for does in [Does::Rename, Does::Cancel] {
        at_every_step(Wants::LengthenAll, does, None).await;
        at_every_step(Wants::DeleteAll, does, None).await;
    }
    at_every_step(Wants::DeleteAll, Does::Extend, Some(DELETE)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_split_that_others_change_at_any_step_loses_no_time() {
    for does in [Does::Rename, Does::Cancel, Does::Extend] {
        at_every_step(Wants::DeleteLater, does, Some(PATCH)).await;
    }
    for does in [Does::Rename, Does::Extend, Does::Shorten] {
        at_every_step(Wants::MoveLater, does, None).await;
        at_every_step(Wants::MoveLater, does, Some(PATCH)).await;
        at_every_step(Wants::MoveLater, does, Some(POST)).await;
    }
}

/// The version of a series says nothing about a change of one of its days.
#[tokio::test(flavor = "multi_thread")]
async fn a_day_of_the_new_series_that_others_change_at_any_step_stays_theirs() {
    at_every_step(Wants::MoveLater, Does::RenameNew, None).await;
    at_every_step(Wants::MoveLater, Does::RenameNew, Some(PATCH)).await;
}

/// Google does a change at once, and its answer takes long. A read has brought by then what somebody
/// else did after that, and no other read brings it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_answer_puts_nothing_over_what_was_read_since() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    for (id, is_cancelled) in [("late1", false), ("late2", true)] {
        let put = |title: &str| {
            let mut google = world.net.google.lock().unwrap();
            google.put(MAIN, id, hour(title, FIRST));
        };
        put("Before");
        refresh(&world, &mira).await;
        let all = events(&world, &mira).await;
        let mine = change(of(&all, "Before")[0], Reach::One, draft("Mine", FIRST));
        let made: Write = world.command(&mira, &mine).await.read();
        let held = world.net.hold_answer(&format!("/events/{id}?"));
        let others = async {
            held.has_left().await;
            if is_cancelled {
                world.net.google.lock().unwrap().remove(MAIN, id);
            } else {
                put("Theirs");
            }
            world.command(&mira, &Refresh {}).await.ok();
            world.drain().await;
            held.arrives();
        };
        tokio::join!(world.drain(), others);
        world.advance(MINUTE);
        assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
        for _ in 0..2 {
            let all = events(&world, &mira).await;
            assert!(of(&all, "Mine").is_empty(), "{id}");
            assert_eq!(of(&all, "Theirs").len(), 1, "{id}");
            refresh(&world, &mira).await;
        }
    }
    world.server.close().await;
}

/// The old page is still open, and the series has gone on since.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_all_from_a_single_one_needs_the_series_as_it_was() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let id = "daily";
    let series = |rule: &str| {
        let mut series = hour(id, FIRST);
        series["recurrence"] = json!([rule]);
        world.net.google.lock().unwrap().put(MAIN, id, series);
    };
    series("RRULE:FREQ=DAILY;COUNT=4");
    let moved = single(id, 2, "Moved", HOUR);
    let put = |value| {
        world
            .net
            .google
            .lock()
            .unwrap()
            .put(MAIN, &mark(id, 2), value)
    };
    put(moved);
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let seen = of(&all, "Moved")[0].clone();
    assert!(seen.series_version.is_some() && of(&all, id)[0].series_version.is_none());

    series("RRULE:FREQ=DAILY;COUNT=9");
    refresh(&world, &mira).await;
    for reach in [Reach::Later, Reach::All] {
        let old = world.command(&mira, &gone(&seen, reach)).await;
        old.refused("conflict");
    }
    // Whoever says nothing about it hasn't seen it.
    let mut silent = gone(&seen, Reach::All);
    silent.series_version = None;
    world.command(&mira, &silent).await.refused("conflict");
    let all = events(&world, &mira).await;
    let now = gone(of(&all, "Moved")[0], Reach::All);
    let made: Write = world.command(&mira, &now).await.read();
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
    world.server.close().await;
}

/// A command can wait on a device for long. Whoever said yes to it hasn't seen what changed since, and
/// the version of the series doesn't tell.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_command_takes_nothing_with_it_that_changed_since() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let id = "daily";
    let put = |id: &str, value| world.net.google.lock().unwrap().put(MAIN, id, value);
    let mut series = hour(id, FIRST);
    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=8"]);
    put(id, series);
    put(&mark(id, 2), single(id, 2, "Known", HOUR));
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let day = at(FIRST) + DAY;
    let seen = of(&all, id).into_iter().find(|one| starts(one) == day);
    let (seen, known) = (seen.unwrap(), of(&all, "Known")[0]);
    let mut longer = draft(id, "2027-01-19T09:00:00Z");
    longer.end = When::Time {
        at: day + 2 * HOUR,
        zone: "Europe/Berlin".into(),
    };
    let moved = draft(id, "2027-01-19T10:00:00Z");
    let words = change(seen, Reach::All, draft("Renamed", "2027-01-19T09:00:00Z"));

    // The third day gets a name of its own, and Aulora hears of it before the commands come.
    let theirs = mark(id, 3);
    put(&theirs, single(id, 3, "Theirs", 0));
    refresh(&world, &mira).await;
    for late in [
        change(seen, Reach::All, longer),
        change(seen, Reach::All, moved.clone()),
        change(seen, Reach::Later, moved),
    ] {
        world.command(&mira, &late).await.refused("conflict");
    }
    // The same from a time that is an event of its own.
    for late in [
        gone(seen, Reach::All),
        gone(seen, Reach::Later),
        gone(known, Reach::All),
        gone(known, Reach::Later),
    ] {
        world.command(&mira, &late).await.refused("conflict");
    }
    // Words alone set nothing back.
    let made: Write = world.command(&mira, &words).await.read();
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
    let there = |id: &str| world.net.google.lock().unwrap().event(MAIN, id).unwrap();
    assert_eq!(there(&theirs)["summary"], "Theirs");
    // Whoever looks again has seen it.
    let all = events(&world, &mira).await;
    let now = gone(of(&all, "Renamed")[0], Reach::All);
    let made: Write = world.command(&mira, &now).await.read();
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
    assert_eq!(there(id)["status"], "cancelled");
    world.server.close().await;
}

/// The first half was cut, nobody heard of it, and then Mira moves what is left of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_half_stays_if_the_first_was_moved_since() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let mut series = hour("Daily", FIRST);
    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=10"]);
    world.net.google.lock().unwrap().put(MAIN, "daily", series);
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let new = draft("New", "2027-01-22T10:00:00Z");
    let split = change(of(&all, "Daily")[4], Reach::Later, new);
    world.net.fail(PATCH, Fault::AnswerLost);
    let split: Write = world.command(&mira, &split).await.read();
    world.drain().await;
    // What is left has another name for its last change, and ends after the cut. No time passes until
    // then, or the split is tried again first.
    world.command(&mira, &Refresh {}).await.ok();
    world.drain().await;
    let all = events(&world, &mira).await;
    let rest = of(&all, "Daily");
    assert_eq!(rest.len(), 4);
    let next = draft("Daily", "2027-01-19T09:00:00Z");
    let moved = change(rest[0], Reach::All, next);
    let moved: Write = world.command(&mira, &moved).await.read();
    world.drain().await;
    assert_eq!(written(&world, &mira, &moved.id).await, Written::Done);
    for _ in 0..4 {
        world.advance(5 * MINUTE);
        world.drain().await;
    }
    let end = written(&world, &mira, &split.id).await;
    assert!(matches!(end, Written::Failed { .. }), "{end:?}");
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    assert_eq!((of(&all, "Daily").len(), of(&all, "New").len()), (4, 6));
    world.server.close().await;
}

/// Mira is on the way with a yes, and says something else in Google Calendar.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_word_of_a_guest_counts_at_every_step() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let own = |event: &Value| event["attendees"][1].clone();
    for (is_own, lost) in [
        (true, None),
        (true, Some(PATCH)),
        (false, None),
        (false, Some(PATCH)),
    ] {
        for step in 0.. {
            assert!(step < 40, "it never ends");
            let case = format!("own: {is_own}, before request {step}, lost: {lost:?}");
            let id = format!(
                "dinner{step}{}{}",
                u8::from(is_own),
                u8::from(lost.is_some())
            );
            let mut event = hour(&id, "2027-01-20T18:00:00Z");
            event["organizer"] = json!({"email": "theo@example.com"});
            event["attendees"] = json!([
                {"email": "theo@example.com", "organizer": true, "responseStatus": "accepted"},
                {"email": MAIN, "self": true, "responseStatus": "needsAction"},
                {"email": "liv@elsewhere.example", "responseStatus": "needsAction"},
            ]);
            world.net.google.lock().unwrap().put(MAIN, &id, event);
            refresh(&world, &mira).await;
            let all = events(&world, &mira).await;
            let seen = of(&all, &id)[0];
            let yes = Respond {
                calendar: seen.calendar.clone(),
                event: seen.event.clone(),
                version: seen.version.clone(),
                series_version: None,
                reach: Reach::One,
                at: Some(seen.start.clone()),
                answer: Answer::Accepted,
                note: "I bring bread".into(),
                notify: false,
            };
            let made: Write = world.command(&mira, &yes).await.read();
            world.net.calm();
            if let Some(place) = lost {
                world.net.fail(place, Fault::AnswerLost);
            }
            let name = id.clone();
            let act = move |google: &mut Google| {
                let mut event = google.event(MAIN, &name).unwrap();
                let who = if is_own { 1 } else { 2 };
                event["attendees"][who]["responseStatus"] = "declined".into();
                event["attendees"][who]["comment"] = "Travelling".into();
                google.put(MAIN, &name, event);
            };
            world.net.meanwhile(step, Box::new(act));
            for _ in 0..5 {
                world.drain().await;
                world.advance(5 * MINUTE);
            }
            let end = written(&world, &mira, &made.id).await;
            assert_ne!(end, Written::Sending, "{case}");
            let before = world.net.broke_in();
            let now = world.net.google.lock().unwrap().event(MAIN, &id).unwrap();
            let Some(before) = before else {
                assert_eq!(
                    (end, own(&now)["comment"].clone()),
                    (Written::Done, json!("I bring bread"))
                );
                break;
            };
            if is_own {
                assert_eq!(own(&now)["comment"], "Travelling", "{case}");
                continue;
            }
            let theirs = &now["attendees"][2];
            assert_eq!(
                (&theirs["responseStatus"], &theirs["comment"]),
                (&json!("declined"), &json!("Travelling")),
                "{case}"
            );
            if lost.is_some() && before.starts_with(PATCH) {
                // Google refused it, because the event was another one by then, and nobody heard
                // that. It looks the same if it arrived and Mira took it back since. So Aulora doesn't
                // say it once more, and says that nobody knows.
                let unsure = "Nobody can say whether all of this change arrived, because somebody \
                    else changed the event too. Aulora has stopped there. Look at it in Google \
                    Calendar.";
                let unsure = Written::Failed {
                    message: unsure.into(),
                };
                assert_eq!(end, unsure, "{case}");
                assert_eq!(
                    own(&now),
                    json!({"email": MAIN, "self": true, "responseStatus": "needsAction"}),
                    "{case}"
                );
            } else {
                assert_eq!(end, Written::Done, "{case}");
                assert_eq!(own(&now)["responseStatus"], "accepted", "{case}");
                assert_eq!(own(&now)["comment"], "I bring bread", "{case}");
            }
        }
    }
    world.server.close().await;
}
