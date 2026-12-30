//! Planned meetings on the phone, from a tap to the server and back. The clock of these tests
//! begins on Friday, 15 January 2027, at 08:00 UTC.

use aulora_calls::fixtures;
use aulora_client_notices::Place;

use super::{calling::until, *};
use crate::{
    calling::Act as InCall,
    paper::{Page, Paper},
    services::{Act, Pane as Of, Text},
};

const DIRECTORY: &str = "/v2/query/people.directory";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const FORM: Paper = Paper::Services(Text::Meeting);

pub(super) fn meeting(name: &str, from: i64) -> Value {
    json!({
        "id": name, "title": name, "description": "", "startsAt": from, "durationMinutes": 30,
        "leadMinutes": 5, "opensAt": from - 5 * MINUTE, "endsAt": from + 30 * MINUTE,
        "channel": null, "inviteOnly": true, "people": ["mira"], "roles": [],
        "createdBy": "theo", "status": "scheduled", "locked": false, "call": null,
        "invited": true, "hosts": false, "early": false, "copied": false,
    })
}

/// Mira may plan meetings here, and these are planned.
fn with(mut phone: Phone, meetings: &[Value], waiting: &[Value]) -> Phone {
    let mut hall = channel("hall", "voice", 0);
    hall["permissions"] = json!(Permissions::ALL);
    let mut access = access(&[hall], false);
    access["me"]["permissions"] = json!(Permissions::of(&[Permission::ScheduleCalls]));
    access["me"]["sections"] = json!([["meetings", "available"]]);
    phone.tell("workspace", "access", access);
    phone.hear(snapshot(
        "meetings",
        json!({"meetings": meetings, "own": [], "waiting": waiting}),
    ));
    phone.hear(Server::Ready {
        stream: "meetings".into(),
        cursor: 1,
    });
    phone
}

fn planned(meetings: &[Value]) -> Phone {
    with(Phone::new(), meetings, &[])
}

/// At the page of this meeting.
fn at(phone: &mut Phone, name: &str) {
    let open = Act::Open(Of::Meeting(id(name)));
    phone.act(&Action::Services(phone.account, open));
}

fn buttons(phone: &mut Phone) -> Vec<String> {
    let shape = view(&mut phone.client).shape;
    shape.buttons.into_iter().map(|one| one.label).collect()
}

fn form(phone: &Phone) -> Page {
    phone.sheet(&FORM)
}

#[test]
fn the_meetings_stand_below_their_days() {
    let start = NOW.unix + HOUR;
    let mut long = meeting("retro", start + 24 * HOUR);
    long["durationMinutes"] = Value::Null;
    let mut phone = planned(&[meeting("roadmap", start), long]);
    phone.press("Meetings");
    assert_eq!(
        titles(&mut phone.client),
        ["Today", "roadmap", "Tomorrow", "retro", "Past meetings"]
    );
    let detail = phone.row("roadmap").detail;
    assert_eq!(detail, "09:00 to 09:30 · Opens in 55 min");
    // Nobody has said how long it lasts.
    assert_eq!(phone.row("retro").detail, "09:00 · Opens in 1 day");

    // The words follow the time, and the times follow the phone.
    phone.pass(5 * 60_000 + 100);
    let detail = phone.row("roadmap").detail;
    assert!(detail.ends_with("Opens in 49 min"), "{detail}");
    phone.client.use_zone("Europe/Berlin".into(), |_| HOUR);
    let detail = phone.row("roadmap").detail;
    assert!(detail.starts_with("10:00 to 10:30"), "{detail}");

    // One that is gone leaves the list, and its page.
    at(&mut phone, "roadmap");
    assert_eq!(phone.title(), "roadmap");
    let gone = json!({"id": "roadmap", "meeting": null});
    phone.tell("meetings", "meeting", gone);
    assert_ne!(phone.title(), "roadmap");
    let gone = json!({"code": "not_found", "message": "Not here."});
    assert!(phone.reply("/v2/query/meetings.get", 404, &gone));
    assert!(status(&mut phone.client).contains("isn’t here"));
    phone.act(&Action::Back);
    assert_eq!(
        titles(&mut phone.client),
        ["Tomorrow", "retro", "Past meetings"]
    );
}

#[test]
fn whoever_waits_goes_in_when_it_opens() {
    let mut phone = planned(&[meeting("roadmap", NOW.unix + HOUR)]);
    let hosts = fixtures::hosts(fixtures::Room::default());
    phone.client.with_calls(id("this-app"), Some(hosts), || {});
    phone.call(Client::calls_work);
    phone.hear(snapshot("calls", json!({"available": true, "calls": []})));
    at(&mut phone, "roadmap");
    assert_eq!(buttons(&mut phone), ["Wait for it to open"]);
    phone.press("Wait for it to open");
    let ask = phone.left("meetings.ask").remove(0);
    assert_eq!(ask["args"], json!({"meeting": "roadmap"}));
    let waiting = json!({
        "meeting": "roadmap", "user": "mira", "kind": "early", "state": "waiting",
        "requestedAt": NOW.unix, "expiresAt": NOW.unix + 2 * HOUR,
    });
    phone.done(&ask, json!({"type": "waiting", "waiting": waiting}));
    assert_eq!(buttons(&mut phone), ["Stop waiting"]);
    assert!(phone.client.call().is_none());

    // It opens while they are in another app. Nobody brings them into it behind their back.
    phone.call(|client, now| client.shown(false, now));
    phone.pass(55 * 60_000 + 100);
    assert!(phone.client.call().is_none());
    phone.call(|client, now| client.shown(true, now));
    // The server was silent for so long that the app connects anew, and looks once more then.
    assert!(phone.client.call().is_none());
    phone.socket = socket(&phone.out);
    phone.hear(Server::Welcome {
        epoch: NOW.unix + phone.ticks as i64,
        user: id("mira"),
        session: id("s1"),
    });
    phone.hear(Server::Ready {
        stream: "meetings".into(),
        cursor: 1,
    });
    let call = phone.client.call().unwrap();
    assert_eq!(
        (call.title.as_str(), call.state),
        ("roadmap", Some("Joining…"))
    );
    assert_eq!(phone.title(), "roadmap");
    assert!(view(&mut phone.client).shape.call);

    // Two people who aren't invited are in the call of its channel.
    let join = until(&mut phone, "the wish to join", |phone| {
        phone.left("meetings.join").pop()
    });
    assert_eq!(join["args"]["meeting"], "roadmap");
    let claim = json!({"call": "c1", "seen": 4});
    let busy = json!({"type": "inUse", "claim": claim, "count": 2, "people": ["theo", "ana"]});
    phone.done(&join, busy);
    let question = until(&mut phone, "the question", |phone| {
        phone.client.call()?.question
    });
    assert!(question.text.starts_with("2 people"), "{}", question.text);
    let yes = Action::Call(phone.account, question.yes.0);
    assert_eq!(yes, Action::Call(phone.account, InCall::PutOut));
    phone.act(&yes);
    until(&mut phone, "the same with a yes", |phone| {
        let again = phone.left("meetings.join").pop()?;
        (again["args"]["claim"] == claim).then_some(())
    });
}

#[test]
fn a_meeting_is_planned_from_lists_and_not_from_numbers() {
    let mut phone = planned(&[]);
    phone.press("Meetings");
    assert_eq!(status(&mut phone.client), "No meeting is planned.");
    phone.press("Plan a meeting");
    assert_eq!(phone.title(), "Plan a meeting");
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.paper, Some((phone.account, FORM)));
    // It begins at the next half hour. Without a title there is nothing to send.
    assert_eq!(phone.row("Starts at").detail, "08:30");
    assert_eq!(form(&phone).buttons.len(), 1);
    phone.put(&FORM, 0, " Roadmap ");
    phone.put(&FORM, 1, "What comes first");

    phone.press("Day");
    phone.press("January 2027");
    phone.press("Sunday, 31 January");
    assert_eq!(phone.row("Day").detail, "Sunday, 31 January");
    phone.press("Starts at");
    phone.press("14:00");
    phone.press("14:05");
    phone.press("How long");
    phone.press("1 h");
    phone.press("People can join");
    phone.press("10 min before");
    // Nobody is invited yet, and the form says so by itself.
    phone.button(&FORM, "Plan it");
    assert!(phone.left("meetings.create").is_empty());
    assert!(status(&mut phone.client).starts_with("Invite at least"));

    phone.press("People");
    let theo = person("theo", "Theo Park", None);
    phone.answer(DIRECTORY, json!({"items": [theo], "next": null}));
    phone.press("Theo Park");
    assert_eq!(phone.row("Theo Park").check, Some(true));
    phone.act(&Action::Back);
    assert_eq!(phone.row("People").detail, "Theo Park");
    assert_ne!(
        status(&mut phone.client),
        "Invite at least one person or role."
    );
    phone.button(&FORM, "Plan it");
    let args = phone.args("meetings.create");
    // 16 days later, and 6 hours and 5 minutes.
    let start = NOW.unix + 16 * 24 * HOUR + 6 * HOUR + 5 * MINUTE;
    assert_eq!(args["title"], "Roadmap");
    assert_eq!(args["description"], "What comes first");
    assert_eq!(args["startsAt"], start);
    assert_eq!(args["durationMinutes"], 60);
    assert_eq!(args["leadMinutes"], 10);
    assert_eq!(args["people"], json!(["theo"]));
    // Nobody can change it or send it twice meanwhile.
    assert!(form(&phone).buttons.is_empty());
    assert!(form(&phone).fields.iter().all(|field| field.is_locked));
    assert!(phone.row("Day").tap.is_none());
    assert_eq!(status(&mut phone.client), "Saving…");

    // What the server refuses can be corrected.
    phone.refuse("meetings.create", Code::Invalid);
    assert_eq!(status(&mut phone.client), "Not like this.");
    phone.button(&FORM, "Plan it");
    assert_eq!(phone.left("meetings.create").len(), 2);
    let made = json!({"id": "m9", "meeting": meeting("m9", start)});
    phone.tell("meetings", "meeting", made);
    phone.finish("meetings.create", json!("m9"));
    assert_eq!(phone.title(), "m9");
    assert_eq!(status(&mut phone.client), "The meeting is planned.");
    phone.act(&Action::Back);
    assert_eq!(buttons(&mut phone), ["Plan a meeting"]);
}

/// Mira has sent a meeting with Theo.
fn sending() -> (Phone, Value) {
    let mut phone = planned(&[]);
    phone.press("Meetings");
    phone.press("Plan a meeting");
    phone.put(&FORM, 0, "Roadmap");
    phone.press("People");
    let theo = person("theo", "Theo Park", None);
    phone.answer(DIRECTORY, json!({"items": [theo], "next": null}));
    phone.press("Theo Park");
    phone.act(&Action::Back);
    phone.button(&FORM, "Plan it");
    let call = phone.left("meetings.create").remove(0);
    (phone, call)
}

/// Whoever writes it on the way and sends it after they have arrived means the same moment.
#[test]
fn a_meeting_begins_when_it_was_meant_also_after_a_trip() {
    let mut phone = planned(&[]);
    phone.press("Meetings");
    phone.press("Plan a meeting");
    phone.put(&FORM, 0, "Roadmap");
    phone.press("People");
    let theo = person("theo", "Theo Park", None);
    phone.answer(DIRECTORY, json!({"items": [theo], "next": null}));
    phone.press("Theo Park");
    phone.act(&Action::Back);
    phone.press("Starts at");
    phone.press("14:00");
    phone.press("14:05");
    phone.client.use_zone("Europe/Berlin".into(), |_| HOUR);
    phone.press("How long");
    phone.press("1 h");
    assert_eq!(phone.row("Starts at").detail, "15:05");
    phone.button(&FORM, "Plan it");
    let args = phone.args("meetings.create");
    assert_eq!(args["startsAt"], NOW.unix + 6 * HOUR + 5 * MINUTE);
    assert_eq!(args["durationMinutes"], 60);
}

#[test]
fn a_meeting_that_was_sent_right_before_the_end_is_planned_once() {
    let (phone, first) = sending();
    // The server has it, and the app ends before it hears of that.
    let mut phone = with(phone.again(), &[], &[]);
    phone.press("Meetings");
    phone.press("Go on with your draft");
    // The same one is on its way again, so nobody can send a second.
    assert_eq!(status(&mut phone.client), "Saving…");
    assert!(form(&phone).buttons.is_empty());
    let made = json!({"id": "m9", "meeting": meeting("m9", NOW.unix + HOUR)});
    phone.tell("meetings", "meeting", made);
    phone.done(&first, json!("m9"));
    assert_eq!(phone.title(), "m9");
    phone.act(&Action::Back);
    assert_eq!(buttons(&mut phone), ["Plan a meeting"]);
}

#[test]
fn a_meeting_without_an_answer_goes_again_as_it_was() {
    let (mut phone, first) = sending();
    for _ in 0..6 {
        phone.refuse("meetings.create", Code::Unavailable);
    }
    assert!(status(&mut phone.client).contains("won’t be planned twice"));
    phone.put(&FORM, 0, "Roof");
    phone.button(&FORM, "Plan it");
    let again = phone.left("meetings.create").remove(1);
    assert_eq!(
        (&again["op"], &again["args"]),
        (&first["op"], &first["args"])
    );
    phone.finish("meetings.create", json!("m9"));
    // What was written since then is a change of the meeting that is there now.
    assert!(status(&mut phone.client).starts_with("The meeting is saved."));
    let page = form(&phone);
    assert_eq!(page.buttons[0].label, "Save");
    // The screen is still the same, and its field has these words already.
    assert_eq!(page.fields[0].fill, None);
    phone.client.page_is_new(phone.account, &FORM);
    assert_eq!(form(&phone).fields.remove(0).fill.unwrap().text, "Roof");
}

/// It was sent for a channel that is open to everybody there. What is written after that is for one
/// person, in a room of its own.
#[test]
fn what_is_written_for_a_few_people_never_gets_into_an_open_meeting_that_was_sent_first() {
    let mut phone = planned(&[]);
    phone.press("Meetings");
    phone.press("Plan a meeting");
    phone.put(&FORM, 0, "Roadmap");
    phone.press("Where");
    phone.press("hall");
    phone.button(&FORM, "Plan it");
    assert_eq!(phone.args("meetings.create")["channel"], "hall");
    for _ in 0..6 {
        phone.refuse("meetings.create", Code::Unavailable);
    }

    phone.press("Where");
    phone.press("A room of its own");
    phone.press("People");
    let theo = person("theo", "Theo Park", None);
    phone.answer(DIRECTORY, json!({"items": [theo], "next": null}));
    phone.press("Theo Park");
    phone.act(&Action::Back);
    phone.put(&FORM, 1, "Who has to go");
    phone.button(&FORM, "Plan it");
    assert_eq!(phone.args("meetings.create")["description"], "");
    let mut made = meeting("m9", NOW.unix + HOUR);
    (made["channel"], made["inviteOnly"], made["hosts"]) =
        (json!("hall"), json!(false), json!(true));
    phone.tell("meetings", "meeting", json!({"id": "m9", "meeting": made}));
    phone.finish("meetings.create", json!("m9"));

    // It stays the form of a new meeting, and says why.
    assert!(status(&mut phone.client).contains("will be a second one"));
    assert_eq!(form(&phone).buttons[0].label, "Plan it");
    phone.button(&FORM, "Plan it");
    assert!(phone.left("meetings.update").is_empty());
    let args = phone.args("meetings.create");
    assert_eq!(args["description"], "Who has to go");
    assert_eq!(
        (&args["channel"], &args["people"]),
        (&Value::Null, &json!(["theo"]))
    );
}

/// The list of places is open while the answer comes, and then the meeting is there.
#[test]
fn a_meeting_that_is_there_goes_to_no_other_place() {
    let mut own = meeting("roadmap", NOW.unix + HOUR);
    (own["channel"], own["inviteOnly"], own["hosts"]) = (json!("hall"), json!(false), json!(true));
    own["people"] = json!([]);
    let mut phone = planned(&[own]);
    at(&mut phone, "roadmap");
    phone.press("Change");
    phone.put(&FORM, 1, "Who has to go");
    let set = Act::Set(crate::services::Set::Place(None));
    phone.act(&Action::Services(phone.account, set));
    assert!(status(&mut phone.client).contains("can’t move"));
    assert_eq!(phone.row("Where").detail, "hall");
}

/// Theo and Ana are invited. While somebody has the form open, Ana is taken out elsewhere.
#[test]
fn a_form_that_was_open_for_long_invites_nobody_again() {
    for ends in [false, true] {
        let mut own = meeting("roadmap", NOW.unix + HOUR);
        own["hosts"] = json!(true);
        own["people"] = json!(["theo", "ana"]);
        let mut phone = planned(&[own.clone()]);
        at(&mut phone, "roadmap");
        phone.press("Change");
        phone.put(&FORM, 0, "Roof");
        phone.pass(400);
        own["people"] = json!(["theo"]);
        own["leadMinutes"] = json!(10);
        if ends {
            // The draft is as old as the form was.
            phone = with(phone.again(), &[own], &[]);
            phone.press("Meetings");
            phone.press("Go on with your draft");
        } else {
            let change = json!({"id": "roadmap", "meeting": own});
            phone.tell("meetings", "meeting", change);
        }
        phone.button(&FORM, "Save");
        let args = phone.args("meetings.update");
        let sent = args.as_object().unwrap().iter();
        let sent = sent.filter(|(_, value)| !value.is_null());
        let mut sent: Vec<&str> = sent.map(|(name, _)| name.as_str()).collect();
        sent.sort_unstable();
        assert_eq!(sent, ["beforeTitle", "meeting", "title"]);
        phone.finish("meetings.update", Value::Null);
        assert_eq!(status(&mut phone.client), "The meeting is changed.");
    }
}

#[test]
fn a_draft_survives_the_end_of_the_app() {
    let mut phone = planned(&[]);
    let account = phone.account;
    phone.act(&Action::Services(account, Act::Plan));
    // Whoever only looks at the form leaves nothing behind.
    phone.act(&Action::Back);
    phone.press("Meetings");
    assert_eq!(buttons(&mut phone), ["Plan a meeting"]);
    phone.press("Plan a meeting");
    phone.put(&FORM, 0, "Roadmap");
    phone.is_left();

    let mut phone = with(phone.again(), &[meeting("retro", NOW.unix + HOUR)], &[]);
    phone.press("Meetings");
    phone.press("Go on with your draft");
    let fill = form(&phone).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "Roadmap");
    // Another one doesn't take its place.
    let change = Act::Change(id("retro"));
    phone.act(&Action::Services(phone.account, change));
    assert_eq!(phone.title(), "Plan a meeting");
    assert!(status(&mut phone.client).contains("draft that you began"));
    // Nobody throws it away with one tap.
    phone.button(&FORM, "Discard");
    assert_eq!(phone.title(), "Discard this draft?");
    phone.press("Discard");
    assert_eq!(phone.title(), "Meetings");
    assert_eq!(buttons(&mut phone), ["Plan a meeting"]);
}

#[test]
fn a_host_changes_a_meeting_and_answers_its_door() {
    let mut own = meeting("roadmap", NOW.unix + HOUR);
    own["hosts"] = json!(true);
    let knock = json!({
        "meeting": "roadmap", "user": "ana", "kind": "knock", "state": "waiting",
        "requestedAt": NOW.unix, "expiresAt": NOW.unix + 2 * HOUR,
    });
    let mut phone = with(Phone::new(), &[own.clone()], &[knock]);
    let badge = phone.row("Meetings").badge.unwrap();
    assert_eq!(badge.spoken, "1 person waits to be let in");
    at(&mut phone, "roadmap");
    let people = json!([person("ana", "Ana", None)]);
    phone.answer("/v2/query/people.by_id", people);
    phone.press("Turn Ana away");
    let args = phone.args("meetings.decline");
    assert_eq!(args, json!({"meeting": "roadmap", "user": "ana"}));

    phone.press("Change");
    assert_eq!(phone.title(), "Change the meeting");
    // Where it takes place stays.
    assert!(phone.row("Where").tap.is_none());
    phone.press("How long");
    // It has an end, and can't lose it.
    let lengths = titles(&mut phone.client);
    assert!(lengths.contains(&"30 min".to_owned()));
    assert!(!lengths.contains(&"Without a fixed end".to_owned()));
    phone.press("45 min");
    phone.button(&FORM, "Save");
    // Only what changed, so that nobody else's change is undone.
    let args = phone.args("meetings.update");
    let sent = args.as_object().unwrap().iter();
    let sent: Vec<_> = sent.filter(|(_, value)| !value.is_null()).collect();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(args["durationMinutes"], 45);
    assert_eq!(args["beforeDurationMinutes"], 30);
    phone.finish("meetings.update", Value::Null);
    assert_eq!(phone.title(), "roadmap");

    phone.press("Close the door");
    let args = phone.args("meetings.lock");
    assert_eq!(args, json!({"meeting": "roadmap", "locked": true}));
    phone.press("Cancel the meeting");
    assert_eq!(phone.title(), "Cancel “roadmap”?");
    assert!(phone.left("meetings.cancel").is_empty());
    phone.press("Cancel the meeting");
    assert_eq!(phone.args("meetings.cancel")["meeting"], "roadmap");
}

/// With these rights to notes, which this workspace has.
fn with_notes(meetings: &[Value], rights: &[Permission]) -> Phone {
    let mut phone = planned(meetings);
    let mut data = workspace(&[], &[]);
    data["workspace"]["addons"] = json!(["notes", "scheduledCalls"]);
    let me = &mut data["access"]["me"];
    me["permissions"] = json!(Permissions::of(rights));
    me["sections"] = json!([["meetings", "available"], ["notes", "available"]]);
    phone.hear(snapshot("workspace", data));
    phone
}

#[test]
fn a_meeting_has_one_note() {
    let mut own = meeting("roadmap", NOW.unix + HOUR);
    let both = [Permission::ViewNotes, Permission::CreateNotes];
    let mut phone = with_notes(&[own.clone()], &both);
    at(&mut phone, "roadmap");
    // Who can read it stands there before the first word.
    let row = phone.row("Make a note");
    assert!(row.detail.starts_with("Everyone who may see notes"));
    phone.press("Make a note");
    assert_eq!(phone.args("meetings.note"), json!({"meeting": "roadmap"}));
    assert!(phone.row("Make a note").tap.is_none());
    phone.finish("meetings.note", json!("n1"));
    let note = crate::Pane::Notes(crate::notes::Pane::Note(id("n1")));
    assert_eq!(phone.client.panes.top(), Some(&note));

    // From then on it is there for everyone who may see notes, and nobody makes a second one.
    phone.act(&Action::Back);
    own["note"] = json!("n1");
    phone.tell(
        "meetings",
        "meeting",
        json!({"id": "roadmap", "meeting": own}),
    );
    phone.press("Open the note");
    assert_eq!(phone.client.panes.top(), Some(&note));

    // Whoever may only read them can't make the first one.
    let first = [meeting("roadmap", NOW.unix + HOUR)];
    let mut phone = with_notes(&first, &both[..1]);
    at(&mut phone, "roadmap");
    assert!(!titles(&mut phone.client).contains(&"Make a note".to_owned()));
}

#[test]
fn a_note_takes_nobody_away_from_another_screen() {
    let both = [Permission::ViewNotes, Permission::CreateNotes];
    let mut phone = with_notes(&[meeting("roadmap", NOW.unix + HOUR)], &both);
    phone.press("Meetings");
    phone.press("roadmap");
    phone.press("Make a note");
    phone.act(&Action::Back);
    phone.finish("meetings.note", json!("n1"));
    assert_eq!(phone.title(), "Meetings");

    // What the server refuses is said, and can be tried again.
    phone.press("roadmap");
    phone.press("Make a note");
    phone.refuse("meetings.note", Code::Denied);
    assert_eq!(status(&mut phone.client), "Not like this.");
    assert!(phone.row("Make a note").tap.is_some());
}

#[test]
fn a_notice_leads_to_its_meeting() {
    let mut phone = planned(&[meeting("roadmap", NOW.unix + HOUR)]);
    let place = Place::Meeting {
        meeting: id("roadmap"),
    };
    phone.client.use_notices(None, 0);
    phone.act(&Action::GoTo(phone.account, place, String::new()));
    assert_eq!(phone.title(), "roadmap");
    // It is there again after the system has ended the app.
    let text = serde_json::to_string(&phone.client.place()).unwrap();
    assert!(text.contains("roadmap"));
}

/// The engine keeps the call that someone is in when the server refuses another one.
#[test]
fn whoever_is_refused_stays_in_the_call_that_goes_on() {
    let mut phone = planned(&[meeting("roadmap", NOW.unix - MINUTE)]);
    let hosts = fixtures::hosts(fixtures::Room::default());
    phone.client.with_calls(id("this-app"), Some(hosts), || {});
    phone.call(Client::calls_work);
    phone.hear(snapshot("calls", json!({"available": true, "calls": []})));
    phone.act(&Action::Call(phone.account, InCall::Join(id("hall"))));
    let start = until(&mut phone, "the wish to join", |phone| {
        phone.left("calls.start").pop()
    });
    let mut entered = fixtures::call(2, &[("mira", 4)]);
    entered["channel"] = json!("hall");
    phone.done(
        &start,
        json!({"type": "joined", "call": entered, "generation": 4, "created": true}),
    );
    until(&mut phone, "the first call", |phone| {
        phone.client.call().filter(|call| call.goes_on)
    });

    at(&mut phone, "roadmap");
    phone.press("Join");
    assert_eq!(phone.title(), "Leave the other call?");
    phone.press("Join the meeting");
    let join = until(&mut phone, "the wish to join the other", |phone| {
        phone.left("meetings.join").pop()
    });
    phone.done(&join, json!({"type": "mustAsk"}));
    let call = until(&mut phone, "the refusal", |phone| {
        phone.client.call().filter(|call| call.ended.is_some())
    });
    // The phone must not give the sound and the microphone back.
    assert!(call.is_on());
    assert_eq!(call.title, "hall");
    let account = phone.account;
    phone.act(&Action::Call(account, InCall::Dismiss));
    assert!(view(&mut phone.client).shape.call);
    let call = until(&mut phone, "the first call alone", |phone| {
        phone.client.call().filter(|call| call.ended.is_none())
    });
    assert!(call.is_on());
    assert_eq!(phone.title(), "hall");
}

#[test]
fn a_transcript_is_said_before_someone_joins() {
    let mut own = meeting("roadmap", NOW.unix - MINUTE);
    own["call"] = json!("c1");
    let mut phone = planned(&[own]);
    phone.client.with_calls(id("this-app"), None, || {});
    phone.call(Client::calls_work);
    let said = |phone: &mut Phone| {
        let mut rows = view(&mut phone.client).rows.into_iter();
        rows.any(|row| row.detail.contains("isn’t written down"))
    };
    for (version, transcript) in [(1, Value::Null), (2, json!("t1"))] {
        let mut call = fixtures::call(version, &[("theo", 1)]);
        call["channel"] = json!("hall");
        call["transcript"] = transcript.clone();
        let calls = json!({"available": true, "calls": [call]});
        phone.hear(snapshot("calls", calls));
        // On the page of a meeting, and on the one before the call of a channel.
        at(&mut phone, "roadmap");
        assert_eq!(said(&mut phone), !transcript.is_null());
        phone.act(&Action::Call(phone.account, InCall::Look(id("hall"))));
        assert_eq!(said(&mut phone), !transcript.is_null());
    }
}
