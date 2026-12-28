//! Notices, from the question whether someone wants them to the message that one leads to.

use std::{
    cell::RefCell,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use aulora_api::notifications::PushTarget;
use aulora_calls::{
    MakeHosts,
    fixtures::{Room as Seats, hosts},
};
use aulora_client_notices::{Cue, Notice, Outcome, Place};

use super::*;
use crate::{
    alerts::{Alert, Allowed},
    apart::{Apart, Ledgers},
    calling::Act,
};

fn target() -> PushTarget {
    PushTarget::Ios {
        token: "made-up".into(),
    }
}

fn place(channel: &str, message: &str) -> Place {
    Place::Channel {
        channel: id(channel),
        message: Some(id(message)),
    }
}

/// What the server says to a question or a request.
fn answer(path: &str, body: &Value, relay: bool) -> Option<Value> {
    let name = path.rsplit('/').next().unwrap();
    Some(match name {
        "notifications.push" => json!({"webKey": null, "relay": relay, "server": "ridge"}),
        "device" => json!({"device": "phone-1"}),
        "notifications.preferences" => json!({"workspace": {}, "dnd": "broadcasts",
            "noReviews": false, "noConnections": false, "channels": [], "next": null}),
        "people.status" => json!({"choice": "automatic",
            "presence": {"user": "mira", "status": "online", "text": null, "version": 1}}),
        "chat.unread" => json!([{"channel": "general", "read": 0, "unread": 0, "mentions": 0,
            "massMentions": 0, "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": 1}]),
        "chat.threads" => json!({"items": [], "next": null}),
        "connections.list" => json!([]),
        "people.by_id" => json!([person("theo", "Theo Park", None)]),
        // The push `w5` is about the message `m5`.
        "notifications.wake" => {
            let wake = body["wake"].as_str()?;
            json!({"wake": wake, "kind": "message", "subject": wake.replace('w', "m"),
                "channel": "general", "at": NOW.unix})
        }
        "chat.messages" => {
            let own = body["messages"][0].as_str()?;
            json!([message(own[1..].parse().ok()?, "theo")])
        }
        _ => return None,
    })
}

impl Phone {
    /// With notices switched on, and nobody asked for them yet.
    pub(super) fn noticing(relay: bool, kept: Option<&str>) -> Self {
        let mut this = Self::new();
        this.client.use_notices(kept, 0);
        this.call(|client, now| client.allowed(Allowed::NotAsked, now));
        this.serve(relay);
        this
    }

    /// The server answers until nobody asks any more. Commands stay, for `left`.
    pub(super) fn serve(&mut self, relay: bool) -> Vec<(String, Value)> {
        let mut all = vec![];
        loop {
            let out = std::mem::take(&mut self.out);
            let asked: Vec<(u64, String, Value)> = sent(&out)
                .into_iter()
                .map(|(ticket, path, body)| (ticket, path.to_owned(), body))
                .collect();
            let rest = out
                .into_iter()
                .filter(|one| !matches!(one, Do::Send { .. }));
            self.out.extend(rest);
            if asked.is_empty() {
                return all;
            }
            for (ticket, path, body) in asked {
                let event = match answer(&path, &body, relay) {
                    Some(answer) => reply(ticket, 200, answer),
                    None => {
                        let gone = json!({"code": "notFound", "message": "Not here."});
                        reply(ticket, 404, gone)
                    }
                };
                all.push((path, body));
                self.call(|client, now| client.handle(event, now));
            }
        }
    }

    fn allow(&mut self) {
        self.call(|client, now| client.allowed(Allowed::Yes, now));
        self.call(|client, now| client.reachable_at(Some(target()), now));
        self.serve(true);
        self.client.alerts();
    }

    fn push(&mut self, wake: &str) -> Vec<Alert> {
        self.call(|client, now| client.woken("ridge", Some(id(wake)), now));
        self.serve(true);
        self.client.alerts()
    }

    /// The rows before the first group of channels.
    fn above(&mut self) -> Vec<String> {
        let rows = view(&mut self.client).rows.into_iter();
        let rows = rows.take_while(|row| !row.is_heading);
        rows.map(|row| row.title).collect()
    }
}

fn kept(alerts: &[Alert]) -> Option<&str> {
    alerts.iter().rev().find_map(|alert| match alert {
        Alert::Keep(text) => Some(text.as_str()),
        _ => None,
    })
}

fn shown(alerts: &[Alert]) -> Vec<&Notice> {
    let shown = alerts.iter().filter_map(|alert| match alert {
        Alert::Show(notice) => Some(&**notice),
        _ => None,
    });
    shown.collect()
}

#[test]
fn nobody_is_asked_if_no_server_can_wake_the_phone() {
    let mut phone = Phone::noticing(false, None);
    assert_eq!(
        phone.above(),
        ["For you", "Threads", "Drive", "Members", "New conversation"]
    );
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let asks = |alert: &Alert| matches!(alert, Alert::FindAddress | Alert::AskPermission);
    assert!(!phone.client.alerts().iter().any(asks));
}

#[test]
fn someone_turns_notices_on_and_off_again() {
    let mut phone = Phone::noticing(true, None);
    assert_eq!(
        phone.above(),
        [
            "Turn on notifications",
            "Not now",
            "For you",
            "Threads",
            "Drive",
            "Members",
            "New conversation"
        ]
    );
    phone.act(&Action::AllowNotices);
    assert!(phone.client.alerts().contains(&Alert::AskPermission));
    // Only now does Apple hear of this phone, and then the server.
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    assert_eq!(
        phone.above(),
        ["For you", "Threads", "Drive", "Members", "New conversation"]
    );
    assert_eq!(phone.client.alerts(), [Alert::FindAddress]);
    phone.call(|client, now| client.reachable_at(Some(target()), now));
    let asked = phone.serve(true);
    let body = json!({"platform": "android", "target": {"type": "ios", "token": "made-up"}});
    assert_eq!(asked, [("/v2/push/device".to_owned(), body)]);
    let alerts = phone.client.alerts();
    assert!(kept(&alerts).unwrap().contains("phone-1"), "{alerts:?}");

    let mut settings = phone.client.notice_settings().unwrap().clone();
    settings.on = false;
    phone.call(|client, now| client.set_notices(settings, now));
    let ends = phone.left("notifications.revoke_device");
    assert_eq!(ends[0]["args"], json!({"device": "phone-1"}));
    assert!(phone.client.alerts().contains(&Alert::DropAddress));
    phone.done(&ends[0], Value::Null);
    let alerts = phone.client.alerts();
    assert!(!kept(&alerts).unwrap().contains("phone-1"), "{alerts:?}");
}

#[test]
fn a_phone_that_nobody_can_find_is_looked_for_again_later() {
    let mut phone = Phone::noticing(true, None);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let count = |alerts: &[Alert]| {
        let asks = alerts.iter().filter(|alert| **alert == Alert::FindAddress);
        asks.count()
    };
    assert_eq!(count(&phone.client.alerts()), 1);
    phone.call(|client, now| client.reachable_at(None, now));
    assert_eq!(count(&phone.client.alerts()), 0);
    phone.pass(29_000);
    assert_eq!(count(&phone.client.alerts()), 0);
    phone.pass(1_000);
    assert_eq!(count(&phone.client.alerts()), 1);
}

#[test]
fn whoever_says_not_now_is_left_alone_after_a_restart_too() {
    let mut phone = Phone::noticing(true, None);
    phone.act(&Action::NoNotices);
    assert_eq!(
        phone.above(),
        ["For you", "Threads", "Drive", "Members", "New conversation"]
    );
    let alerts = phone.client.alerts();
    let mut again = Phone::noticing(true, Some(kept(&alerts).unwrap()));
    assert_eq!(
        again.above(),
        ["For you", "Threads", "Drive", "Members", "New conversation"]
    );
    // The settings still lead to it. After a no, only the system's own ones help.
    again.call(|client, now| client.allowed(Allowed::No, now));
    again.client.alerts();
    again.act(&Action::AllowNotices);
    assert_eq!(again.client.alerts(), [Alert::OpenSettings]);
}

#[test]
fn a_push_is_shown_once_and_leads_to_its_message() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    let alerts = phone.push("w5");
    let notices = shown(&alerts);
    assert_eq!(notices.len(), 1, "{alerts:?}");
    let own = notices[0].clone();
    assert_eq!(
        (own.title.as_str(), own.body.as_str()),
        ("Theo Park in #general", "text 5")
    );
    let done = |alert: &Alert| matches!(alert, Alert::Done(_, Outcome::Shown(_)));
    assert!(alerts.iter().any(done));
    // The same push again changes nothing.
    assert_eq!(
        phone.push("w5"),
        [Alert::Done(Some(id("w5")), Outcome::Nothing)]
    );

    phone.call(|client, now| client.tapped(&own.id, None, now));
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert!(phone.client.alerts().contains(&Alert::Hide(own.id)));
    // Someone reads this conversation now, so nothing more comes for it.
    assert!(shown(&phone.push("w6")).is_empty());
    // With the app put away it does.
    phone.call(|client, now| client.shown(false, now));
    assert_eq!(shown(&phone.push("w7")).len(), 1);
}

#[test]
fn whoever_opens_an_entry_has_seen_it() {
    let mut phone = Phone::noticing(true, None);
    let entry = json!({"id": "e1", "kind": "missedCall", "subject": "c1", "channel": "general",
        "deed": "missed", "by": "theo", "at": NOW.unix, "seen": false, "count": 3});
    phone.hear(snapshot("for_you:mira", json!({"entries": [entry]})));
    phone.pass(1_000);
    phone.serve(true);
    phone.act(&Action::OpenForYou(phone.account));
    let shown = view(&mut phone.client);
    assert_eq!(shown.rows[0].title, "3 missed calls from Theo Park");
    assert!(shown.rows[0].badge.is_some());
    let (open, _) = shown.rows[0].tap.clone().expect("a way to it");
    phone.act(&open);
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    let sent = phone.left("notifications.see_for_you");
    assert_eq!(
        sent[0]["args"],
        json!({"entries": ["e1"], "until": NOW.unix})
    );
}

#[test]
fn a_touch_that_starts_the_app_leads_to_the_message() {
    let start = |id: &str| {
        let device = Device {
            name: "iPhone".into(),
            platform: "ios".into(),
        };
        let (mut client, _) = Client::new(device, chance(), AUTHORITY);
        client.use_notices(None, 0);
        client.shown(true, NOW);
        // The accounts aren't here yet, and neither is the store.
        assert!(
            client
                .tapped(id, Some(place("general", "m5")), NOW)
                .is_empty()
        );
        let saved = Saved {
            accounts: vec![super::super::kept("mira")],
            visit: None,
        };
        client.handle(Event::Recalled(Ok(saved)), NOW);
        client
    };
    let mut client = start("chat.example.org/mira/message:m5");
    let room = view(&mut client).shape.room.expect("the conversation");
    assert_eq!(room.channel, id("general"));
    // Nobody is signed in to this account here, whatever came along with the notice.
    let mut client = start("chat.example.org/theo/message:m5");
    assert_eq!(view(&mut client).shape.room, None);
}

#[test]
fn a_text_that_the_system_showed_leads_there_too() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.act(&Action::Switch);
    phone.call(|client, now| client.tapped_push("ridge", Some(id("w5")), now));
    phone.serve(true);
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert!(shown(&phone.client.alerts()).is_empty());
}

#[test]
fn a_call_can_be_declined_while_the_app_is_closed() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.call(|client, now| client.shown(false, now));
    phone.out.clear();
    let ring = "chat.example.org/mira/ring:c1";
    let place = Place::Call {
        call: id("c1"),
        channel: Some(id("general")),
    };
    phone.call(|client, now| client.declined(ring, Some(place.clone()), now));
    assert!(phone.client.alerts().contains(&Alert::Hide(ring.into())));
    let sent = phone.left("calls.decline");
    assert_eq!(sent[0]["args"], json!({"call": "c1"}));
    phone.done(&sent[0], Value::Null);
    // Nobody can decline for someone who isn't signed in here.
    phone.out.clear();
    let other = "chat.example.org/theo/ring:c1";
    phone.call(|client, now| client.declined(other, Some(place), now));
    assert!(phone.left("calls.decline").is_empty());
}

/// Mira has allowed notices, is at the list of channels, and Theo calls.
fn called(hosts: Option<MakeHosts>) -> Phone {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.client.with_calls(id("phone-1"), hosts, || {});
    phone.call(Client::calls_work);
    phone.hear(snapshot("calls", json!({"available": true, "calls": []})));
    phone.client.alerts();
    let call = json!({
        "id": "c1", "channel": "general", "kind": "voice", "status": "ringing",
        "initiator": "theo", "version": 1, "room": 1, "startedAt": 0, "ringing": ["mira"],
        "sharer": null, "participants": [], "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
        "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 0,
    });
    phone.tell("calls", "call", json!({"id": "c1", "call": call}));
    phone.serve(true);
    phone
}

/// The sound of each notice that the system gets now.
fn cues(phone: &mut Phone) -> Vec<Option<Cue>> {
    let alerts = phone.client.alerts();
    shown(&alerts).iter().map(|notice| notice.cue).collect()
}

#[test]
fn a_call_rings_in_the_app_or_in_its_notice() {
    let mut phone = called(None);
    assert!(phone.client.ringing().is_some());
    assert_eq!(cues(&mut phone), [None]);
    // Someone goes to another app while it rings, and comes back.
    phone.call(|client, now| client.shown(false, now));
    assert!(!phone.client.ringing().unwrap().makes_sound);
    assert_eq!(cues(&mut phone), [Some(Cue::Ring)]);
    phone.pass(1_000);
    assert!(cues(&mut phone).is_empty());
    phone.call(|client, now| client.shown(true, now));
    let alerts = phone.client.alerts();
    let ring = shown(&alerts)[0].clone();
    // The one that rings goes first, or Android may repeat its sound.
    let quiet = [Alert::Hide(ring.id.clone()), Alert::Show(Box::new(ring))];
    assert!(alerts.windows(2).any(|two| two == quiet), "{alerts:?}");
    assert_eq!(shown(&alerts)[0].cue, None);
    // It isn't forgotten over that.
    phone.call(|client, now| client.shown(false, now));
    assert_eq!(cues(&mut phone), [Some(Cue::Ring)]);
    phone.call(|client, now| client.shown(true, now));
    // Once it is over, nothing begins again.
    phone.call(|client, now| client.shown(false, now));
    phone.client.alerts();
    phone.pass(60_000);
    assert!(cues(&mut phone).is_empty());
}

/// Goes on until Mira is in a call or isn't, for the engine too, which has threads of its own.
fn in_call(phone: &mut Phone, wanted: bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while phone.client.call().is_some_and(|call| call.is_on()) != wanted
        || (wanted && phone.left("calls.start").is_empty())
    {
        assert!(Instant::now() < end, "the engine never got there");
        thread::sleep(Duration::from_millis(5));
        phone.call(Client::calls_work);
    }
    // The engine can have got there before the first look. It then wakes the app, as `wake` does.
    phone.call(Client::calls_work);
}

#[test]
fn a_second_call_rings_only_after_the_first() {
    for in_front in [true, false] {
        let mut phone = called(Some(hosts(Seats::default())));
        let number = phone.account;
        phone.act(&Action::Call(number, Act::Join(id("hall"))));
        in_call(&mut phone, true);
        phone.client.alerts();
        phone.call(|client, now| client.shown(in_front, now));
        // There is no sound, neither on the card nor in the notice.
        phone.pass(4_000);
        assert!(!phone.client.ringing().unwrap().makes_sound);
        assert!(cues(&mut phone).iter().all(Option::is_none));
        // Whoever leaves the first one can hear the second, where they are.
        phone.act(&Action::Call(number, Act::Leave));
        in_call(&mut phone, false);
        assert_eq!(phone.client.ringing().unwrap().makes_sound, in_front);
        let heard = cues(&mut phone).contains(&Some(Cue::Ring));
        assert_eq!(heard, !in_front);
    }
}

#[test]
fn whoever_wants_no_ringtone_has_none_in_the_app_either() {
    let mut phone = called(None);
    // By then the app doesn't wait any more for what the server says about that.
    phone.pass(4_000);
    assert!(phone.client.ringing().unwrap().makes_sound);
    let mut settings = phone.client.notice_settings().unwrap().clone();
    settings.sounds.ring = false;
    phone.call(|client, now| client.set_notices(settings, now));
    assert!(!phone.client.ringing().unwrap().makes_sound);
}

#[test]
fn whoever_answers_a_call_gets_to_its_channel() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.act(&Action::Switch);
    let place = Place::Call {
        call: id("c1"),
        channel: Some(id("general")),
    };
    let ring = "chat.example.org/mira/ring:c1";
    phone.call(|client, now| client.answered(ring, Some(place), now));
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
}

#[test]
fn someone_can_try_what_a_notice_is_like() {
    let mut phone = Phone::noticing(true, None);
    phone.client.alerts();
    phone.act(&Action::TryNotice(Cue::Mention));
    let alerts = phone.client.alerts();
    let own = shown(&alerts)[0].clone();
    assert_eq!(own.cue, Some(Cue::Mention));
    // A touch on it leads nowhere.
    let before = view(&mut phone.client);
    phone.call(|client, now| client.tapped(&own.id, Some(own.place), now));
    assert_eq!(view(&mut phone.client), before);
}

#[test]
fn a_push_waits_for_the_accounts() {
    let device = Device {
        name: "Pixel 8".into(),
        platform: "android".into(),
    };
    let (mut client, _) = Client::new(device, chance(), AUTHORITY);
    client.use_notices(None, 0);
    assert!(client.woken("ridge", Some(id("w5")), NOW).is_empty());
    assert!(client.alerts().is_empty());
    // Nobody is signed in any more.
    client.handle(Event::Recalled(Ok(Saved::default())), NOW);
    let done = Alert::Done(Some(id("w5")), Outcome::Nothing);
    assert!(client.alerts().contains(&done));
}

/// The files that the app and the process for pushes leave each other.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<BTreeMap<String, [String; 2]>>>);

impl Ledgers for Shared {
    fn read(&self, owner: &str) -> [String; 2] {
        self.0.borrow().get(owner).cloned().unwrap_or_default()
    }

    fn write(&self, owner: &str, text: &str) {
        let mut all = self.0.borrow_mut();
        text.clone_into(&mut all.entry(owner.to_owned()).or_default()[1]);
    }
}

/// iOS starts the process for this push. `there` says whether the server answers.
fn beside(kept: &str, files: &Shared, wake: &str, there: bool) -> Outcome {
    let device = Device {
        name: "iPhone".into(),
        platform: "ios".into(),
    };
    let push = ("ridge", Some(id(wake)));
    let own = (device, chance());
    let (mut apart, first) = Apart::new(own, (kept, 0), files.clone(), push, NOW);
    assert!(matches!(first[..], [Do::Recall]));
    let saved = Saved {
        accounts: vec![super::super::kept("mira")],
        visit: None,
    };
    let mut out = apart.handle(Event::Recalled(Ok(saved)), NOW);
    for _ in 0..20 {
        if let Some(outcome) = apart.outcome() {
            return outcome;
        }
        let asked = sent(&out).into_iter();
        let events: Vec<Event> = asked
            .map(|(ticket, path, body)| match answer(path, &body, true) {
                Some(answer) if there => reply(ticket, 200, answer),
                _ => silence(ticket),
            })
            .collect();
        // It has no window, so it opens no connection that stays.
        let live = |one: &Do| matches!(one, Do::Open { .. } | Do::Frame { .. });
        assert!(!out.iter().any(live));
        out = events
            .into_iter()
            .flat_map(|event| apart.handle(event, NOW))
            .collect();
    }
    panic!("nothing came of the push");
}

#[test]
fn a_process_beside_the_app_says_what_a_push_is_about() {
    let files = Shared::default();
    let Outcome::Shown(notice) = beside("{}", &files, "w5", true) else {
        panic!("it wasn’t shown")
    };
    // It doesn't know the channel, and the person who wrote it does.
    assert_eq!(
        (notice.title.as_str(), notice.body.as_str()),
        ("Theo Park", "text 5")
    );
    assert_eq!(notice.place, place("general", "m5"));
    // It remembers that, and so does the next one.
    assert_eq!(beside("{}", &files, "w5", true), Outcome::Nothing);
    assert_eq!(beside("{}", &files, "w6", false), Outcome::Unreachable);
    // Nobody finds what somebody wrote in these files.
    let all = files.0.borrow();
    let own = all.values().next().expect("a file");
    assert!(
        own[1].contains("m5") && !own[1].contains("text 5"),
        "{own:?}"
    );
}

#[test]
fn a_process_beside_the_app_keeps_to_what_someone_chose() {
    let kept = |change: &str| format!(r#"{{"settings":{{{change}}}}}"#);
    let files = Shared::default();
    let off = kept(r#""on":false"#);
    assert_eq!(beside(&off, &files, "w5", true), Outcome::Nothing);
    let paused = kept(&format!(r#""pausedUntil":{}"#, NOW.unix + 60_000));
    assert_eq!(beside(&paused, &files, "w6", true), Outcome::Nothing);
    let quiet = kept(r#""content":"nothing""#);
    let Outcome::Shown(notice) = beside(&quiet, &files, "w7", true) else {
        panic!("it wasn’t shown")
    };
    assert!(!format!("{notice:?}").contains("text 7"));
}
