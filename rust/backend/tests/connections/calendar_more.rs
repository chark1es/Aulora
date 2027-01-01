//! Series, invitations and calendars that only say when somebody is busy.
use super::{
    calendar::{BOSS, MAIN, at, calendar, draft, events, hour, refresh, titles, world, written},
    google::Mail,
    net::{Answer as Reply, Fault},
    world::{DAY, HOUR, MINUTE, Person, World},
};
use aulora_api::{
    calendar::*,
    connections::{Access, Service},
};
use serde_json::{Value, json};

const THEO: &str = "theo@example.com";
const OUT: &str = "liv@elsewhere.example";

pub fn starts(event: &Event) -> i64 {
    match event.start {
        When::Time { at, .. } => at,
        When::Day { .. } => panic!("a whole day"),
    }
}
pub fn of<'e>(events: &'e [Event], title: &str) -> Vec<&'e Event> {
    let named = |event: &&Event| event.title.as_deref() == Some(title);
    events.iter().filter(named).collect()
}
/// The days in January on which something with this title happens, and the hours in UTC.
fn days(events: &[Event], title: &str) -> Vec<String> {
    let time = |event: &&Event| {
        let at = jiff::Timestamp::from_millisecond(starts(event)).unwrap();
        at.strftime("%d %H:%M").to_string()
    };
    of(events, title).iter().map(time).collect()
}
fn mails(world: &World) -> Vec<Mail> {
    std::mem::take(&mut world.net.google.lock().unwrap().mails)
}
fn to(who: &[&str], event: &str) -> Vec<Mail> {
    let mail = |to: &&str| Mail {
        to: (*to).into(),
        event: event.into(),
    };
    who.iter().map(mail).collect()
}
fn put(world: &World, calendar: &str, id: &str, value: Value) {
    world.net.google.lock().unwrap().put(calendar, id, value);
}
fn there(world: &World, id: &str) -> Value {
    let google = world.net.google.lock().unwrap();
    google.event(MAIN, id).unwrap_or_default()
}

async fn sent<C: aulora_api::Command<Output = Write>>(
    world: &World,
    person: &Person,
    command: &C,
) -> Written {
    let made: Write = world.command(person, command).await.read();
    world.drain().await;
    // What broke off is tried again.
    world.advance(MINUTE);
    world.drain().await;
    written(world, person, &made.id).await
}

/// A change of the time that this event is.
pub fn change(event: &Event, reach: Reach, draft: Draft) -> Update {
    Update {
        calendar: event.calendar.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: event.series_version.clone(),
        draft,
        notify: false,
        reach,
        at: Some(event.start.clone()),
    }
}
pub fn gone(event: &Event, reach: Reach) -> Delete {
    Delete {
        calendar: event.calendar.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: event.series_version.clone(),
        notify: false,
        reach,
        at: Some(event.start.clone()),
    }
}

fn invitation() -> Value {
    let mut event = hour("Dinner", "2027-01-20T18:00:00Z");
    event["organizer"] = json!({"email": THEO});
    event["attendees"] = json!([
        {"email": THEO, "organizer": true, "responseStatus": "accepted"},
        {"email": OUT, "responseStatus": "tentative", "comment": "Maybe late"},
        {"email": MAIN, "self": true, "responseStatus": "needsAction"},
    ]);
    event
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_answers_and_nobody_elses_answer_changes() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    put(&world, MAIN, "dinner", invitation());
    refresh(&world, &mira).await;
    let dinner = async || of(&events(&world, &mira).await, "Dinner")[0].clone();
    let seen = dinner().await;
    assert!(seen.invited && !seen.editable && seen.reaches.is_empty());
    let note = |event: &Event, email: &str| {
        let guest = event.guests.iter().find(|guest| guest.email == email);
        guest.map(|guest| (guest.answer, guest.note.clone()))
    };
    let late = (Answer::Tentative, Some("Maybe late".to_owned()));
    assert_eq!(note(&seen, OUT), Some(late.clone()));

    let answer = |event: &Event, answer: Answer, note: &str, notify: bool| Respond {
        calendar: event.calendar.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: event.series_version.clone(),
        reach: Reach::One,
        at: Some(event.start.clone()),
        answer,
        note: note.into(),
        notify,
    };
    // Somebody else answers at the same moment, and then the service is slow.
    let other = json!({"error": {"code": 412, "errors": [{"reason": "conditionNotMet"}]}});
    world
        .net
        .fail("PATCH ", Fault::Instead(Reply::new(412, other)));
    world.net.fail("PATCH ", Fault::AnswerLost);
    let yes = answer(&seen, Answer::Accepted, " I bring bread ", false);
    assert_eq!(sent(&world, &mira, &yes).await, Written::Done);
    let seen = dinner().await;
    let bread = (Answer::Accepted, Some("I bring bread".to_owned()));
    assert_eq!(note(&seen, MAIN), Some(bread));
    assert_eq!(note(&seen, OUT), Some(late));
    assert_eq!(seen.guests.len(), 3);
    // Theo has Google Calendar, so without a yes nobody gets a mail.
    assert_eq!(mails(&world), []);

    let no = answer(&seen, Answer::Declined, "", true);
    assert_eq!(sent(&world, &mira, &no).await, Written::Done);
    assert_eq!(note(&dinner().await, MAIN), Some((Answer::Declined, None)));
    assert_eq!(mails(&world), to(&[THEO], "dinner"));

    // Theo moves it, and Mira hasn't seen that.
    let seen = dinner().await;
    let mut moved = there(&world, "dinner");
    moved["start"]["dateTime"] = "2027-01-20T17:00:00Z".into();
    put(&world, MAIN, "dinner", moved);
    let maybe = answer(&seen, Answer::Tentative, "", false);
    let failed = sent(&world, &mira, &maybe).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    let own = there(&world, "dinner")["attendees"][2].clone();
    assert_eq!(own["responseStatus"], "declined");

    // Nobody answers without an invitation, says nothing, or writes a book.
    let events = events(&world, &mira).await;
    let own = of(&events, "Planning")[0];
    let foreign = answer(own, Answer::Accepted, "", false);
    world.command(&mira, &foreign).await.refused("denied");
    let seen = dinner().await;
    let nothing = answer(&seen, Answer::NeedsAction, "", false);
    world.command(&mira, &nothing).await.refused("invalid");
    let long = "x".repeat(MAX_NOTE + 1);
    let long = answer(&seen, Answer::Accepted, &long, false);
    world.command(&mira, &long).await.refused("invalid");
    world.server.close().await;
}

/// Every day at 9:00 in UTC from 18 to 27 January, with guests, a meeting room and a file.
/// The 20th is an hour later, and the 21st and the 25th don't happen.
async fn standup(access: Access) -> Option<(World, Person)> {
    let (world, mira) = world(access).await?;
    let mut series = hour("Stand-up", "2027-01-18T09:00:00Z");
    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=10", "EXDATE:20270125T090000Z"]);
    series["colorId"] = "7".into();
    series["attendees"] = json!([
        {"email": MAIN, "self": true, "organizer": true, "responseStatus": "accepted"},
        {"email": THEO, "responseStatus": "accepted"},
        {"email": OUT, "responseStatus": "declined"},
    ]);
    series["conferenceData"] = json!({"conferenceId": "old-room",
        "conferenceSolution": {"key": {"type": "hangoutsMeet"}}});
    series["attachments"] = json!([{"fileUrl": "https://drive.google.com/x"}]);
    put(&world, MAIN, "stand", series);
    let original = |day: &str| json!({"dateTime": format!("2027-01-{day}T09:00:00Z"), "timeZone": "Europe/Berlin"});
    let mut moved = hour("Stand-up", "2027-01-20T10:00:00Z");
    moved["recurringEventId"] = "stand".into();
    moved["originalStartTime"] = original("20");
    put(&world, MAIN, "stand_20270120T090000Z", moved);
    let cancelled = json!({"status": "cancelled", "recurringEventId": "stand",
        "originalStartTime": original("21")});
    put(&world, MAIN, "stand_20270121T090000Z", cancelled);
    refresh(&world, &mira).await;
    Some((world, mira))
}
const BEFORE: [&str; 8] = [
    "18 09:00", "19 09:00", "20 10:00", "22 09:00", "23 09:00", "24 09:00", "26 09:00", "27 09:00",
];

#[tokio::test(flavor = "multi_thread")]
async fn one_time_of_a_series_changes_alone() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    assert_eq!(days(&all, "Stand-up"), BEFORE);
    let times = of(&all, "Stand-up");
    let every = [Reach::One, Reach::Later, Reach::All];
    assert!(times.iter().all(|one| one.editable && one.reaches == every));
    // Google does it, and its answer gets lost.
    world.net.fail("PATCH ", Fault::AnswerLost);
    let later = change(
        times[3],
        Reach::One,
        draft("Stand-up", "2027-01-22T15:00:00Z"),
    );
    assert_eq!(sent(&world, &mira, &later).await, Written::Done);
    assert_eq!(world.net.count("PATCH "), 1);
    world.net.fail("DELETE ", Fault::AnswerLost);
    let away = gone(times[4], Reach::One);
    assert_eq!(sent(&world, &mira, &away).await, Written::Done);
    // One that was changed before goes too.
    let away = gone(times[2], Reach::One);
    assert_eq!(sent(&world, &mira, &away).await, Written::Done);
    let now = events(&world, &mira).await;
    let expected = [
        "18 09:00", "19 09:00", "22 15:00", "24 09:00", "26 09:00", "27 09:00",
    ];
    assert_eq!(days(&now, "Stand-up"), expected);
    assert_eq!(there(&world, "stand")["sequence"], Value::Null);
    // Liv has no Google Calendar, so her copy would be wrong without a mail.
    let marks = ["22", "23", "20"].map(|day| format!("stand_202701{day}T090000Z"));
    let expected: Vec<Mail> = marks[..2].iter().flat_map(|id| to(&[OUT], id)).collect();
    assert_eq!(mails(&world), expected);

    // The same page is still open, and that time isn't there any more.
    let old = world.command(&mira, &gone(times[4], Reach::One)).await;
    old.refused("conflict");
    let mut nowhere = gone(times[0], Reach::One);
    nowhere.at = Some(When::Time {
        at: starts(times[0]) + 1,
        zone: "Europe/Berlin".into(),
    });
    let nowhere = world.command(&mira, &nowhere).await;
    nowhere.refused("conflict");
    let mut unsaid = gone(times[0], Reach::One);
    unsaid.at = None;
    world.command(&mira, &unsaid).await.refused("invalid");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn all_later_times_change_together_and_nothing_gets_lost_in_between() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    // The 26th was moved on its own. It goes back to the others.
    let mut moved = hour("Stand-up", "2027-01-26T20:00:00Z");
    moved["recurringEventId"] = "stand".into();
    moved["originalStartTime"] =
        json!({"dateTime": "2027-01-26T09:00:00Z", "timeZone": "Europe/Berlin"});
    put(&world, MAIN, "stand_20270126T090000Z", moved);
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let from = of(&all, "Stand-up")[1].clone();
    assert_eq!(days(&all, "Stand-up")[1], "19 09:00");
    let mut wish = change(
        &from,
        Reach::Later,
        draft("Sit-down", "2027-01-19T11:30:00Z"),
    );
    wish.notify = true;
    // The new series doesn't get through at first, and then the answer about the old one is lost.
    world.net.fail(
        "POST www.googleapis.com/calendar/v3/calendars/mira",
        Fault::Lost,
    );
    world.net.fail("PATCH ", Fault::AnswerLost);
    let made: Write = world.command(&mira, &wish).await.read();
    for _ in 0..4 {
        world.drain().await;
        world.advance(5 * MINUTE);
    }
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
    let now = events(&world, &mira).await;
    assert_eq!(days(&now, "Stand-up"), ["18 09:00"]);
    // The two that didn't happen still don't, and there are as many as before.
    let expected = [
        "19 11:30", "20 11:30", "22 11:30", "23 11:30", "24 11:30", "26 11:30", "27 11:30",
    ];
    assert_eq!(days(&now, "Sit-down"), expected);

    let id = of(&now, "Sit-down")[0].event.clone();
    let new = there(&world, &id);
    assert_eq!(new["colorId"], "7");
    assert_eq!(
        new["attachments"][0]["fileUrl"],
        "https://drive.google.com/x"
    );
    // Nobody shares a meeting room with the old ones.
    assert_ne!(new["conferenceData"]["conferenceId"], "old-room");
    assert!(new["conferenceData"]["conferenceId"].is_string());
    let answers = new["attendees"].as_array().unwrap().iter();
    let answers: Vec<_> = answers.map(|guest| &guest["responseStatus"]).collect();
    assert_eq!(answers, ["accepted", "needsAction", "needsAction"]);
    let mails = mails(&world);
    let invited = mails.iter().filter(|mail| mail.event == id);
    assert_eq!(invited.count(), 2, "{mails:?}");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_that_somebody_else_changed_stays_whole() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    let from = of(&all, "Stand-up")[3].clone();
    let count = || world.net.google.lock().unwrap().events(MAIN);
    let before = count();
    let wish = change(&from, Reach::Later, draft("Mine", "2027-01-22T09:00:00Z"));
    // It changes after the new series is made.
    world.net.fail("PATCH ", Fault::Lost);
    let made: Write = world.command(&mira, &wish).await.read();
    world.drain().await;
    assert_eq!(count(), before + 1);
    let mut theirs = there(&world, "stand");
    theirs["summary"] = "Theirs".into();
    put(&world, MAIN, "stand", theirs);
    world.advance(5 * MINUTE);
    world.drain().await;
    let failed = written(&world, &mira, &made.id).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    assert_eq!(count(), before);
    let rule = there(&world, "stand")["recurrence"][0].clone();
    assert_eq!(rule, "RRULE:FREQ=DAILY;COUNT=10");
    // The page is still open, and by now the server knows better.
    let old = world.command(&mira, &wish).await;
    old.refused("conflict");
    world.server.close().await;
}

/// One time of the stand-up as somebody else changes it in Google Calendar.
fn theirs(day: &str, title: &str) -> (String, Value) {
    let mut one = hour(title, &format!("2027-01-{day}T09:00:00Z"));
    one["recurringEventId"] = "stand".into();
    one["originalStartTime"] = json!({"dateTime": format!("2027-01-{day}T09:00:00Z"),
        "timeZone": "Europe/Berlin"});
    (format!("stand_202701{day}T090000Z"), one)
}

/// The next tries, up to the last one.
async fn tried(world: &World, person: &Person, made: &Write) -> Written {
    for _ in 0..4 {
        world.advance(5 * MINUTE);
        world.drain().await;
    }
    written(world, person, &made.id).await
}

#[tokio::test(flavor = "multi_thread")]
async fn one_time_that_somebody_else_changed_meanwhile_stays_theirs() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    let all = of(&all, "Stand-up");
    // They change it alone, so the series is still the same.
    let mine = change(all[3], Reach::One, draft("Mine", "2027-01-22T15:00:00Z"));
    let away = gone(all[4], Reach::One);
    let mine: Write = world.command(&mira, &mine).await.read();
    let away: Write = world.command(&mira, &away).await.read();
    let marks = ["22", "23"].map(|day| {
        let (id, one) = theirs(day, "Theirs");
        put(&world, MAIN, &id, one);
        id
    });
    for made in [&mine, &away] {
        let failed = tried(&world, &mira, made).await;
        assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    }
    for id in &marks {
        assert_eq!(there(&world, id)["summary"], "Theirs");
    }
    assert_eq!(world.net.count("DELETE "), 0);

    // Ours arrived first, and nobody heard of it. Theirs came after it and stays.
    let mine = change(all[5], Reach::One, draft("Mine", "2027-01-24T15:00:00Z"));
    world.net.fail("PATCH ", Fault::AnswerLost);
    let mine: Write = world.command(&mira, &mine).await.read();
    world.drain().await;
    let id = "stand_20270124T090000Z";
    let mut after = there(&world, id);
    assert_eq!(after["summary"], "Mine");
    after["summary"] = "After".into();
    put(&world, MAIN, id, after);
    assert_eq!(tried(&world, &mira, &mine).await, Written::Done);
    assert_eq!(there(&world, id)["summary"], "After");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_that_somebody_else_moved_in_the_same_way_keeps_all_its_times() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let mut weekly = hour("Weekly", "2027-01-18T09:00:00Z");
    weekly["recurrence"] = json!(["RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3"]);
    let wednesday = "week_20270120T100000Z";
    // Before ours arrives, and after it did without an answer.
    for lost in [false, true] {
        put(&world, MAIN, "week", weekly.clone());
        refresh(&world, &mira).await;
        let all = events(&world, &mira).await;
        let monday = of(&all, "Weekly")[0];
        let wish = change(monday, Reach::All, draft("Round", "2027-01-18T10:00:00Z"));
        let made: Write = world.command(&mira, &wish).await.read();
        if lost {
            world.net.fail("PATCH ", Fault::AnswerLost);
            world.drain().await;
            assert_eq!(there(&world, "week")["summary"], "Round");
        }
        // They want the same, and Wednesdays too. One of those is longer.
        let mut other = there(&world, "week");
        for (name, text) in [
            ("summary", "Round"),
            ("description", "Bring notes"),
            ("location", "Room 1"),
        ] {
            other[name] = text.into();
        }
        for (end, time) in [("start", "10"), ("end", "11")] {
            let time = format!("2027-01-18T{time}:00:00Z");
            other[end] = json!({"dateTime": time, "timeZone": "Europe/Berlin"});
        }
        other["recurrence"] = json!(["RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=6"]);
        put(&world, MAIN, "week", other);
        let mut longer = hour("Round", "2027-01-20T10:00:00Z");
        longer["end"]["dateTime"] = "2027-01-20T13:00:00Z".into();
        longer["recurringEventId"] = "week".into();
        longer["originalStartTime"] = longer["start"].clone();
        put(&world, MAIN, wednesday, longer);

        let failed = tried(&world, &mira, &made).await;
        assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
        let end = there(&world, wednesday)["end"]["dateTime"].clone();
        assert_eq!(end, "2027-01-20T13:00:00Z");
        let rule = there(&world, "week")["recurrence"][0].clone();
        assert_eq!(rule, "RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=6");
        assert_eq!(world.net.count("DELETE "), 0);
        world.net.google.lock().unwrap().remove(MAIN, wednesday);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_second_half_of_a_series_stays_if_nobody_knows_about_the_first() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    let from = of(&all, "Stand-up")[3].clone();
    let titles = || world.net.google.lock().unwrap().titles(MAIN);
    let has = |title: &str| titles().iter().any(|own| own == title);
    // It is cut, nobody hears of it, and then somebody deletes what was before.
    let wish = change(&from, Reach::Later, draft("New", "2027-01-22T09:30:00Z"));
    world.net.fail("PATCH ", Fault::AnswerLost);
    let made: Write = world.command(&mira, &wish).await.read();
    world.drain().await;
    assert!(has("New"));
    let old = there(&world, "stand");
    world.net.google.lock().unwrap().remove(MAIN, "stand");
    let failed = tried(&world, &mira, &made).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    assert!(has("New"));

    // It isn't cut, and both are changed by others before the next try.
    let mut whole = old;
    whole["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=10", "EXDATE:20270125T090000Z"]);
    put(&world, MAIN, "stand", whole.clone());
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let day = at("2027-01-22T09:00:00Z");
    let from = of(&all, "Stand-up")
        .into_iter()
        .find(|event| starts(event) == day);
    let wish = change(
        from.unwrap(),
        Reach::Later,
        draft("Next", "2027-01-22T09:30:00Z"),
    );
    world.net.fail("PATCH ", Fault::Lost);
    let made: Write = world.command(&mira, &wish).await.read();
    world.drain().await;
    let id = {
        let google = world.net.google.lock().unwrap();
        google.find(MAIN, "Next").unwrap()
    };
    let mut kept = there(&world, &id);
    kept["summary"] = "Kept".into();
    put(&world, MAIN, &id, kept);
    whole["summary"] = "Theirs".into();
    put(&world, MAIN, "stand", whole);
    let failed = tried(&world, &mira, &made).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    assert!(has("Kept") && has("Theirs"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_takes_no_time_with_it_that_somebody_else_changed_meanwhile() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    let from = of(&all, "Stand-up")[3].clone();
    let made: Write = world
        .command(&mira, &gone(&from, Reach::Later))
        .await
        .read();
    let (id, one) = theirs("24", "Theirs");
    put(&world, MAIN, &id, one);
    let failed = tried(&world, &mira, &made).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    assert_eq!(there(&world, &id)["summary"], "Theirs");
    let rule = there(&world, "stand")["recurrence"][0].clone();
    assert_eq!(rule, "RRULE:FREQ=DAILY;COUNT=10");
    assert_eq!(world.net.count("DELETE "), 0);

    // It is changed right between the cut and what has to go with it.
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let from = of(&all, "Stand-up")[3].clone();
    let made: Write = world
        .command(&mira, &gone(&from, Reach::Later))
        .await
        .read();
    world.net.fail("PATCH ", Fault::AnswerLost);
    world.drain().await;
    let (id, one) = theirs("24", "Later still");
    put(&world, MAIN, &id, one);
    let failed = tried(&world, &mira, &made).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    assert_eq!(there(&world, &id)["summary"], "Later still");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_series_moves_with_its_exceptions() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    // Somebody opens the fourth one and moves all of them.
    let one = of(&all, "Stand-up")[3];
    let words = change(one, Reach::All, draft("Round", "2027-01-22T09:00:00Z"));
    assert_eq!(sent(&world, &mira, &words).await, Written::Done);
    let now = events(&world, &mira).await;
    // Only its words changed, so the one that was moved stays where it is.
    assert_eq!(days(&now, "Stand-up"), ["20 10:00"]);
    let times = [&BEFORE[..2], &BEFORE[3..]].concat();
    assert_eq!(days(&now, "Round"), times);

    let one = of(&now, "Round")[2];
    let later = change(one, Reach::All, draft("Round", "2027-01-23T07:15:00Z"));
    assert_eq!(sent(&world, &mira, &later).await, Written::Done);
    refresh(&world, &mira).await;
    let now = events(&world, &mira).await;
    // From the next day on. The two that don't happen moved along.
    let expected = [
        "19 07:15", "20 07:15", "21 07:15", "23 07:15", "24 07:15", "25 07:15", "27 07:15",
        "28 07:15",
    ];
    assert_eq!(days(&now, "Round"), expected);
    assert_eq!(days(&now, "Stand-up"), [""; 0]);
    let whole = |start: &str| Draft {
        start: When::Day { date: start.into() },
        end: When::Day {
            date: "2027-01-31".into(),
        },
        ..draft("Round", "2027-01-23T07:15:00Z")
    };
    let one = of(&now, "Round")[2];
    let days = change(one, Reach::All, whole("2027-01-30"));
    world.command(&mira, &days).await.refused("invalid");
    world.server.close().await;
}

/// Clocks go back in Berlin on 31 October 2027, so 2:30 comes twice. This one begins in the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_series_keeps_its_first_moment_in_the_hour_that_comes_twice() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let first = "2027-10-31T02:30:00+01:00";
    let mut series = hour("Night shift", first);
    series["recurrence"] = json!(["RRULE:FREQ=WEEKLY;COUNT=3"]);
    put(&world, MAIN, "night", series);
    refresh(&world, &mira).await;
    let autumn = async || {
        let range = Events {
            from: at("2027-10-25T00:00:00Z"),
            to: at("2027-11-20T00:00:00Z"),
        };
        let list: EventList = world.query(&mira, &range).await.read();
        list.events
    };
    let expected = [
        first,
        "2027-11-07T02:30:00+01:00",
        "2027-11-14T02:30:00+01:00",
    ]
    .map(at);
    let all = autumn().await;
    assert!(of(&all, "Night shift").into_iter().map(starts).eq(expected));

    // Somebody makes all of them longer, from a later week.
    let week = of(&all, "Night shift")[1];
    let mut longer = draft("Night shift", "2027-11-07T02:30:00+01:00");
    if let When::Time { at, .. } = &mut longer.end {
        *at += HOUR;
    }
    let wish = change(week, Reach::All, longer);
    assert_eq!(sent(&world, &mira, &wish).await, Written::Done);
    let start = there(&world, "night")["start"]["dateTime"].clone();
    assert_eq!(at(start.as_str().unwrap()), at(first));
    refresh(&world, &mira).await;
    let now = autumn().await;
    let now = of(&now, "Night shift");
    assert!(now.iter().copied().map(starts).eq(expected));
    let ends = now.iter().map(|event| match event.end {
        When::Time { at, .. } => at,
        When::Day { .. } => panic!("a whole day"),
    });
    assert!(ends.eq(expected.map(|at| at + 2 * HOUR)));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn later_times_and_whole_series_are_deleted() {
    let Some((world, mira)) = standup(Access::Write).await else {
        return;
    };
    let all = events(&world, &mira).await;
    let mut end = gone(of(&all, "Stand-up")[4], Reach::Later);
    end.notify = true;
    assert_eq!(sent(&world, &mira, &end).await, Written::Done);
    let now = events(&world, &mira).await;
    assert_eq!(days(&now, "Stand-up"), BEFORE[..4]);
    assert_eq!(mails(&world), to(&[THEO, OUT], "stand"));
    // From the first one on is all of it, also from one that was changed.
    let first = gone(of(&now, "Stand-up")[2], Reach::All);
    assert_eq!(sent(&world, &mira, &first).await, Written::Done);
    let now = events(&world, &mira).await;
    assert_eq!(titles(&now), ["Planning", "Team lunch"]);
    assert_eq!(
        world
            .count("calendar_events WHERE series_id IS NOT NULL")
            .await,
        0
    );
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_answers_for_one_time_or_for_all() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let mut series = invitation();
    series["recurrence"] = json!(["RRULE:FREQ=WEEKLY;COUNT=2"]);
    put(&world, MAIN, "dinner", series);
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let one = of(&all, "Dinner")[1].clone();
    let answer = |event: &Event, reach, answer| Respond {
        calendar: event.calendar.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: event.series_version.clone(),
        reach,
        at: Some(event.start.clone()),
        answer,
        note: String::new(),
        notify: false,
    };
    let no = answer(&one, Reach::One, Answer::Declined);
    assert_eq!(sent(&world, &mira, &no).await, Written::Done);
    let own = |events: &[Event]| -> Vec<Answer> {
        let all = of(events, "Dinner");
        let own = all.iter().flat_map(|event| &event.guests);
        own.filter(|guest| guest.own)
            .map(|guest| guest.answer)
            .collect()
    };
    let now = events(&world, &mira).await;
    assert_eq!(own(&now), [Answer::NeedsAction, Answer::Declined]);
    // From the one that was changed, for the whole series.
    let yes = answer(of(&now, "Dinner")[1], Reach::All, Answer::Accepted);
    assert_eq!(sent(&world, &mira, &yes).await, Written::Done);
    let own = there(&world, "dinner")["attendees"][2].clone();
    assert_eq!(own["responseStatus"], "accepted");
    // That changed the series, so whoever still has the old page looks again first.
    let later = |events: &[Event]| answer(of(events, "Dinner")[0], Reach::Later, Answer::Accepted);
    world.command(&mira, &later(&now)).await.refused("conflict");
    let now = events(&world, &mira).await;
    world.command(&mira, &later(&now)).await.refused("invalid");
    // A guest changes nothing else.
    let foreign = gone(of(&now, "Dinner")[0], Reach::All);
    world.command(&mira, &foreign).await.refused("denied");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_who_may_change_a_series_cannot_cut_it() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let mut series = invitation();
    series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=4"]);
    series["guestsCanModify"] = true.into();
    put(&world, MAIN, "dinner", series);
    let mut odd = hour("Odd", "2027-01-18T12:00:00Z");
    odd["recurrence"] = json!(["RRULE:FREQ=DAILY;BYHOUR=13,15"]);
    put(&world, MAIN, "odd01", odd);
    refresh(&world, &mira).await;
    let all = events(&world, &mira).await;
    let one = of(&all, "Dinner")[1];
    assert_eq!(one.reaches, [Reach::One, Reach::All]);
    let cut = world.command(&mira, &gone(one, Reach::Later)).await;
    cut.refused("invalid");
    // Nobody guesses what a rule means that Aulora doesn't know.
    let odd = of(&all, "Odd")[0];
    let cut = change(odd, Reach::All, draft("Odd", "2027-01-18T13:00:00Z"));
    world.command(&mira, &cut).await.refused("invalid");
    let words = change(odd, Reach::All, draft("Even", "2027-01-18T12:00:00Z"));
    assert_eq!(sent(&world, &mira, &words).await, Written::Done);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_only_says_when_somebody_is_busy_shows_that() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    put(&world, BOSS, "one01", hour("Board", "2027-01-20T09:00:00Z"));
    put(
        &world,
        BOSS,
        "two01",
        hour("Secret", "2027-01-20T10:00:00Z"),
    );
    let mut lunch = hour("Lunch", "2027-01-18T12:00:00Z");
    lunch["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
    put(&world, BOSS, "lunch", lunch);
    refresh(&world, &mira).await;
    let boss = calendar(&world, &mira, "Boss").await;
    assert!(boss.selected && !boss.needs_access && boss.synced_at.is_some());
    let all = events(&world, &mira).await;
    let busy: Vec<_> = all.iter().filter(|event| event.busy).collect();
    // The two that touch are one, and nobody learns that they were two.
    let times: Vec<_> = busy.iter().map(|event| starts(event)).collect();
    let expected = ["18T12", "20T09", "25T12"].map(|hour| at(&format!("2027-01-{hour}:00:00Z")));
    assert_eq!(times, expected);
    let When::Time { at: end, .. } = busy[1].end else {
        panic!("a whole day");
    };
    assert_eq!(end - times[1], 2 * HOUR);
    for event in &busy {
        assert_eq!((&event.calendar, &event.title), (&boss.id, &None));
        assert!(!event.editable && !event.invited && event.guests.is_empty());
    }
    let text = serde_json::to_string(&all).unwrap();
    assert!(!text.contains("Secret") && !text.contains("Board"));
    let change = change(busy[0], Reach::One, draft("Mine", "2027-01-20T09:00:00Z"));
    world.command(&mira, &change).await.refused("denied");

    // Nobody says when it changes, so it is asked again.
    {
        let mut google = world.net.google.lock().unwrap();
        google.remove(BOSS, "one01");
        google.remove(BOSS, "two01");
    }
    world.advance(31 * MINUTE);
    world.drain().await;
    let busy = async || {
        let all = events(&world, &mira).await;
        all.into_iter().filter(|event| event.busy).count()
    };
    assert_eq!(busy().await, 2);
    // The answer says where its knowledge ends.
    let far = Events {
        from: at("2027-06-01T00:00:00Z"),
        to: at("2027-08-01T00:00:00Z"),
    };
    let list: EventList = world.query(&mira, &far).await.read();
    let until = list.busy_until.unwrap();
    assert!(far.from < until && until < far.to, "{until}");

    // Shared in full now: its events are read, and nothing is there twice.
    let full = json!({"summary": "Boss", "timeZone": "Europe/Berlin", "accessRole": "reader",
        "selected": true});
    let shares = |entry: Value| {
        let mut google = world.net.google.lock().unwrap();
        google.share(BOSS, entry);
    };
    shares(full.clone());
    world.advance(2 * HOUR);
    world.drain().await;
    assert_eq!(busy().await, 0);
    let all = events(&world, &mira).await;
    assert_eq!(days(&all, "Lunch"), ["18 12:00", "25 12:00"]);
    let mut less = full;
    less["accessRole"] = "freeBusyReader".into();
    shares(less);
    world.advance(2 * HOUR);
    world.drain().await;
    assert_eq!(busy().await, 2);
    assert!(of(&events(&world, &mira).await, "Lunch").is_empty());
    let team = calendar(&world, &mira, "Team").await;
    let kept = format!("calendar_events WHERE calendar_id <> '{}'", team.id);
    assert_eq!(world.count(&kept).await, 1);
    world.server.close().await;
}

/// What is shared can change between any two questions to Google, and nobody may see an empty
/// calendar until somebody turns it on again.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_access_is_read_at_once_whichever_question_comes_first() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let mut lunch = hour("Lunch", "2027-01-18T12:00:00Z");
    lunch["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
    put(&world, BOSS, "lunch", lunch);
    refresh(&world, &mira).await;
    let share = |role: &str| {
        let entry = json!({"summary": "Boss", "timeZone": "Europe/Berlin", "accessRole": role,
            "selected": true});
        world.net.google.lock().unwrap().share(BOSS, entry);
    };
    // Only the list is due, and no calendar is before tomorrow.
    let list = async || {
        let later = world.server.now() + DAY;
        let wait = format!("UPDATE calendars SET due_at = {later}");
        world.sql(&wait).await;
        world.sql("UPDATE calendar_lists SET due_at = 0").await;
        world.advance(2 * MINUTE);
        world.drain().await;
    };
    // How many busy times and events there are.
    let seen = async || {
        let all = events(&world, &mira).await;
        let busy = all.iter().filter(|event| event.busy).count();
        (busy, of(&all, "Lunch").len())
    };
    let is_on = async || calendar(&world, &mira, "Boss").await.selected;
    assert_eq!(seen().await, (2, 0));

    // The list alone brings the change, in both directions.
    share("reader");
    list().await;
    assert_eq!(seen().await, (0, 2));
    share("freeBusyReader");
    list().await;
    assert_eq!((seen().await, is_on().await), ((2, 0), true));

    // The events are asked for first. Less is refused, and more is only noticed by the list.
    share("reader");
    refresh(&world, &mira).await;
    assert_eq!(seen().await, (2, 0));
    list().await;
    assert_eq!(seen().await, (0, 2));
    share("freeBusyReader");
    refresh(&world, &mira).await;
    assert_eq!((seen().await, is_on().await), ((2, 0), true));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_google_refuses_is_turned_off_and_not_asked_for_ever() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let asked = || world.net.count("calendars/team");
    let before = asked();
    let gone = json!({"error": {"code": 404, "errors": [{"reason": "notFound"}]}});
    world
        .net
        .fail("calendars/team", Fault::Instead(Reply::new(404, gone)));
    refresh(&world, &mira).await;
    // The list still has it in the same way, so there is nothing to wait for.
    let team = calendar(&world, &mira, "Team").await;
    assert!(!team.selected);
    assert_eq!(titles(&events(&world, &mira).await), ["Planning"]);
    assert_eq!(asked(), before + 1);
    // Whoever turns it on again gets it.
    let select = Select {
        calendar: team.id,
        selected: true,
    };
    world.command(&mira, &select).await.ok();
    world.drain().await;
    world.advance(2 * HOUR);
    world.drain().await;
    let now = events(&world, &mira).await;
    assert_eq!(titles(&now), ["Planning", "Team lunch"]);
    assert!(calendar(&world, &mira, "Team").await.selected);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_from_before_asks_for_the_new_permission() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let scope = "https://www.googleapis.com/auth/calendar.events.freebusy";
    let take = format!("UPDATE connections SET scopes = array_remove(scopes, '{scope}')");
    world.sql(&take).await;
    put(&world, BOSS, "one01", hour("Board", "2027-01-20T09:00:00Z"));
    world.advance(2 * HOUR);
    world.drain().await;
    let boss = calendar(&world, &mira, "Boss").await;
    assert!(boss.needs_access && !boss.selected);
    assert_eq!(world.count("calendar_busy").await, 0);
    let select = Select {
        calendar: boss.id,
        selected: true,
    };
    let refused = world.command(&mira, &select).await;
    refused.refused("invalid");
    assert!(refused.body["message"].as_str().unwrap().contains("again"));
    world
        .connect(&mira, Service::GoogleCalendar, Access::Read, "g-mira")
        .await;
    world.drain().await;
    world.command(&mira, &select).await.ok();
    world.drain().await;
    let all = events(&world, &mira).await;
    assert_eq!(all.iter().filter(|event| event.busy).count(), 1);
    // Turned off, it is forgotten.
    let off = Select {
        selected: false,
        ..select
    };
    world.command(&mira, &off).await.ok();
    assert_eq!(world.count("calendar_busy").await, 0);
    world.server.close().await;
}
