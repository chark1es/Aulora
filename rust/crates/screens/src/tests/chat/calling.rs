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
