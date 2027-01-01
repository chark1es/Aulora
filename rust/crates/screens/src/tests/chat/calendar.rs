//! The calendar on the phone: its days, one event, the form for one, and the reminders that the
//! system shows. The clock of these tests begins on Friday, 15 January 2027, at 08:00 UTC.

use std::collections::VecDeque;

use aulora_client_notices::{Content, Notice, Place, Settings};

use super::{meetings::meeting, *};
use crate::{
    alerts::{Alert, Allowed, Reminders, Version, mark},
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

    /// With the list that an earlier run has left.
    fn reminding_after(self, list: Option<&str>) -> Self {
        self.reminding_with(None, list)
    }

    /// The same with the settings that it has left.
    fn reminding_with(mut self, settings: Option<&str>, list: Option<&str>) -> Self {
        // What the system is told is a time of day.
        self.has_clock = true;
        self.client.use_notices(settings, 0);
        if let Some(list) = list {
            self.client
                .use_reminders(serde_json::from_str(list).unwrap());
        }
        self.call(|client, now| client.allowed(Allowed::Yes, now));
        let chosen = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
            "noConnections": false, "channels": [], "next": null});
        assert!(self.answer("/v2/query/notifications.preferences", chosen));
        let status = json!({"choice": "automatic",
            "presence": {"user": "mira", "status": "online", "text": null, "version": 1}});
        assert!(self.answer("/v2/query/people.status", status));
        self
    }

    /// Writes the list as an app does, or can't, and says what the system has taken and lost.
    /// Returns everything else, and the last list.
    fn carried(&mut self, is_written: bool) -> (Vec<Alert>, Option<String>) {
        let (mut all, mut list) = (vec![], None);
        loop {
            let alerts = self.client.alerts();
            if alerts.is_empty() {
                return (all, list);
            }
            let now = self.now();
            for alert in alerts {
                match alert {
                    Alert::List(text) => {
                        self.client.listed(is_written, now);
                        list = Some(text);
                        continue;
                    }
                    Alert::Later(at, ref notice) => {
                        self.client.reminded(&Version::of(at, notice), true, now);
                    }
                    Alert::TakeBack(ref id) => self.client.taken_back(id, now),
                    _ => {}
                }
                all.push(alert);
            }
        }
    }

    fn given(&mut self) -> Vec<(i64, Notice)> {
        let alerts = self.carried(true).0.into_iter();
        let given = alerts.filter_map(|alert| match alert {
            Alert::Later(at, notice) => Some((at, *notice)),
            _ => None,
        });
        given.collect()
    }

    fn taken(&mut self) -> Vec<String> {
        let alerts = self.carried(true).0.into_iter();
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

/// Somebody else changes the event while the question is open, and its page is below that.
#[test]
fn a_yes_deletes_only_the_event_that_was_in_the_question() {
    for what in ["version", "seriesVersion"] {
        let mut phone = Phone::new().scheduled("write");
        phone.press("Calendar");
        phone.answer(EVENTS, events(&[standup(), trip()]));
        phone.press("Trip");
        phone.press("Delete");
        assert_eq!(phone.title(), "Delete “Trip”?");
        let mut newer = trip();
        newer[what] = json!("v2");
        newer["title"] = json!("Trip for all");
        newer["guests"] = standup()["guests"].clone();
        phone.tell("user:mira", "calendar", json!({}));
        assert!(phone.answer(EVENTS, events(&[standup(), newer])));
        phone.press("Delete");
        assert!(phone.left("calendar.delete").is_empty(), "{what}");
        assert!(status(&mut phone.client).starts_with("Somebody has changed this event"));
        // The next question is about what is there now.
        phone.press("Delete");
        assert_eq!(phone.title(), "Delete “Trip for all”?");
        phone.press("Delete without a mail");
        let args = phone.args("calendar.delete");
        assert_eq!(args[what], "v2");
    }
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

/// All times of a series share the ID of their event.
#[test]
fn a_draft_for_one_time_of_a_series_is_not_taken_for_another() {
    let mut late = series();
    late["title"] = json!("Late standup");
    let start = NOW.unix + 5 * HOUR;
    late["start"]["at"] = json!(start);
    late["end"]["at"] = json!(start + HOUR);
    let all = [series(), late];
    let mut phone = Phone::new().with_events("write", &all);
    phone.press("Calendar");
    phone.answer(EVENTS, events(&all));
    phone.press("Standup");
    phone.press("Change");
    let before = "“Standup” · Today, 09:00 to 09:30";
    assert_eq!(phone.row("What you change").detail, before);
    phone.put(&FORM, 0, "Sit-down");
    phone.act(&Action::Back);
    // The same one goes on without a word.
    phone.press("Change");
    assert!(!status(&mut phone.client).contains("began before"));
    phone.act(&Action::Back);
    phone.act(&Action::Back);
    phone.press("Late standup");
    phone.press("Change");
    assert!(status(&mut phone.client).contains("began before"));
    assert_eq!(phone.row("What you change").detail, before);
    phone.button(&FORM, "Discard");
    phone.press("Discard");

    // What is on its way for one of them says nothing on the page of the other.
    phone.press("Delete");
    phone.press("Only this one");
    phone.press("Delete without a mail");
    let is_going = |phone: &mut Phone| {
        let titles = titles(&mut phone.client);
        titles
            .iter()
            .any(|title| title.starts_with("Deleting “Late standup”"))
    };
    phone.press("Standup");
    assert!(!is_going(&mut phone));
    phone.act(&Action::Back);
    phone.press("Late standup");
    assert!(is_going(&mut phone));
}

/// They only change the title, before and after a journey.
#[test]
fn whoever_travels_with_an_unfinished_change_moves_no_event() {
    for ends in [false, true] {
        let mut phone = Phone::new().scheduled("write");
        phone.press("Calendar");
        phone.answer(EVENTS, events(&[standup(), trip()]));
        phone.press("Standup");
        phone.press("Change");
        phone.put(&FORM, 0, "Sit-down");
        assert_eq!(phone.row("Starts at").detail, "09:00");
        if ends {
            phone.is_left();
            phone = phone.again().scheduled("write");
        }
        phone
            .client
            .use_zone("Europe/Helsinki".into(), |_| 2 * HOUR);
        if ends {
            phone.press("Calendar");
            phone.press("Go on with your event");
        }
        phone.pass(0);
        assert_eq!(phone.row("Starts at").detail, "11:00");
        phone.button(&FORM, "Save");
        let draft = phone.args("calendar.update")["draft"].clone();
        assert_eq!(draft["title"], "Sit-down");
        assert_eq!(draft["start"], standup()["start"]);
        assert_eq!(draft["end"], standup()["end"]);
    }
}

/// The clocks go back by an hour that day, and show half past ten twice.
#[test]
fn whoever_changes_only_the_end_keeps_the_second_of_two_hours() {
    fn back(at: i64) -> i64 {
        if at < NOW.unix + 2 * HOUR { HOUR } else { 0 }
    }
    let late = standup_at(NOW.unix + 2 * HOUR + 30 * MINUTE);
    let mut phone = Phone::new();
    phone.client.use_zone("Europe/Berlin".into(), back);
    let mut phone = phone.with_events("write", std::slice::from_ref(&late));
    phone.press("Calendar");
    phone.answer(EVENTS, events(std::slice::from_ref(&late)));
    phone.press("Standup");
    phone.press("Change");
    assert_eq!(phone.row("Starts at").detail, "10:30");
    phone.press("Ends at");
    phone.press("12:00");
    phone.press("12:15");
    assert_eq!(phone.row("Ends at").detail, "12:15");
    phone.button(&FORM, "Save");
    let draft = phone.args("calendar.update")["draft"].clone();
    assert_eq!(draft["start"], late["start"]);
    assert_eq!(draft["end"]["at"], NOW.unix + 4 * HOUR + 15 * MINUTE);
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

/// Mira is asked to come, and has said this before.
fn asked(note: Option<&str>) -> Value {
    let mut own = standup();
    own["editable"] = json!(false);
    own["invited"] = json!(true);
    own["guests"] = json!([
        {"email": "mira@example.org", "name": null, "answer": "accepted", "own": true,
            "organizer": false, "note": note},
    ]);
    own
}

impl Phone {
    /// At the answer to that.
    fn answering(mut self, note: Option<&str>) -> Self {
        self = self.with_events("write", &[asked(note)]);
        self.press("Calendar");
        self.answer(EVENTS, events(&[asked(note)]));
        self.press("Standup");
        self.press("Yes");
        self
    }

    fn reply_note(&self) -> String {
        let field = self.sheet(&REPLY).fields.remove(0);
        field.fill.unwrap().text
    }
}

#[test]
fn whoever_cancels_an_answer_keeps_a_note_that_they_have_not_seen() {
    let mut phone = Phone::new().answering(None);
    phone.put(&REPLY, 0, "I bring bread");
    phone.act(&Action::Back);
    phone.is_left();
    // The next run is there before the phone's disk has said what somebody wrote.
    let stores = phone.stores.into_iter();
    let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
    let mut phone = Phone::start_as(stores.collect(), true).answering(None);
    let page = phone.sheet(&REPLY);
    assert!(page.fields[0].is_locked);
    let labels: Vec<&str> = page.buttons.iter().map(|one| one.label.as_str()).collect();
    assert_eq!(labels, ["Cancel"]);
    phone.button(&REPLY, "Cancel");
    assert_eq!(phone.title(), "Standup");

    phone.is_slow = false;
    phone.settle(vec![]);
    phone.press("Yes");
    assert_eq!(phone.reply_note(), "I bring bread");
    assert!(!phone.sheet(&REPLY).fields[0].is_locked);
}

/// The buttons stay as they are under a finger, whatever comes meanwhile.
#[test]
fn a_finger_on_cancel_discards_no_note_that_comes_before_it_is_lifted() {
    let mut phone = Phone::new().answering(None);
    phone.put(&REPLY, 0, "I bring bread");
    phone.act(&Action::Back);
    phone.is_left();
    let stores = phone.stores.into_iter();
    let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
    let mut phone = Phone::start_as(stores.collect(), true).answering(None);
    let below = phone.sheet(&REPLY).buttons.remove(0);
    assert_eq!(below.label, "Cancel");
    phone.is_slow = false;
    phone.settle(vec![]);
    let labels = phone.sheet(&REPLY).buttons.into_iter().map(|one| one.label);
    assert_eq!(labels.collect::<Vec<_>>(), ["Send the answer", "Discard"]);
    phone.act(&below.action);
    assert_eq!(phone.title(), "Standup");
    phone.press("Yes");
    assert_eq!(phone.reply_note(), "I bring bread");
}

/// The same for a form in which nobody had done anything when the finger came down.
#[test]
fn a_finger_on_cancel_discards_no_form() {
    let mut phone = Phone::new().scheduled("write");
    phone.press("Calendar");
    phone.press("New event");
    let buttons = phone.sheet(&FORM).buttons;
    let below = buttons
        .into_iter()
        .find(|one| one.label == "Cancel")
        .unwrap();
    phone.put(&FORM, 0, "Dentist");
    phone.act(&below.action);
    phone.press("Go on with your event");
    phone.client.page_is_new(phone.account, &FORM);
    let fill = phone.sheet(&FORM).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "Dentist");
}

#[test]
fn a_note_that_somebody_took_away_stays_away() {
    let mut phone = Phone::new().answering(Some("I bring bread"));
    assert_eq!(phone.reply_note(), "I bring bread");
    phone.put(&REPLY, 0, "");
    phone.act(&Action::Back);
    phone.press("Yes");
    assert_eq!(phone.reply_note(), "");
    phone.act(&Action::Back);
    phone.is_left();
    let mut phone = phone.again().answering(Some("I bring bread"));
    assert_eq!(phone.reply_note(), "");
    phone.button(&REPLY, "Send the answer");
    assert_eq!(phone.args("calendar.respond")["note"], "");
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
    phone.carried(true);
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
    let (id, list) = the_only_one(&mut phone);
    // The file isn't sealed.
    assert!(!list.contains("Standup"), "{list}");
    // Until the server has said something, the system keeps what it has.
    let mut phone = started_again(phone, &list);
    assert!(phone.taken().is_empty());
    phone.links("notConnected", "read");
    assert_eq!(phone.taken(), [id]);
}

/// The phone's secure storage can take long to forget a sign-in, or not say whether it has. The app
/// can end before that, and what the system has comes at its moment all the same.
#[test]
fn a_reminder_goes_before_the_phone_has_forgotten_who_signs_out() {
    for is_iphone in [false, true] {
        let mut phone = Phone::new().scheduled("read");
        phone.client.is_iphone = is_iphone;
        let mut phone = phone.reminding();
        let (alerts, list) = phone.carried(true);
        let own = alerts.iter().find_map(|alert| match alert {
            Alert::Later(at, notice) => Some(Version::of(*at, notice)),
            _ => None,
        });
        let own = own.expect("a reminder");
        let allows = |list: &str| {
            let list: Reminders = serde_json::from_str(list).unwrap();
            list.allows(&own.id, own.at, own.mark)
        };
        assert!(allows(&list.unwrap()));

        // Nobody answers what this asks of the storage.
        let (account, now) = (phone.account, phone.now());
        let leave = Action::SignOut(account);
        let out = phone.client.act(&leave, &Typed::default(), now);
        let ticket = out.iter().find_map(|one| match one {
            Do::Keep { ticket, gone, .. } if !gone.is_empty() => Some(*ticket),
            _ => None,
        });
        let (alerts, list) = phone.carried(true);
        let back = Alert::TakeBack(own.id.clone());
        assert!(alerts.contains(&back), "iPhone {is_iphone}: {alerts:?}");
        assert!(!allows(&list.expect("another list")));
        assert!(phone.client.has(account));

        // Then it says that it doesn't know. Nothing brings the reminder back meanwhile.
        let unsure = Event::Saved {
            ticket: ticket.expect("somebody leaves"),
            kept: false,
            gone: Departed::Unsure,
        };
        phone.call(|client, now| client.handle(unsure, now));
        phone.pass(MINUTE as u64);
        phone.call(|client, now| client.shown(false, now));
        phone.call(|client, now| client.shown(true, now));
        assert!(phone.client.has(account));
        assert!(phone.given().is_empty(), "iPhone {is_iphone}");
    }
}

/// The ID of the one reminder that there is, and the list with it.
fn the_only_one(phone: &mut Phone) -> (String, String) {
    let (alerts, list) = phone.carried(true);
    let id = alerts.into_iter().find_map(|alert| match alert {
        Alert::Later(_, notice) => Some(notice.id),
        _ => None,
    });
    (id.unwrap(), list.unwrap())
}

/// The app has this list, and the server hasn't said anything about the calendar yet.
fn started_again(phone: Phone, list: &str) -> Phone {
    let mut phone = phone.again().with_calendar();
    phone.client.use_notices(None, 0);
    phone
        .client
        .use_reminders(serde_json::from_str(list).unwrap());
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    phone
}

#[test]
fn a_choice_on_this_phone_takes_reminders_away_without_the_server() {
    /// What it is, whether the reminder goes, and how somebody chooses it.
    type Choice = (&'static str, bool, fn(&mut Settings));
    let choices: [Choice; 6] = [
        ("off", true, |all| all.on = false),
        ("less to read", true, |all| all.content = Content::Nothing),
        ("no sound", true, |all| all.sounds.mention = false),
        ("a pause", true, |all| {
            all.paused_until = Some(NOW.unix + 2 * HOUR);
        }),
        ("a short pause", false, |all| {
            all.paused_until = Some(NOW.unix + 5 * MINUTE);
        }),
        ("another volume", false, |all| all.sounds.volume = 10),
    ];
    for (what, goes, choose) in choices {
        let mut phone = Phone::new().scheduled("read").reminding();
        let (id, list) = the_only_one(&mut phone);
        let mut phone = started_again(phone, &list);
        assert!(phone.taken().is_empty());
        let mut settings = phone.client.notice_settings().unwrap().clone();
        choose(&mut settings);
        phone.call(|client, now| client.set_notices(settings, now));
        let wanted = if goes { vec![id] } else { vec![] };
        assert_eq!(phone.taken(), wanted, "{what}");
    }
}

#[test]
fn the_system_gets_and_loses_a_reminder_only_after_the_list_is_written() {
    let count = |alerts: &[Alert]| {
        let mut own = (0, 0, 0);
        for alert in alerts {
            match alert {
                Alert::List(_) => own.0 += 1,
                Alert::Later(..) => own.1 += 1,
                Alert::TakeBack(_) => own.2 += 1,
                _ => {}
            }
        }
        own
    };
    let written = |phone: &mut Phone, is_written: bool| {
        let now = phone.now();
        phone.client.listed(is_written, now);
        count(&phone.client.alerts())
    };
    let mut phone = Phone::new().scheduled("read").reminding();
    assert_eq!(count(&phone.client.alerts()), (1, 0, 0));
    // The disk is full. A phone that starts again now has nothing of it.
    assert_eq!(written(&mut phone, false), (0, 0, 0));
    phone.pass(29_000);
    assert_eq!(count(&phone.client.alerts()), (0, 0, 0));
    phone.pass(1_000);
    assert_eq!(count(&phone.client.alerts()), (1, 0, 0));
    assert_eq!(written(&mut phone, true), (0, 1, 0));

    phone.links("notConnected", "read");
    assert_eq!(count(&phone.client.alerts()), (1, 0, 0));
    // Without a list nothing is shown any more, so this one needn't wait.
    assert_eq!(written(&mut phone, false), (0, 0, 1));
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
        let (_, list) = the_only_one(&mut phone);
        // Its moment is ten minutes before it begins, so this one is five or thirty minutes away.
        let mut phone = phone.again().with_events("read", &all);
        phone = phone.reminding_after(Some(&list));
        assert_eq!(phone.given().len(), again, "{minutes} minutes before");
    }
}

/// The phone has kept the old words. What the server says now can come before the notices look at
/// them, or after.
#[test]
fn a_reminder_that_says_something_else_after_a_start_takes_the_place_of_the_old_one() {
    for is_first in [true, false] {
        let mut all = [standup_at(NOW.unix + 15 * MINUTE)];
        let mut phone = Phone::new().with_events("read", &all).reminding();
        let (id, list) = the_only_one(&mut phone);
        let mut phone = phone.again().with_events("read", &all);
        all[0]["title"] = json!("Retro");
        let changes = |phone: &mut Phone| {
            phone.tell("user:mira", "calendar", json!({}));
            assert!(phone.answer(CALENDARS, work()));
            assert!(phone.answer(EVENTS, events(&all)));
        };
        if is_first {
            changes(&mut phone);
        }
        let mut phone = phone.reminding_after(Some(&list));
        if !is_first {
            assert!(phone.given().is_empty(), "it may have been shown already");
            changes(&mut phone);
        }
        let (alerts, list) = phone.carried(true);
        let given = alerts.iter().find_map(|alert| match alert {
            Alert::Later(at, notice) => Some((*at, notice)),
            _ => None,
        });
        let (at, notice) = given.expect("the new words");
        assert_eq!((&notice.id, notice.title.as_str()), (&id, "Retro"));
        // Whatever Android still has of the old one isn't in the list any more.
        let list: Reminders = serde_json::from_str(&list.unwrap()).unwrap();
        assert!(list.allows(&id, at, mark(notice)));
        let old = Notice {
            title: "Standup".into(),
            ..(**notice).clone()
        };
        assert!(!list.allows(&id, at, mark(&old)));
    }
}

/// A list with this reminder in it, whose moment is so far from now.
fn listed_at(list: &str, id: &str, from_now: i64) -> (String, Version) {
    let mut list: Value = serde_json::from_str(list).unwrap();
    let at = NOW.unix + from_now;
    list[id]["at"] = json!(at);
    let mark = u32::try_from(list[id]["mark"].as_u64().unwrap()).unwrap();
    let id = id.to_owned();
    (list.to_string(), Version { id, at, mark })
}

/// Android can be late, and an iPhone is about to show it. The phone is offline.
#[test]
fn a_reminder_whose_moment_has_come_says_nothing_that_somebody_has_forbidden() {
    /// What it is, whether the system still has it afterwards, whether it may still come, and how
    /// somebody chooses it.
    type Choice = (&'static str, bool, bool, fn(&mut Settings));
    let choices: [Choice; 5] = [
        ("off", false, false, |all| all.on = false),
        ("less to read", false, false, |all| {
            all.content = Content::Nothing;
        }),
        // It may lie there already, and nobody wants to lose it because of that.
        ("no sound", true, false, |all| all.sounds.mention = false),
        ("a pause", true, false, |all| {
            all.paused_until = Some(NOW.unix + HOUR);
        }),
        ("another volume", true, true, |all| all.sounds.volume = 10),
    ];
    let mut before = Phone::new().scheduled("read").reminding();
    let (id, list) = the_only_one(&mut before);
    for from_now in [-MINUTE, 3_000] {
        for (what, stays, comes, choose) in choices {
            let (list, own) = listed_at(&list, &id, from_now);
            // Nothing of the calendar is on this phone.
            let mut phone = Phone::new().with_calendar();
            phone.client.use_notices(None, 0);
            let kept: Reminders = serde_json::from_str(&list).unwrap();
            assert!(kept.allows(&own.id, own.at, own.mark));
            phone.client.use_reminders(kept);
            phone.call(|client, now| client.allowed(Allowed::Yes, now));
            assert!(phone.taken().is_empty(), "{what}, {from_now}");

            let mut settings = phone.client.notice_settings().unwrap().clone();
            choose(&mut settings);
            phone.call(|client, now| client.set_notices(settings, now));
            let (alerts, new) = phone.carried(true);
            let is_back = |alert: &Alert| matches!(alert, Alert::TakeBack(one) if *one == id);
            // Before its moment it can't have been shown by an iPhone, so it goes in any case.
            let stays = stays && (comes || from_now < 0);
            assert_eq!(alerts.iter().any(is_back), !stays, "{what}, {from_now}");
            let new: Reminders = serde_json::from_str(new.as_ref().unwrap_or(&list)).unwrap();
            let allows = new.allows(&own.id, own.at, own.mark);
            assert_eq!(allows, comes, "{what}, {from_now}");
        }
    }
}

/// Android can be late with one, and the calendar is on this phone. What its event is now decides
/// whether it may still come.
#[test]
fn a_late_reminder_goes_with_its_event_and_with_the_choice_for_the_calendar() {
    // Its reminder was due a minute ago.
    let start = NOW.unix + 9 * MINUTE;
    let own = standup_at(start);
    let (list, late) = {
        let mut phone = Phone::new().with_events("read", std::slice::from_ref(&own));
        phone.act(&Action::Services(phone.account, Act::Remind(Some(5))));
        let mut phone = phone.reminding();
        let (id, list) = the_only_one(&mut phone);
        listed_at(&list, &id, -MINUTE)
    };
    let mut declined = own.clone();
    declined["guests"][0]["answer"] = json!("declined");
    let mut partly = events(&[trip()]);
    partly["more"] = json!(true);
    let answers = [
        ("the same", events(std::slice::from_ref(&own)), true),
        ("deleted", events(&[trip()]), false),
        ("declined", events(&[declined]), false),
        ("moved", events(&[standup_at(start + HOUR)]), false),
        ("perhaps among those that are missing", partly, true),
    ];
    let begun = |answer: Value| {
        let mut phone = Phone::new().with_calendar();
        phone.links("active", "read");
        phone.answer(CALENDARS, work());
        phone.answer(EVENTS, answer);
        phone.reminding_after(Some(&list))
    };
    for (what, answer, stays) in answers {
        let mut phone = begun(answer);
        let wanted = if stays { vec![] } else { vec![late.id.clone()] };
        assert_eq!(phone.taken(), wanted, "{what}");
    }

    let never = |phone: &mut Phone| {
        assert!(phone.taken().is_empty());
        phone.act(&Action::Services(phone.account, Act::Remind(None)));
        assert_eq!(phone.taken(), std::slice::from_ref(&late.id));
    };
    never(&mut begun(events(std::slice::from_ref(&own))));
    // Nothing of the calendar is there, such as offline after a start.
    let mut phone = Phone::new().with_calendar();
    phone.client.use_notices(None, 0);
    let kept = serde_json::from_str(&list).unwrap();
    phone.client.use_reminders(kept);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    never(&mut phone);
}

/// The person has said on the server that nothing may disturb them now.
#[test]
fn a_late_reminder_does_not_come_into_do_not_disturb() {
    let start = NOW.unix + 9 * MINUTE;
    let own = standup_at(start);
    let mut phone = Phone::new().with_events("read", std::slice::from_ref(&own));
    phone.act(&Action::Services(phone.account, Act::Remind(Some(5))));
    let mut phone = phone.reminding();
    let (id, list) = the_only_one(&mut phone);
    let (list, late) = listed_at(&list, &id, -MINUTE);

    let mut phone = Phone::new().with_events("read", std::slice::from_ref(&own));
    phone.client.use_notices(None, 0);
    let kept = serde_json::from_str(&list).unwrap();
    phone.client.use_reminders(kept);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let chosen = json!({"workspace": {}, "dnd": "everything", "noReviews": false,
        "noConnections": false, "channels": [], "next": null});
    assert!(phone.answer("/v2/query/notifications.preferences", chosen));
    let status = json!({"choice": "dnd",
        "presence": {"user": "mira", "status": "dnd", "text": null, "version": 1}});
    assert!(phone.answer("/v2/query/people.status", status));
    let (alerts, new) = phone.carried(true);
    // It may lie there already, and then it stays.
    let is_back = |alert: &Alert| matches!(alert, Alert::TakeBack(_));
    assert!(!alerts.iter().any(is_back));
    let new: Reminders = serde_json::from_str(&new.expect("another list")).unwrap();
    assert!(!new.allows(&late.id, late.at, late.mark));
}

/// What outlives the app: its two files, and what the system has.
#[derive(Clone, Default)]
struct Outside {
    settings: Option<String>,
    list: Option<String>,
    /// The reminders that wait there, with their titles.
    waits: BTreeMap<String, (Version, String)>,
}

impl Outside {
    /// What somebody would get to see, and which version of it. An iPhone asks nobody, and Android
    /// the list.
    fn shows(&self, is_iphone: bool) -> Vec<(Version, String)> {
        let list = self.list.as_deref();
        let list = list.map(|list| serde_json::from_str::<Reminders>(list).unwrap());
        let list = list.unwrap_or_default();
        let all = self
            .waits
            .values()
            .filter(|(own, _)| is_iphone || list.allows(&own.id, own.at, own.mark));
        all.cloned().collect()
    }
}

impl Phone {
    /// The app starts with what is there. `all` is its calendar, if the phone has that.
    fn with_outside(is_iphone: bool, outside: &Outside, all: Option<&[Value]>) -> Self {
        let mut this = match all {
            Some(all) => Self::new().with_events("read", all),
            None => Self::new().with_calendar(),
        };
        this.client.is_iphone = is_iphone;
        let (settings, list) = (outside.settings.as_deref(), outside.list.as_deref());
        // An app always hands in what its file has.
        let list = list.unwrap_or("{}");
        if all.is_some() {
            return this.reminding_with(settings, Some(list));
        }
        this.has_clock = true;
        this.client.use_notices(settings, 0);
        let list = serde_json::from_str(list).unwrap();
        this.client.use_reminders(list);
        this.call(|client, now| client.allowed(Allowed::Yes, now));
        this
    }

    /// Carries out no more than `most` steps, as the apps do: they say what the system has taken
    /// and lost once nothing else is left to do. Returns how many there were.
    fn carries(&mut self, outside: &mut Outside, most: usize) -> usize {
        let (mut steps, mut alerts) = (0, VecDeque::new());
        let mut done: Vec<(String, Option<Version>)> = vec![];
        loop {
            alerts.extend(self.client.alerts());
            let now = self.now();
            let Some(alert) = alerts.pop_front() else {
                if done.is_empty() {
                    return steps;
                }
                for (id, given) in done.drain(..) {
                    match given {
                        Some(own) => self.client.reminded(&own, true, now),
                        None => self.client.taken_back(&id, now),
                    }
                }
                continue;
            };
            let is_step = matches!(
                alert,
                Alert::List(_) | Alert::Keep(_) | Alert::Later(..) | Alert::TakeBack(_)
            );
            if is_step && steps == most {
                return steps;
            }
            steps += usize::from(is_step);
            match alert {
                Alert::List(text) => {
                    outside.list = Some(text);
                    self.client.listed(true, now);
                }
                Alert::Keep(text) => {
                    outside.settings = Some(text);
                    self.client.kept_notices(true, now);
                }
                Alert::Later(at, notice) => {
                    let own = Version::of(at, &notice);
                    let title = notice.title.clone();
                    outside.waits.insert(own.id.clone(), (own.clone(), title));
                    done.push((own.id.clone(), Some(own)));
                }
                Alert::TakeBack(id) => {
                    outside.waits.remove(&id);
                    done.push((id, None));
                }
                Alert::Look => {
                    let waits = outside.waits.values().map(|(own, _)| own.clone());
                    let waits: Vec<Version> = waits.collect();
                    self.call(|client, now| client.system_has(&waits, &[], now));
                }
                _ => {}
            }
        }
    }
}

/// The app can end after each step on the way from one state of a reminder to the next. Whatever is
/// there then, the next run comes to where this one was going, and nothing private is left over.
#[test]
fn the_next_run_finishes_what_an_interrupted_one_began() {
    /// What changes, if there is a reminder already.
    type Change = Option<fn(&mut Settings)>;
    let changes: [(&str, Change); 4] = [
        ("a new one", None),
        ("less to read", Some(|all| all.content = Content::Nothing)),
        ("no sound", Some(|all| all.sounds.mention = false)),
        ("off", Some(|all| all.on = false)),
    ];
    // Its moment is in five minutes, so a system may have shown it already.
    let all = [standup_at(NOW.unix + 15 * MINUTE)];
    let whole = |is_iphone, outside: &mut Outside| {
        let mut phone = Phone::with_outside(is_iphone, outside, Some(&all));
        phone.carries(outside, usize::MAX);
    };
    for is_iphone in [false, true] {
        for (what, change) in changes {
            let mut before = Outside::default();
            if change.is_some() {
                whole(is_iphone, &mut before);
                let shown = before.shows(is_iphone);
                let [(own, title)] = &shown[..] else {
                    panic!("not one: {shown:?}")
                };
                assert_eq!((own.at, title.as_str()), (NOW.unix + 5 * MINUTE, "Standup"));
            }
            for most in 0.. {
                let mut outside = before.clone();
                let mut phone = Phone::with_outside(is_iphone, &outside, Some(&all));
                if let Some(change) = change {
                    phone.carries(&mut outside, usize::MAX);
                    let mut settings = phone.client.notice_settings().unwrap().clone();
                    change(&mut settings);
                    phone.call(|client, now| client.set_notices(settings, now));
                }
                let steps = phone.carries(&mut outside, most);
                let at = format!("{what}, iPhone {is_iphone}, after {most} steps");

                // Whether the choice counts depends on whether it was written.
                let settings = outside.settings.clone();
                let mut wanted = Outside {
                    settings,
                    ..Outside::default()
                };
                whole(is_iphone, &mut wanted);
                let wanted = wanted.shows(is_iphone);
                let is_private = |outside: &Outside| {
                    let shown = outside.shows(is_iphone);
                    shown.iter().any(|one| !wanted.contains(one))
                };
                assert!(
                    !is_private(&outside),
                    "{at}: {:?}",
                    outside.shows(is_iphone)
                );

                // Without the calendar, nothing may come that the choice forbids.
                let mut offline = outside.clone();
                let mut phone = Phone::with_outside(is_iphone, &offline, None);
                phone.carries(&mut offline, usize::MAX);
                assert!(!is_private(&offline), "{at}, offline");

                whole(is_iphone, &mut outside);
                assert_eq!(outside.shows(is_iphone), wanted, "{at}");
                // And the one after that has nothing left to do.
                let mut last = outside.clone();
                let mut phone = Phone::with_outside(is_iphone, &last, Some(&all));
                assert_eq!(phone.carries(&mut last, usize::MAX), 0, "{at}, once more");
                if steps < most {
                    break;
                }
            }
        }
    }
}

/// iOS answers later than the app asks, and it can refuse.
#[test]
fn a_reminder_that_the_system_refused_is_tried_again_when_somebody_comes() {
    let mut phone = Phone::new().scheduled("read").reminding();
    let later = |phone: &mut Phone, is_there: bool| {
        let mut count = 0;
        loop {
            let (alerts, now) = (phone.client.alerts(), phone.now());
            if alerts.is_empty() {
                return count;
            }
            for alert in alerts {
                match alert {
                    Alert::List(_) => phone.client.listed(true, now),
                    Alert::Later(at, notice) => {
                        count += 1;
                        let own = Version::of(at, &notice);
                        phone.client.reminded(&own, is_there, now);
                    }
                    _ => {}
                }
            }
        }
    };
    assert_eq!(later(&mut phone, false), 1);
    // Not all the time.
    phone.pass(MINUTE as u64);
    assert_eq!(later(&mut phone, false), 0);
    for (is_there, count) in [(false, 1), (true, 1), (true, 0)] {
        phone.call(|client, now| client.shown(false, now));
        phone.call(|client, now| client.shown(true, now));
        assert_eq!(later(&mut phone, is_there), count);
    }
}
