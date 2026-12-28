//! Calls, as far as they can be seen without an engine. `aulora-calls` tests the rest.

use super::*;
use crate::calling::{Act, Call, Person};

/// Mira's phone, on a server that has calls or doesn't, with these in the channel's call.
fn phone(available: bool, people: &[&str]) -> Phone {
    let mut phone = Phone::new();
    let mut general = channel("general", "voice", 0);
    general["permissions"] = json!(Permissions::ALL.bits().to_string());
    phone.hear(snapshot("workspace", workspace(&[], &[general])));
    phone.client.with_calls(id("phone-1"), None, || {});
    phone.call(Client::calls_work);
    let people = people.iter().map(|user| {
        json!({"user": user, "generation": 1, "identity": format!("seat-{user}"), "guest": null,
            "joinedAt": 0, "silenced": false, "client": null, "rights": null,
            "media": {"muted": false, "deafened": false, "camera": false, "sharing": false}})
    });
    let people: Vec<Value> = people.collect();
    let call = json!({
        "id": "c1", "channel": "general", "kind": "voice", "status": "active",
        "initiator": "theo", "version": 1, "room": 1, "startedAt": 0, "ringing": [],
        "sharer": null, "participants": people, "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
        "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 0,
    });
    let calls = if people.is_empty() {
        json!([])
    } else {
        json!([call])
    };
    phone.hear(snapshot(
        "calls",
        json!({"available": available, "calls": calls}),
    ));
    phone
}

fn labels(view: &View) -> Vec<&str> {
    let buttons = view.shape.buttons.iter();
    buttons.map(|button| button.label.as_str()).collect()
}

#[test]
fn a_channel_says_who_is_in_its_call_and_has_a_button_for_it() {
    let mut phone = phone(true, &["theo", "ana"]);
    let rows = view(&mut phone.client).rows;
    let general = rows.iter().find(|row| row.title == "general").unwrap();
    assert!(
        general.detail.starts_with("2 people in a call"),
        "{}",
        general.detail
    );
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    assert_eq!(labels(&view(&mut phone.client)), ["Join call"]);
    let mut quiet = self::phone(true, &[]);
    quiet.act(&Action::OpenChannel(quiet.account, id("general")));
    assert_eq!(labels(&view(&mut quiet.client)), ["Call"]);
}

#[test]
fn whoever_can_not_call_is_told_why() {
    // This build has no engine, or this server no calls.
    for available in [true, false] {
        let mut phone = phone(available, &[]);
        phone.act(&Action::OpenChannel(phone.account, id("general")));
        let act = Act::Join(id("general"));
        phone.act(&Action::Call(phone.account, act));
        let said = view(&mut phone.client).status.unwrap();
        let why = if available {
            "This version"
        } else {
            "Calls aren"
        };
        assert!(said.starts_with(why), "{said}");
        assert_eq!(phone.client.call(), None);
        // Nobody is asked for the microphone for nothing.
        assert!(!phone.client.hints().contains(&Hint::Microphone));
    }
}

fn call() -> Call {
    Call {
        account: 1,
        title: "general".into(),
        state: None,
        since: Some(0),
        people: vec![],
        stage: vec![],
        is_muted: true,
        is_deafened: false,
        is_interrupted: false,
        wants_microphone: false,
        transcript: None,
        question: None,
        ended: None,
        outputs: vec![],
        output: None,
    }
}

#[test]
fn a_call_says_how_it_is_and_what_can_be_done() {
    let call = call();
    assert_eq!(call.line(), "general. Muted");
    let names = |call: &Call| {
        call.buttons()
            .iter()
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&call), ["Unmute", "Turn sound off", "Leave call"]);
    let elsewhere = Call {
        question: Some("Move it here?"),
        ..call.clone()
    };
    assert!(!elsewhere.is_on());
    assert_eq!(elsewhere.buttons()[0].0, Act::TakeOver);
    let ended = Call {
        ended: Some("The call has ended.".into()),
        ..call
    };
    assert_eq!(ended.buttons(), [(Act::Dismiss, "Close")]);
}

#[test]
fn who_speaks_is_not_read_out_all_the_time() {
    let mut theo = Person {
        seat: "s1".into(),
        name: "Theo Park".into(),
        is_guest: false,
        is_self: false,
        is_speaking: false,
        is_muted: true,
        detail: "muted".into(),
    };
    assert_eq!(theo.spoken(), "Theo Park, muted");
    let quiet = theo.spoken();
    theo.is_speaking = true;
    assert_eq!(theo.spoken(), quiet);
}

/// Theo calls Mira, `ago` milliseconds before now.
fn rings(phone: &mut Phone, id: &str, ago: i64) {
    let call = json!({
        "id": id, "channel": "general", "kind": "voice", "status": "ringing",
        "initiator": "theo", "version": 1, "room": 1, "startedAt": 0, "ringing": ["mira"],
        "sharer": null, "participants": [], "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
        "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": ago,
    });
    phone.hear(snapshot(
        "calls",
        json!({"available": true, "calls": [call]}),
    ));
}

fn mira(phone: &Phone) -> String {
    lasting(phone.client.accounts.account(phone.account).unwrap())
}

#[test]
fn a_call_that_rings_says_who_calls_until_someone_declines() {
    let mut phone = phone(true, &[]);
    assert_eq!(phone.client.ringing(), None);
    rings(&mut phone, "c2", 1_000);
    let ringing = phone.client.ringing().unwrap();
    assert_eq!(
        (ringing.name.clone(), ringing.call.clone()),
        (mira(&phone), id("c2"))
    );
    assert_eq!(ringing.text, "general");
    // Somebody has to look again, because nobody says when the time is over.
    let wake = phone.client.wake().unwrap();
    assert!(wake <= phone.ticks + 1_000, "{wake}");
    let labels: Vec<_> = ringing
        .buttons
        .iter()
        .map(|one| one.label.as_str())
        .collect();
    assert_eq!(labels, ["Answer", "Decline"]);
    assert!(ringing.buttons[1].is_danger);
    phone.act(&ringing.buttons[1].action);
    assert_eq!(phone.client.ringing(), None);
    assert_eq!(
        phone.left("calls.decline")[0]["args"],
        json!({"call": "c2"})
    );
}

#[test]
fn nothing_rings_behind_another_app_and_the_time_ends() {
    let mut phone = phone(true, &[]);
    rings(&mut phone, "c2", 1_000);
    phone.call(|client, now| client.shown(false, now));
    assert!(!phone.client.ringing().unwrap().makes_sound);
    phone.pass(60_000);
    assert_eq!(phone.client.ringing(), None);
}

#[test]
fn a_choice_from_a_notice_waits_for_the_calls() {
    let mut phone = Phone::new();
    phone.client.with_calls(id("phone-1"), None, || {});
    phone.call(Client::calls_work);
    let name = mira(&phone);
    phone.call(|client, now| client.decline(&name, &id("c2"), now));
    assert!(phone.left("calls.decline").is_empty());
    rings(&mut phone, "c2", 1_000);
    assert_eq!(phone.left("calls.decline").len(), 1);
    // Once is enough.
    rings(&mut phone, "c2", 1_000);
    assert_eq!(phone.left("calls.decline").len(), 1);
}

#[test]
fn whoever_answers_too_late_is_told() {
    let mut phone = phone(true, &[]);
    let name = mira(&phone);
    phone.call(|client, now| client.answer(&name, &id("gone"), now));
    assert_eq!(status(&mut phone.client), "That call is over.");
}
