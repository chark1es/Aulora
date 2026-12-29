//! Calls as the phones show them. `aulora-calls` tests the way to the server.

use super::*;
use crate::{
    calling::{Act, Call, Person, Question, STILL_TAKEN as STILL, Sound},
    fitting::Room,
};
use aulora_calls::{MakeHosts, fixtures};
use aulora_media::settings::{BackgroundEffect, CameraResolution};
use std::{
    thread::sleep,
    time::{Duration, Instant},
};

/// Mira's phone, on a server that has calls or doesn't, with these in the channel's call.
fn phone(available: bool, people: &[&str]) -> Phone {
    phone_with(None, available, people)
}

/// The same with an engine.
fn phone_with(hosts: Option<MakeHosts>, available: bool, people: &[&str]) -> Phone {
    let mut phone = Phone::new();
    let mut general = channel("general", "voice", 0);
    general["permissions"] = json!(Permissions::ALL.bits().to_string());
    phone.hear(snapshot("workspace", workspace(&[], &[general])));
    phone.client.with_calls(id("this-app"), hosts, || {});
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
    assert_eq!(labels(&view(&mut phone.client)), ["Join call", "More"]);
    let mut quiet = self::phone(true, &[]);
    quiet.act(&Action::OpenChannel(quiet.account, id("general")));
    assert_eq!(labels(&view(&mut quiet.client)), ["Call", "More"]);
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

/// Goes on until `find` has something. The engine has threads of its own.
pub(super) fn until<T>(phone: &mut Phone, what: &str, find: impl Fn(&mut Phone) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        phone.call(Client::calls_work);
        if let Some(found) = find(phone) {
            return found;
        }
        sleep(Duration::from_millis(5));
    }
    panic!("{what} never came: {:?}", phone.client.call());
}

/// The engine reads that someone joins in a thread of its own, and the app looks before that.
/// It must not close the screen of the call, nor forget that they want to be heard.
#[test]
fn whoever_joins_stays_on_the_screen_of_the_call_and_is_heard() {
    let hosts = fixtures::hosts(fixtures::Room::default());
    let mut phone = phone_with(Some(hosts), true, &[]);
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    phone.act(&Action::Call(phone.account, Act::Join(id("general"))));

    let call = phone.client.call().expect("a call");
    assert_eq!(call.state, Some("Joining…"));
    assert!(call.wants_microphone);
    assert!(view(&mut phone.client).shape.call);
    assert!(phone.client.hints().contains(&Hint::Microphone));
    // Everything that happens meanwhile looks at the call again.
    phone.call(Client::calls_work);
    assert!(view(&mut phone.client).shape.call);
    phone.call(|client, now| client.microphone(true, now));

    let start = until(&mut phone, "the wish to join", |phone| {
        let mut starts = phone.left("calls.start");
        (!starts.is_empty()).then(|| starts.remove(0))
    });
    let mut entered = fixtures::call(2, &[("mira", 4)]);
    entered["channel"] = json!("general");
    phone.done(
        &start,
        json!({"type": "joined", "call": entered, "generation": 4, "created": true}),
    );
    let call = until(&mut phone, "the own seat", |phone| {
        phone.client.call().filter(|call| !call.people.is_empty())
    });
    assert!(!call.is_muted, "they were allowed to speak");
    assert!(view(&mut phone.client).shape.call);

    phone.act(&Action::Call(phone.account, Act::Leave));
    assert!(!view(&mut phone.client).shape.call);
}

fn call() -> Call {
    Call {
        account: 1,
        turn: 1,
        title: "general".into(),
        state: None,
        since: Some(0),
        people: vec![],
        stage: vec![],
        is_muted: true,
        is_deafened: false,
        holds: false,
        is_talking: false,
        is_reduced: false,
        camera: None,
        can_float: false,
        screen: None,
        is_interrupted: false,
        wants_microphone: false,
        transcript: None,
        question: None,
        ended: None,
        goes_on: true,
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
        question: Some(Question {
            text: "Move it here?".into(),
            yes: (Act::TakeOver, "Move it here"),
            no: "Leave it there",
        }),
        goes_on: false,
        ..call.clone()
    };
    assert!(!elsewhere.is_on());
    assert_eq!(names(&elsewhere), ["Move it here", "Leave it there"]);
    assert_eq!(elsewhere.buttons()[0].0, Act::TakeOver);
    let ended = Call {
        ended: Some("The call has ended.".into()),
        goes_on: false,
        ..call.clone()
    };
    assert!(!ended.is_on());
    // They couldn't come into another one, and are still in this one. The phone must not take
    // its sound away.
    let refused = Call {
        ended: Some("A host has to let you in.".into()),
        ..call
    };
    assert!(refused.is_on());
    assert_eq!(ended.buttons(), [(Act::Dismiss, "Close")]);
}

#[test]
fn a_poor_connection_has_a_way_back_and_the_button_to_talk_stays_first() {
    let holds = Call {
        holds: true,
        is_muted: false,
        ..call()
    };
    let names = |call: &Call| {
        call.buttons()
            .iter()
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
    };
    let usual = ["Hold to talk", "Mute", "Turn sound off", "Leave call"];
    assert_eq!(names(&holds), usual);
    // An app draws new buttons for new words, and a finger is on this one.
    let talks = Call {
        is_talking: true,
        ..holds.clone()
    };
    assert_eq!(talks.buttons(), holds.buttons());
    let reduced = Call {
        is_reduced: true,
        ..call()
    };
    let last = ["Undo", "Dismiss", "Leave call"];
    assert_eq!(names(&reduced)[2..], last);
    assert!(!reduced.keeps_buttons(&call()));
}

#[test]
fn what_counts_in_calls_is_chosen_once_for_all() {
    let mut phone = phone(true, &[]);
    phone.client.with_camera();
    joins_muted(&mut phone);
    let talk = phone.row("Push to talk");
    assert_eq!((talk.check, talk.sign), (Some(false), Sign::Switch));
    phone.act(&talk.tap.unwrap().0);
    let small = phone.row("360p");
    assert_eq!((small.check, small.sign), (Some(false), Sign::One));
    phone.act(&small.tap.unwrap().0);
    assert_eq!(phone.row("360p").check, Some(true));
    assert_eq!(phone.row("720p").check, Some(false));
    for (title, before) in [("Mirror my camera", true), ("Join with camera on", false)] {
        let row = phone.row(title);
        assert_eq!((row.check, row.sign), (Some(before), Sign::Switch));
        phone.act(&row.tap.unwrap().0);
        assert_eq!(phone.row(title).check, Some(!before));
    }
    let text = kept(&mut phone).unwrap();
    // Another start.
    let mut phone = self::phone(true, &[]);
    phone.client.with_camera();
    phone.client.use_call_settings(Some(&text));
    joins_muted(&mut phone);
    assert_eq!(phone.row("Join with camera on").check, Some(true));
    let settings = phone.client.call_settings();
    assert!(settings.push_to_talk && !settings.mirror_camera);
    assert_eq!(settings.video_resolution, CameraResolution::P360);
}

#[test]
fn a_question_is_not_the_button_that_was_there_before() {
    let call = call();
    // They say something else after a tap, and are still where they were.
    let unmuted = Call {
        is_muted: false,
        is_deafened: true,
        ..call.clone()
    };
    assert!(unmuted.keeps_buttons(&call));
    let asked = Call {
        question: Some(Question {
            text: "Move it here?".into(),
            yes: (Act::TakeOver, "Move it here"),
            no: "Leave it there",
        }),
        ..call.clone()
    };
    assert!(!asked.keeps_buttons(&call));
    // Another button came between the others, and "Leave call" went down.
    let floats = Call {
        can_float: true,
        ..call.clone()
    };
    assert!(!floats.keeps_buttons(&call));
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

#[test]
fn a_call_that_rings_says_who_calls_until_someone_declines() {
    let mut phone = phone(true, &[]);
    assert_eq!(phone.client.ringing(), None);
    rings(&mut phone, "c2", 1_000);
    let ringing = phone.client.ringing().unwrap();
    assert_eq!(ringing.call, id("c2"));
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

/// What the app was told to write down, as it was the last time.
fn kept(phone: &mut Phone) -> Option<String> {
    let hints = phone.client.hints().into_iter();
    let mut texts = hints.filter_map(|hint| match hint {
        Hint::KeepCalls(text) => Some(text),
        _ => None,
    });
    texts.next_back()
}

/// The page, after it was opened, with the switch in it.
fn joins_muted(phone: &mut Phone) -> Row {
    phone.act(&Action::OpenAccount(phone.account));
    let mut home = view(&mut phone.client).rows.into_iter();
    let row = home.find(|row| row.title == "Voice and video");
    phone.act(&row.unwrap().tap.unwrap().0);
    let page = view(&mut phone.client);
    assert_eq!(page.shape.title, "Voice and video");
    let row = page.rows.into_iter().find(|row| row.title == "Join muted");
    row.unwrap()
}

#[test]
fn whoever_wants_to_join_muted_says_it_once() {
    let mut phone = phone(true, &[]);
    let row = joins_muted(&mut phone);
    assert_eq!((row.check, row.sign), (Some(false), Sign::Switch));
    phone.act(&row.tap.unwrap().0);
    let text = kept(&mut phone).unwrap();
    assert_eq!(joins_muted(&mut phone).check, Some(true));
    // Another start.
    let mut phone = Phone::new();
    phone.client.use_call_settings(Some(&text));
    assert!(phone.client.call_settings().join_muted);
    assert_eq!(kept(&mut phone), None);
}

#[test]
fn a_call_gets_its_sound_back_without_a_word_of_the_system() {
    let mut phone = camera::in_a_call(|hosts| hosts, |_| {});
    let wants = |phone: &mut Phone| {
        let hints = phone.client.hints();
        hints.contains(&Hint::TakeSound)
    };
    let interrupted = |phone: &mut Phone, is_so: bool| {
        let sound = if is_so {
            Sound::Interrupted
        } else {
            Sound::Returned
        };
        phone.call(|client, now| client.call_sound(sound, now));
        phone.until("the engine", |phone| {
            phone.client.call().unwrap().is_interrupted == is_so
        });
    };
    // Whoever opens the app in a call that has its sound isn't in the way of anything.
    phone.call(|client, now| client.shown(false, now));
    phone.call(|client, now| client.shown(true, now));
    assert!(!wants(&mut phone));
    interrupted(&mut phone, true);
    phone.call(|client, now| client.shown(false, now));
    assert!(!wants(&mut phone));
    phone.call(|client, now| client.shown(true, now));
    assert!(wants(&mut phone));
    // The phone call goes on. Nobody has asked, so nobody hears of it.
    interrupted(&mut phone, true);
    assert_ne!(view(&mut phone.client).status.as_deref(), Some(STILL));
    let first = phone.client.call().unwrap().buttons().remove(0);
    assert_eq!(first, (Act::GoOn, "Go on"));
    phone.act(&Action::Call(phone.account, Act::GoOn));
    assert!(wants(&mut phone));
    interrupted(&mut phone, true);
    assert_eq!(view(&mut phone.client).status.as_deref(), Some(STILL));
    phone.act(&Action::Call(phone.account, Act::GoOn));
    interrupted(&mut phone, false);
    let buttons = phone.client.call().unwrap().buttons();
    assert!(buttons.iter().all(|(act, _)| *act != Act::GoOn));
}

/// In points of the smallest iPhone that Aulora runs on, and of a small Android phone.
#[test]
fn the_way_out_and_the_first_person_stay_with_the_largest_letters() {
    let names = |all: &[(Act, &'static str)]| {
        let names = all.iter().map(|(_, name)| *name);
        names.collect::<Vec<_>>()
    };
    let room = Room {
        height: 580.,
        button: 52.,
        is_wide: false,
        is_large: false,
    };
    let call = Call {
        can_float: true,
        screen: Some(false),
        ..call()
    };
    let (fixed, rest) = call.placed_buttons(room);
    assert_eq!(fixed, call.buttons());
    assert!(rest.is_empty());
    let large = Room {
        button: 84.,
        is_large: true,
        ..room
    };
    let (fixed, rest) = call.placed_buttons(large);
    assert_eq!(names(&fixed), ["Unmute", "Leave call"]);
    assert_eq!(
        names(&rest),
        ["Turn sound off", "Small window", "Share screen"]
    );
    // Many buttons are too much for a short window with usual letters too, but not in a row.
    let short = Room {
        height: 300.,
        ..room
    };
    assert_eq!(call.placed_buttons(short).0.len(), 2);
    let sideways = Room {
        is_wide: true,
        ..short
    };
    assert_eq!(call.placed_buttons(sideways).0.len(), 5);
    // What is needed in a hurry is another one now.
    let holds = Call {
        holds: true,
        ..call.clone()
    };
    let (fixed, _) = holds.placed_buttons(large);
    assert_eq!(names(&fixed), ["Hold to talk", "Leave call"]);
    let quiet = Call {
        is_interrupted: true,
        ..holds
    };
    let (fixed, _) = quiet.placed_buttons(large);
    assert_eq!(names(&fixed), ["Go on", "Leave call"]);
    // Both answers to a question stay, however large they are.
    let asks = Call {
        question: Some(Question {
            text: "Move it here?".into(),
            yes: (Act::TakeOver, "Move it here"),
            no: "Leave it there",
        }),
        ..call
    };
    assert_eq!(asks.placed_buttons(large).0.len(), 2);
}

#[test]
fn a_file_that_cannot_be_read_still_hides_the_room() {
    let mut phone = Phone::new();
    let effect = |phone: &Phone| phone.client.call_settings().background_effect;
    phone.client.use_call_settings(None);
    assert_eq!(effect(&phone), BackgroundEffect::None);
    phone.client.use_call_settings(Some(""));
    assert_eq!(effect(&phone), BackgroundEffect::Blur);
}

#[test]
fn choices_of_1x_count_once_and_replace_nothing_new() {
    let old = json!({
        "format": "aulora-choices-handoff", "version": 1,
        "voice": {"joinMuted": true, "backgroundEffect": "blur"},
    });
    let old = old.to_string();
    let mut phone = Phone::new();
    assert!(!phone.client.calls_from_1x(Some(&old)));
    assert!(phone.client.call_settings().join_muted);
    // It is on the disk from the next start on, and then nobody reads the old file again.
    let text = kept(&mut phone).unwrap();
    let mut phone = Phone::new();
    phone.client.use_call_settings(Some(&text));
    assert!(phone.client.calls_from_1x(Some("")));
    assert!(phone.client.call_settings().join_muted);
    assert_eq!(kept(&mut phone), None);

    // Somebody was faster. What hides their room comes along all the same.
    let mut phone = Phone::new();
    phone.act(&Action::Call(phone.account, Act::JoinMuted(false)));
    assert!(!phone.client.calls_from_1x(Some(&old)));
    let settings = phone.client.call_settings();
    assert!(!settings.join_muted);
    assert_eq!(settings.background_effect, BackgroundEffect::Blur);
}

#[test]
fn someone_sees_who_is_in_a_call_before_they_join() {
    let mut phone = phone(true, &["theo", "ana"]);
    // From the list it takes one tap to see them, and another one to join.
    phone.press("general");
    let page = view(&mut phone.client);
    assert_eq!(page.shape.title, "general");
    assert_eq!(labels(&page), ["Join"]);
    let titles: Vec<_> = page.rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles[1], "In the call, 2 people");
    assert_eq!(titles[4..], ["Conversation", "Joining", "Join muted"]);
    // The messages are there too, and nobody comes back to this page over that.
    phone.press("Conversation");
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    phone.press("Join call");
    phone.press("Conversation");
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Ridgeline");
    phone.press("general");
    // It counts for this call too, and nobody has joined over that.
    phone.press("Join muted");
    assert!(phone.client.call_settings().join_muted);
    assert_eq!(phone.client.call(), None);
    // Whoever loses the right to it while they look has no way in any more.
    let mut general = channel("general", "voice", 0);
    general["permissions"] = json!(Permissions::NONE);
    phone.may(&[], &[general]);
    let page = view(&mut phone.client);
    assert!(labels(&page).is_empty());
    assert_eq!(
        page.status.unwrap(),
        "You’re not allowed to join calls here."
    );
}

#[test]
fn nobody_in_a_call_is_said_too_and_a_person_is_called_at_once() {
    let mut phone = phone(true, &[]);
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    phone.press("Call");
    assert_eq!(
        phone.row("Nobody is in the call yet").detail,
        "Join to start one"
    );
    let theo = direct("theo-dm", &["mira", "theo"]);
    phone.may(&[], &[theo]);
    let call = phone.client.call_button(phone.account, &id("theo-dm"));
    let act = Act::Join(id("theo-dm"));
    assert_eq!(call.unwrap().action, Action::Call(phone.account, act));
}
