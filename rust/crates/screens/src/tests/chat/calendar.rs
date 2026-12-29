//! The calendar on the phone: its days, one event, the form for one, and the reminders that the
//! system shows. The clock of these tests begins on Friday, 15 January 2027, at 08:00 UTC.

use aulora_client_notices::{Notice, Place};

use super::{meetings::meeting, *};
use crate::{
    alerts::{Alert, Allowed},
    paper::Paper,
    services::{Act, Pane as Of, Text},
};

const LIST: &str = "/v2/query/connections.list";
const CALENDARS: &str = "/v2/query/calendar.list";
const EVENTS: &str = "/v2/query/calendar.events";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const FORM: Paper = Paper::Services(Text::Event);
const REPLY: Paper = Paper::Services(Text::Reply);

fn connection(state: &str, access: &str) -> Value {
    let is_active = state == "active";
    json!([{
        "service": "googleCalendar", "state": state, "id": is_active.then_some("c1"),
        "account": is_active.then(|| json!({"id": "7", "name": "mira@example.org"})),
        "access": is_active.then_some(access), "lost": null,
        "connectedAt": is_active.then_some(NOW.unix), "restingUntil": null,
    }])
}

fn work() -> Value {
    json!([{
        "id": "work", "name": "Work", "color": "#336699", "timeZone": "Etc/UTC", "primary": true,
        "role": "owner", "selected": true, "syncedAt": NOW.unix,
    }])
}

fn event(name: &str, start: &Value, end: &Value) -> Value {
    json!({
        "calendar": "work", "event": name, "series": null, "title": name, "description": null,
        "location": null, "start": start, "end": end, "tentative": false, "url": null,
        "guests": [], "editable": true, "version": "v1", "meeting": null, "incomplete": false,
    })
}

/// Half an hour, at nine.
fn standup() -> Value {
    standup_at(NOW.unix + HOUR)
}

fn standup_at(start: i64) -> Value {
    let at = |at: i64| json!({"at": at, "zone": "Etc/UTC"});
    let mut own = event("Standup", &at(start), &at(start + 30 * MINUTE));
    own["location"] = json!("Room 4");
    own["description"] = json!("Join at https://meet.example.org/standup.");
    let guest = |name: &str, own: bool| {
        json!({"email": format!("{name}@example.org"), "name": null, "answer": "accepted",
            "own": own, "organizer": own})
    };
    own["guests"] = json!([guest("mira", true), guest("theo", false)]);
    own
}

fn trip() -> Value {
    let day = |date: &str| json!({"date": date});
    event("Trip", &day("2027-01-16"), &day("2027-01-18"))
}

fn events(all: &[Value]) -> Value {
    json!({"events": all, "more": false, "since": null})
}

impl Phone {
    /// The sections are there, and nobody has said yet whether the calendar is connected.
    fn with_calendar(mut self) -> Self {
        let mut access = access(&[], false);
        access["me"]["sections"] = json!([["meetings", "available"], ["calendar", "available"]]);
        self.tell("workspace", "access", access);
        self
    }

    fn links(&mut self, state: &str, access: &str) {
        self.act(&Action::Services(self.account, Act::Open(Of::Connections)));
        assert!(self.answer(LIST, connection(state, access)));
        self.act(&Action::Back);
    }

    fn scheduled(self, access: &str) -> Self {
        self.with_events(access, &[standup(), trip()])
    }

    fn with_events(self, access: &str, all: &[Value]) -> Self {
        let mut this = self.with_calendar();
        this.links("active", access);
        // After another start the phone can still have them.
        this.answer(CALENDARS, work());
        this.answer(EVENTS, events(all));
        this
    }

    /// Notices are allowed, and the server has said what the person chose.
    fn reminding(self) -> Self {
        self.reminding_after(None)
    }

    fn reminding_after(mut self, kept: Option<&str>) -> Self {
        // What the system is told is a time of day.
        self.has_clock = true;
        self.client.use_notices(kept, 0);
        self.call(|client, now| client.allowed(Allowed::Yes, now));
        let chosen = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
            "noConnections": false, "channels": [], "next": null});
        assert!(self.answer("/v2/query/notifications.preferences", chosen));
        let status = json!({"choice": "automatic",
            "presence": {"user": "mira", "status": "online", "text": null, "version": 1}});
        assert!(self.answer("/v2/query/people.status", status));
        self
    }

    fn given(&mut self) -> Vec<(i64, Notice)> {
        let alerts = self.client.alerts().into_iter();
        let given = alerts.filter_map(|alert| match alert {
            Alert::Later(at, notice) => Some((at, *notice)),
            _ => None,
        });
        given.collect()
    }

    fn taken(&mut self) -> Vec<String> {
        let alerts = self.client.alerts().into_iter();
        let taken = alerts.filter_map(|alert| match alert {
            Alert::TakeBack(id) => Some(id),
            _ => None,
        });
        taken.collect()
    }
}

#[test]
fn events_and_meetings_stand_below_their_days() {
    let mut phone = Phone::new().scheduled("write");
    let meetings = [meeting("roadmap", NOW.unix + 2 * HOUR)];
    phone.hear(snapshot(
        "meetings",
        json!({"meetings": meetings, "own": [], "waiting": []}),
    ));
    phone.press("Calendar");
    // The next 30 days are more than what the phone reads for reminders.
    assert!(phone.answer(EVENTS, events(&[standup(), trip()])));
    assert_eq!(phone.title(), "15 January to 13 February 2027");
    assert_eq!(
        titles(&mut phone.client),
        [
            "Show",
            "Earlier",
            "Today",
            "Standup",
            "roadmap",
            "Tomorrow",
            "Trip",
            "Sunday, 17 January",
            "Trip",
            "More",
            "Later",
            "Go to a day",
            "Calendars and reminders",
        ]
    );
    let row = phone.row("Standup");
    assert_eq!(row.detail, "09:00 to 09:30 · Room 4 · Work");
    assert_eq!(row.color.as_deref(), Some("#336699"));
    assert_eq!(phone.row("Trip").detail, "All day · Work");
    let detail = phone.row("roadmap").detail;
    assert!(detail.starts_with("10:00 to 10:30 · Meeting"), "{detail}");
    phone.press("roadmap");
    assert_eq!(phone.title(), "roadmap");
    phone.act(&Action::Back);

    phone.press("Show");
    phone.press("Month");
    assert_eq!(phone.title(), "January 2027");
    phone.press("Go to a day");
    phone.press("February 2027");
    phone.press("Monday, 1 February");
    assert_eq!(phone.title(), "February 2027");
    assert!(phone.answer(EVENTS, events(&[])));
    assert_eq!(
        status(&mut phone.client),
        "Nothing is planned in these days."
    );
    phone.press("Back to today");
    assert_eq!(phone.title(), "January 2027");
    // Only one step back leads out of it, whatever someone looked at.
    phone.act(&Action::Back);
    assert!(titles(&mut phone.client).contains(&"Calendar".to_owned()));
}

#[test]
fn the_calendar_says_how_to_connect_one() {
    let mut phone = Phone::new().with_calendar();
    phone.links("notConnected", "read");
    phone.press("Calendar");
    let rows = view(&mut phone.client).rows;
    assert!(
        rows.iter()
            .any(|row| row.detail.contains("Nobody else sees"))
    );
    assert_eq!(phone.labels(), ["Connect Google Calendar"]);
    phone.press("Connect Google Calendar");
    assert_eq!(phone.title(), "Connect Google Calendar?");
    assert!(phone.left("connections.connect").is_empty());
}

#[test]
fn an_event_changes_only_where_someone_may_change_it() {
    let mut phone = Phone::new().scheduled("read");
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[standup()]));
    // Whoever can only read is asked first whether Aulora may do more.
    assert_eq!(phone.labels(), ["Refresh"]);
    phone.press("Standup");
    assert_eq!(phone.labels(), ["Allow changes"]);
    assert!(!titles(&mut phone.client).contains(&"Change".to_owned()));

    let mut phone = Phone::new().scheduled("write");
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[standup()]));
    assert_eq!(phone.labels(), ["New event", "Refresh"]);
    phone.press("Standup");
    assert_eq!(phone.row("Today, 09:00 to 09:30").detail, "30 min");
    assert_eq!(phone.row("theo@example.org").detail, "Coming");
    phone.press("Change");
    assert_eq!(phone.title(), "Change the event");
    phone.put(&FORM, 0, "Standup, later");
    phone.press("Starts at");
    phone.press("10:00");
    phone.press("10:15");
    assert_eq!(phone.row("Ends at").detail, "10:45");
    // Nobody gets a mail before somebody says so.
    assert_eq!(phone.row("Let Google mail the guests").check, Some(false));
    phone.button(&FORM, "Save");
    let args = phone.args("calendar.update");
    assert_eq!(
        (&args["event"], &args["version"]),
        (&json!("Standup"), &json!("v1"))
    );
    assert_eq!(args["notify"], json!(false));
    assert_eq!(args["draft"]["title"], "Standup, later");
    assert_eq!(args["draft"]["location"], "Room 4");
    let start = NOW.unix + 2 * HOUR + 15 * MINUTE;
    assert_eq!(args["draft"]["start"]["at"], start);
    assert_eq!(args["draft"]["end"]["at"], start + 30 * MINUTE);

    // Nobody may think that Google has it already.
    let words = "Changing “Standup, later”";
    assert_eq!(phone.title(), "Standup");
    assert_eq!(phone.row(words).detail, "Not sent yet");
    phone.act(&Action::Back);
    phone.finish("calendar.update", json!({"id": "w1", "event": "Standup"}));
    assert_eq!(phone.row(words).detail, "On its way");
    let refused = json!({"state": "failed", "message": "Someone else changed it."});
    assert!(phone.answer("/v2/query/calendar.write", refused));
    assert_eq!(phone.row(words).detail, "Someone else changed it.");
    // Nobody else has the words, so they can be taken somewhere else first.
    phone.client.hints();
    phone.press("Copy what you wrote");
    let copied = "Standup, later\nToday, 10:15 to 10:45\nRoom 4\nJoin at \
        https://meet.example.org/standup.";
    assert_eq!(phone.client.hints(), [Hint::Copy(copied.into())]);
    phone.press("Discard");
    assert!(!titles(&mut phone.client).contains(&words.to_owned()));
}

#[test]
fn an_event_is_deleted_only_after_a_question() {
    let mut phone = Phone::new().scheduled("write");
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[standup(), trip()]));
    phone.press("Standup");
    phone.press("Delete");
    assert_eq!(phone.title(), "Delete “Standup”?");
    assert!(phone.left("calendar.delete").is_empty());
    // Google writes to its guests only if someone wants that.
    phone.press("Delete without a mail");
    let args = phone.args("calendar.delete");
    assert_eq!(
        (&args["event"], &args["notify"]),
        (&json!("Standup"), &json!(false))
    );
    assert_eq!(phone.title(), "15 January to 13 February 2027");
    assert_eq!(phone.row("Deleting “Standup”").detail, "Not sent yet");
}

/// The stand-up as one of a series, which someone may change.
fn series() -> Value {
    let mut own = standup();
    own["series"] = json!("Standup");
    own["reaches"] = json!(["one", "later", "all"]);
    own
}

#[test]
fn a_change_of_a_series_says_which_times_it_is_for() {
    let mut phone = Phone::new().with_events("write", &[series()]);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[series()]));
    phone.press("Standup");
    phone.press("Change");
    assert_eq!(phone.row("Only this one").check, Some(true));
    phone.press("This and all later ones");
    let rows = view(&mut phone.client).rows;
    let said = |words: &str| rows.iter().any(|row| row.detail.contains(words));
    assert!(said("go back to the series") && said("asks the guests again"));
    phone.put(&FORM, 0, "Sit-down");
    phone.press("Let Google mail the guests");
    phone.button(&FORM, "Save");
    let args = phone.args("calendar.update");
    assert_eq!(
        (&args["reach"], &args["notify"]),
        (&json!("later"), &json!(true))
    );
    let start = json!({"at": NOW.unix + HOUR, "zone": "Etc/UTC"});
    assert_eq!(args["at"], start);
    // One change leaves after the other, so the next one waits until the server has this.
    phone.finish("calendar.update", json!({"id": "w1", "event": "Standup"}));

    phone.press("Delete");
    phone.press("All of them");
    phone.press("Delete without a mail");
    let args = phone.args("calendar.delete");
    assert_eq!((&args["reach"], &args["at"]), (&json!("all"), &start));
}

#[test]
fn someone_answers_an_invitation_with_a_note() {
    let dinner = || {
        let mut own = standup();
        own["editable"] = json!(false);
        own["invited"] = json!(true);
        own["guests"] = json!([
            {"email": "theo@example.org", "name": "Theo", "answer": "accepted", "own": false,
                "organizer": true, "note": "I cook"},
            {"email": "mira@example.org", "name": null, "answer": "needsAction", "own": true,
                "organizer": false},
        ]);
        own
    };
    let mut phone = Phone::new().with_events("read", &[dinner()]);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[dinner()]));
    phone.press("Standup");
    assert_eq!(phone.row("Theo").detail, "Coming, organizer. “I cook”");
    assert_eq!(phone.labels(), ["Allow changes"]);
    assert!(!titles(&mut phone.client).contains(&"Maybe".to_owned()));

    let mut phone = Phone::new().with_events("write", &[dinner()]);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[dinner()]));
    phone.press("Standup");
    phone.press("Maybe");
    assert_eq!(phone.title(), "Do you come?");
    phone.press("Yes");
    phone.put(&REPLY, 0, &"x".repeat(1001));
    let labels = phone.sheet(&REPLY).buttons.into_iter();
    assert_eq!(labels.map(|one| one.label).collect::<Vec<_>>(), ["Discard"]);
    phone.put(&REPLY, 0, "I bring bread");
    // Whoever leaves the page finds the note again, also after the app has ended.
    phone.act(&Action::Back);
    phone.is_left();
    let mut phone = phone.again().with_events("write", &[dinner()]);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[dinner()]));
    phone.press("Standup");
    phone.press("Yes");
    let fill = phone.sheet(&REPLY).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "I bring bread");
    assert_eq!(
        phone.row("Let Google mail the organizer").check,
        Some(false)
    );
    phone.button(&REPLY, "Send the answer");
    let args = phone.args("calendar.respond");
    assert_eq!(args["answer"], "accepted");
    assert_eq!(args["note"], "I bring bread");
    assert_eq!(
        (&args["notify"], &args["at"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(phone.title(), "Standup");
    assert_eq!(phone.row("Answering “Standup”").detail, "Not sent yet");
    // The note is on its way, so it isn't there a second time.
    phone.press("Maybe");
    let fill = phone.sheet(&REPLY).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "");
}

#[test]
fn a_calendar_that_only_says_when_somebody_is_busy_says_so() {
    let mut busy = standup();
    busy["title"] = Value::Null;
    busy["busy"] = json!(true);
    busy["editable"] = json!(false);
    busy["guests"] = json!([]);
    let mut phone = Phone::new().with_events("write", &[busy.clone()]);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&[busy]));
    phone.press("Work: busy");
    let rows = view(&mut phone.client).rows;
    let why = "This calendar only shares when somebody is busy.";
    assert!(rows.iter().any(|row| row.detail == why));
    assert!(!titles(&mut phone.client).contains(&"Change".to_owned()));
}

#[test]
fn a_new_event_survives_the_end_of_the_app() {
    let mut phone = Phone::new().scheduled("write");
    phone.press("Calendar");
    // Whoever only looks at the form leaves nothing behind.
    phone.press("New event");
    assert_eq!(phone.row("Starts at").detail, "08:30");
    phone.act(&Action::Back);
    assert_eq!(phone.labels(), ["New event", "Refresh"]);
    phone.press("New event");
    phone.put(&FORM, 0, "Dentist");
    phone.press("Whole days");
    phone.is_left();

    let mut phone = phone.again().scheduled("write");
    phone.press("Calendar");
    phone.press("Go on with your event");
    let fill = phone.sheet(&FORM).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "Dentist");
    assert_eq!(phone.row("Whole days").check, Some(true));
    assert!(!titles(&mut phone.client).contains(&"Starts at".to_owned()));
    phone.button(&FORM, "Save");
    let args = phone.args("calendar.create");
    assert_eq!(args["calendar"], "work");
    assert_eq!(args["draft"]["start"], json!({"date": "2027-01-15"}));
    assert_eq!(args["draft"]["end"], json!({"date": "2027-01-16"}));
    assert_eq!(phone.labels(), ["New event", "Refresh"]);
}

#[test]
fn the_system_gets_reminders_before_the_app_ends() {
    let mut phone = Phone::new().scheduled("read").reminding();
    let given = phone.given();
    // Only what has a time. Ten minutes are the rule until someone chooses.
    let [(at, notice)] = &given[..] else {
        panic!("not one: {given:?}")
    };
    assert_eq!(*at, NOW.unix + 50 * MINUTE);
    assert_eq!(notice.title, "Standup");
    assert_eq!(notice.body, "Today, 09:00 to 09:30");
    // A phone that slept says nothing once the event has begun.
    assert_eq!(notice.until, Some(NOW.unix + HOUR));
    let id = notice.id.clone();
    let place = notice.place.clone();
    assert!(matches!(place, Place::Own { .. }));
    // Nothing changes, so nobody gets it twice.
    phone.pass(MINUTE as u64);
    assert!(phone.given().is_empty());

    // Whoever touches it gets to the event, also after a start.
    phone.call(|client, now| client.tapped(&id, Some(place), now));
    assert_eq!(phone.title(), "Standup");
    phone.act(&Action::Back);

    // Another choice takes effect at once.
    phone.press("Calendar");
    phone.press("Calendars and reminders");
    phone.client.alerts();
    phone.press("30 min before");
    let given = phone.given();
    assert_eq!(given.len(), 1);
    assert_eq!((given[0].0, &given[0].1.id), (NOW.unix + 30 * MINUTE, &id));
    phone.press("Never");
    assert_eq!(phone.taken(), std::slice::from_ref(&id));
    phone.press("10 min before");
    assert_eq!(phone.given().len(), 1);

    // So does a phone that is to be quiet, and the end of the connection.
    let mut settings = phone.client.notice_settings().unwrap().clone();
    settings.on = false;
    phone.call(|client, now| client.set_notices(settings.clone(), now));
    assert_eq!(phone.taken(), std::slice::from_ref(&id));
    settings.on = true;
    phone.call(|client, now| client.set_notices(settings, now));
    assert_eq!(phone.given().len(), 1);
    phone.links("notConnected", "read");
    assert_eq!(phone.taken(), [id]);
}

#[test]
fn a_reminder_goes_with_its_event() {
    let mut phone = Phone::new().scheduled("read").reminding();
    let id = phone.given().remove(0).1.id;
    phone.tell("user:mira", "calendar", json!({}));
    assert!(phone.answer(CALENDARS, work()));
    assert!(phone.answer(EVENTS, events(&[trip()])));
    assert_eq!(phone.taken(), [id]);
}

#[test]
fn a_reminder_of_someone_who_left_is_taken_away_at_the_next_start() {
    let mut phone = Phone::new().scheduled("read").reminding();
    let alerts = phone.client.alerts();
    let id = alerts.iter().find_map(|alert| match alert {
        Alert::Later(_, notice) => Some(notice.id.clone()),
        _ => None,
    });
    let kept = alerts.iter().rev().find_map(|alert| match alert {
        Alert::Keep(text) => Some(text.clone()),
        _ => None,
    });
    let kept = kept.unwrap();
    // The file isn't sealed.
    assert!(!kept.contains("Standup"), "{kept}");
    // Until the server has said something, the system keeps what it has.
    let mut phone = phone.again().with_calendar();
    phone.client.use_notices(Some(&kept), 0);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    assert!(phone.taken().is_empty());
    phone.links("notConnected", "read");
    assert_eq!(phone.taken(), [id.unwrap()]);
}

#[test]
fn a_reminder_that_is_due_stays_although_the_clocks_differ() {
    let mut phone = Phone::new().scheduled("read").reminding();
    assert_eq!(phone.given()[0].0, NOW.unix + 50 * MINUTE);
    phone.call(|client, now| client.shown(false, now));
    phone.pass(49 * MINUTE as u64);
    phone.call(|client, now| client.shown(true, now));
    phone.socket = socket(&phone.out);
    // By the server's clock, everything is a bit earlier than it was before.
    phone.hear(Server::Welcome {
        epoch: NOW.unix + phone.ticks as i64 + 1_500,
        user: id("mira"),
        session: id("s1"),
    });
    assert!(phone.taken().is_empty());
    // For the server it is due, and for the system it isn't yet.
    phone.pass(59_000);
    assert!(phone.taken().is_empty());
}

#[test]
fn a_reminder_that_may_have_come_is_not_given_again_after_a_start() {
    for (minutes, again) in [(15, 0), (40, 1)] {
        let all = [standup_at(NOW.unix + minutes * MINUTE)];
        let mut phone = Phone::new().with_events("read", &all).reminding();
        let alerts = phone.client.alerts();
        let kept = alerts.iter().rev().find_map(|alert| match alert {
            Alert::Keep(text) => Some(text.clone()),
            _ => None,
        });
        let kept = kept.unwrap();
        // Its moment is ten minutes before it begins, so this one is five or thirty minutes away.
        let mut phone = phone.again().with_events("read", &all);
        phone = phone.reminding_after(Some(&kept));
        assert_eq!(phone.given().len(), again, "{minutes} minutes before");
    }
}
