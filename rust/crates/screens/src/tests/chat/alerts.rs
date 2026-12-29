//! Notices, from the question whether someone wants them to the message that one leads to.

use std::{
    cell::RefCell,
    fs, io,
    path::PathBuf,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use aulora_account::Timer;
use aulora_api::notifications::{PushKeys, PushTarget};
use aulora_calls::{
    MakeHosts,
    fixtures::{Room as Seats, hosts},
};
use aulora_client_notices::{Content, Cue, Notice, Outcome, Place};

use super::*;
use crate::{
    account,
    alerts::{Alert, Allowed, KeptFile, is_left_over},
    apart::{Apart, Ledgers},
    calling::Act,
    unified::{Distributor, Push, Registration, Said, Wakers, read_push, registration},
};

thread_local! {
    /// How the server proves to push services who it is.
    static WEB_KEY: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    /// The message that was read on another device.
    static OVER: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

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
        "notifications.push" => {
            json!({"webKey": WEB_KEY.get(), "relay": relay, "unifiedPush": true,
            "server": "ridge"})
        }
        // Each account has a device of its own, also on one phone.
        "device" => {
            let others = body["beside"].as_array().map_or(0, Vec::len);
            json!({"device": format!("phone-{}", others + 1)})
        }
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
        "notifications.seen" => {
            let over = OVER.get().into_iter();
            json!(
                over.map(|own| json!({"kind": "message", "subject": own}))
                    .collect::<Vec<_>>()
            )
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

impl Phone {
    /// Mira and Theo are both signed in at one server, and connected.
    fn with_two() -> Self {
        let accounts = vec![super::super::kept("mira"), super::super::kept("theo")];
        let (client, out) = started(Ok(Saved {
            accounts,
            visit: None,
        }));
        let mut this = Self::before(client, &out, BTreeMap::new());
        let sockets = out.iter().filter_map(|one| match one {
            Do::Open { socket, .. } => Some(*socket),
            _ => None,
        });
        let sockets: Vec<u64> = sockets.collect();
        this.settle(out);
        for (name, socket) in ["mira", "theo"].into_iter().zip(sockets) {
            this.socket = socket;
            this.hear(Server::Welcome {
                epoch: NOW.unix,
                user: id(name),
                session: id("s1"),
            });
            this.hear(snapshot(&format!("user:{name}"), user(true, &[], false)));
            this.hear(snapshot("workspace", workspace(&[], &[])));
        }
        this.client.use_notices(None, 0);
        this.call(|client, now| client.allowed(Allowed::Yes, now));
        this.serve(true);
        this
    }

    fn found(&mut self) {
        self.call(|client, now| client.reachable_at(Some(target()), now));
    }
}

/// What the server gets, with the devices of the other accounts on this phone.
fn registered(beside: &[&str]) -> (String, Value) {
    let mut body = json!({"platform": "android", "target": {"type": "ios", "token": "made-up"}});
    if !beside.is_empty() {
        body["beside"] = json!(beside);
    }
    ("/v2/push/device".to_owned(), body)
}

#[test]
fn two_accounts_at_one_server_share_the_phone() {
    let mut phone = Phone::with_two();
    phone.found();
    // One after the other, so that the second can name the first.
    let asked = |phone: &Phone| {
        let all = sent(&phone.out).into_iter();
        all.filter(|(_, path, _)| *path == "/v2/push/device")
            .count()
    };
    assert_eq!(asked(&phone), 1);
    assert_eq!(
        phone.devices(true),
        [registered(&[]), registered(&["phone-1"])]
    );
    phone.pass(1_000);
    assert!(phone.devices(true).is_empty());

    // Mira leaves this phone, and nobody knows whether the server hears of it. So Theo says who
    // is still here.
    let mira = phone.account;
    phone.act(&Action::SignOut(mira));
    assert_eq!(phone.devices(true), [registered(&[])]);
    phone.pass(1_000);
    assert!(phone.devices(true).is_empty());
}

#[test]
fn whoever_leaves_while_another_registers_is_not_named_for_good() {
    let mut phone = Phone::with_two();
    phone.found();
    let register = |phone: &mut Phone| {
        let all = std::mem::take(&mut phone.out);
        let own = sent(&all).into_iter();
        let mut own = own.filter(|(_, path, _)| *path == "/v2/push/device");
        let (ticket, _, body) = own.next().expect("a registration");
        (ticket, body)
    };
    let (first, _) = register(&mut phone);
    phone.call(|client, now| client.handle(reply(first, 200, json!({"device": "phone-1"})), now));
    let (second, body) = register(&mut phone);
    assert_eq!(body["beside"], json!(["phone-1"]));
    let mira = phone.account;
    phone.act(&Action::SignOut(mira));
    phone.out.clear();
    phone.call(|client, now| client.handle(reply(second, 200, json!({"device": "phone-2"})), now));
    assert_eq!(phone.devices(true), [registered(&[])]);
}

#[test]
fn a_registration_that_failed_waits_for_the_connection_without_waking_the_app() {
    let mut phone = Phone::noticing(true, None);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    phone.found();
    let ticket = sent(&phone.out)
        .into_iter()
        .find_map(|(ticket, path, _)| (path == "/v2/push/device").then_some(ticket))
        .unwrap();
    phone.out.clear();
    phone.call(|client, now| client.handle(silence(ticket), now));
    let again = phone.client.reach_wake().expect("another try");
    assert_eq!(again, phone.now().ticks + 30_000);

    let closed = Event::Closed {
        socket: phone.socket,
        refused: None,
    };
    phone.call(|client, now| client.handle(closed, now));
    let mut wakes = phone.out.iter().filter_map(|one| match one {
        Do::Wake { timer, after } => Some((*timer, *after)),
        _ => None,
    });
    let is_live = |(timer, _): &(Timer, u64)| matches!(timer, Timer::Live(_));
    let (timer, after) = wakes.rfind(is_live).unwrap();
    phone.out.clear();
    // Its time passes while the phone is offline. Nothing is due then until it is back.
    for time in [30_000, 0, 60_000] {
        phone.pass(time);
        let now = phone.now().ticks;
        let next = phone.client.reach_wake();
        assert!(next.is_none_or(|at| at > now), "{next:?} at {now}");
    }
    assert!(phone.devices(true).is_empty());

    phone.ticks += after;
    phone.call(|client, now| client.handle(Event::Woke(timer), now));
    phone.socket = socket(&phone.out);
    phone.hear(welcome());
    assert_eq!(phone.devices(true), [registered(&[])]);
    phone.wait(60);
    assert!(phone.devices(true).is_empty());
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

fn hides(alerts: &[Alert]) -> Vec<&str> {
    let hides = alerts.iter().filter_map(|alert| match alert {
        Alert::Hide(id) => Some(id.as_str()),
        _ => None,
    });
    hides.collect()
}

/// By the names that the relay sends. The apps pass them on as they are.
#[test]
fn a_silent_push_takes_away_what_was_read_elsewhere() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.call(|client, now| client.shown(false, now));
    let own = shown(&phone.push("w5"))[0].id.clone();
    let hush = |phone: &mut Phone, kind: Option<&str>| {
        phone.call(|client, now| client.pushed("ridge", Some(id("w9")), kind, now));
        phone.serve(true);
        phone.client.alerts()
    };
    for kind in ["seen", "ended"] {
        // Nothing is over yet, and nobody sees anything of the push.
        let alerts = hush(&mut phone, Some(kind));
        assert!(shown(&alerts).is_empty() && hides(&alerts).is_empty());
        let done = Alert::Done(Some(id("w9")), Outcome::Nothing);
        assert!(alerts.contains(&done), "{alerts:?}");
    }
    OVER.set(Some("m5"));
    let alerts = hush(&mut phone, Some("seen"));
    assert_eq!(hides(&alerts), [own.as_str()]);
    assert!(shown(&alerts).is_empty());
    // A kind that this version doesn't know is about something new.
    let alerts = hush(&mut phone, Some("later"));
    assert_eq!(shown(&alerts).len(), 1);
    // That push got lost. Whoever comes back to the app doesn't find the notice any more.
    OVER.set(Some("m9"));
    phone.call(|client, now| client.shown(true, now));
    phone.serve(true);
    assert_eq!(hides(&phone.client.alerts()).len(), 1);
    OVER.set(None);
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
    theo_calls(&mut phone);
    phone
}

/// On a server without any other call.
fn theo_calls(phone: &mut Phone) {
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
}

/// The first minutes on a phone: someone signs in, opens a conversation, and is called there. The
/// app hasn't started anew since.
#[test]
fn a_call_rings_behind_the_app_right_after_signing_in() {
    let mut client = at_the_ways();
    client.use_notices(None, 0);
    client.with_calls(id("phone-1"), None, || {});
    let fields = [
        (Kind::Email, "mira@example.org"),
        (Kind::Password, "secret"),
    ];
    let out = go(&mut client, &fields);
    let (ticket, _) = only(&out, "/v2/auth/sign-in");
    let out = client.handle(reply(ticket, 200, session()), NOW);
    let mut phone = Phone::before(client, &out, BTreeMap::new());
    phone.settle(out);
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    let mut general = channel("general", "text", 0);
    general["permissions"] = json!(Permissions::ALL.bits().to_string());
    phone.hear(snapshot("workspace", workspace(&[], &[general])));
    phone.allow();
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    assert_eq!(view(&mut phone.client).shape.title, "general");
    theo_calls(&mut phone);
    assert!(phone.client.ringing().is_some());
    assert_eq!(cues(&mut phone), [None]);
    assert_eq!(phone.client.unannounced_ring(), None);
    phone.call(|client, now| client.shown(false, now));
    assert_eq!(cues(&mut phone), [Some(Cue::Ring)]);
    assert_eq!(phone.client.unannounced_ring(), None);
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

/// Someone answers the call of this name, as its notice says it.
fn answers(phone: &mut Phone, call: &str) {
    let ring = format!("chat.example.org/mira/ring:{call}");
    let place = Place::Call {
        call: id(call),
        channel: Some(id("general")),
    };
    phone.call(|client, now| client.answered(&ring, Some(place), now));
}

/// Whether the phone asks the server to let it into a call. The engine has threads of its own, so
/// this looks for a while.
fn enters(phone: &mut Phone, patience: Duration) -> bool {
    let end = Instant::now() + patience;
    loop {
        phone.call(Client::calls_work);
        let asked = ["calls.join", "calls.start"];
        if asked.iter().any(|name| !phone.left(name).is_empty()) {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn whoever_answers_a_call_gets_into_that_one() {
    let mut phone = called(Some(hosts(Seats::default())));
    answers(&mut phone, "c1");
    assert!(enters(&mut phone, Duration::from_secs(20)));
    assert_eq!(phone.left("calls.join")[0]["args"]["call"], "c1");
}

/// Any app can open ours with something that looks like a notice, and a notice can be about a call
/// that is over by the time that the phone is connected.
#[test]
fn nobody_gets_into_a_call_that_does_not_ring_for_them() {
    // Another one rings in the same channel.
    let mut phone = called(Some(hosts(Seats::default())));
    answers(&mut phone, "c0");
    assert!(!enters(&mut phone, Duration::from_millis(300)));
    assert!(phone.client.ringing().is_some(), "that one goes on ringing");

    // Theo is in it, and never called Mira.
    let mut phone = called(Some(hosts(Seats::default())));
    let call = json!({
        "id": "c1", "channel": "general", "kind": "voice", "status": "active",
        "initiator": "theo", "version": 2, "room": 1, "startedAt": 0, "ringing": [],
        "sharer": null, "participants": [], "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
        "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 0,
    });
    phone.tell("calls", "call", json!({"id": "c1", "call": call}));
    assert!(phone.client.ringing().is_none());
    answers(&mut phone, "c1");
    assert!(!enters(&mut phone, Duration::from_millis(300)));
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
}

/// Both are signed in at one server, and the same call rings for both.
#[test]
fn whoever_answers_is_the_account_whose_notice_it_was() {
    let mut phone = Phone::with_two();
    let mira = phone.account;
    let theo = phone.client.accounts.all()[1].number;
    answers(&mut phone, "c1");
    assert_eq!(phone.client.joining(), Some((mira, &id("c1"))));
    // The phone isn't in the call yet when they touch something of the other account.
    let other = "chat.example.org/theo/message:m1";
    phone.call(|client, now| client.tapped(other, Some(place("general", "m1")), now));
    assert_eq!(phone.client.panes.here(), Some(&theo));
    assert_eq!(phone.client.joining(), Some((mira, &id("c1"))));
    // Nor does it wait for ever.
    phone.pass(20_000);
    assert_eq!(phone.client.joining(), None);
}

/// They wait to get into the call of the notice, and then decide something about calls themselves.
#[test]
fn an_answer_that_waits_gives_way_to_what_somebody_does_afterwards() {
    let mut phone = Phone::with_two();
    let mira = phone.account;
    let theo = phone.client.accounts.all()[1].number;
    let (own, other) = (id("c1"), id("c2"));
    for (what, account, act, waits) in [
        ("another one", theo, Act::Answer(other.clone()), false),
        ("a channel", theo, Act::Join(id("general")), false),
        ("from another device", mira, Act::TakeOver, false),
        ("no to it", mira, Act::Decline(own.clone()), false),
        (
            "no for the other account",
            theo,
            Act::Decline(own.clone()),
            true,
        ),
        ("no to another one", mira, Act::Decline(other), true),
        ("a look", theo, Act::Look(id("general")), true),
    ] {
        answers(&mut phone, "c1");
        assert_eq!(phone.client.joining(), Some((mira, &own)), "{what}");
        phone.act(&Action::Call(account, act));
        assert_eq!(phone.client.joining().is_some(), waits, "{what}");
    }
    // The same on the notice.
    answers(&mut phone, "c1");
    let place = Place::Call {
        call: own,
        channel: Some(id("general")),
    };
    let ring = "chat.example.org/mira/ring:c1";
    phone.call(|client, now| client.declined(ring, Some(place), now));
    assert_eq!(phone.client.joining(), None);
}

/// The call of the notice begins to ring only once they are in the other one.
#[test]
fn a_late_ring_takes_nobody_out_of_the_call_that_they_chose() {
    let mut phone = called(Some(hosts(Seats::default())));
    answers(&mut phone, "c0");
    phone.act(&Action::Call(phone.account, Act::Answer(id("c1"))));
    assert_eq!(phone.client.joining(), None);
    assert!(enters(&mut phone, Duration::from_secs(20)));
    let call = json!({
        "id": "c0", "channel": "general", "kind": "voice", "status": "ringing",
        "initiator": "theo", "version": 1, "room": 1, "startedAt": 0, "ringing": ["mira"],
        "sharer": null, "participants": [], "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
        "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 0,
    });
    phone.tell("calls", "call", json!({"id": "c0", "call": call}));
    for _ in 0..60 {
        phone.call(Client::calls_work);
        thread::sleep(Duration::from_millis(5));
    }
    let joined = phone.left("calls.join");
    let is_theirs = |call: &Value| call["args"]["call"] == "c1";
    assert!(joined.iter().all(is_theirs), "{joined:?}");
}

/// Everything happens before the phone has its sign-ins.
#[test]
fn an_answer_that_waits_for_the_accounts_keeps_its_own() {
    let (mut client, _) = started(Err(Unopened::Busy));
    client.use_notices(None, 0);
    let call = Place::Call {
        call: id("c1"),
        channel: Some(id("general")),
    };
    let ring = "chat.example.org/mira/ring:c1";
    client.answered(ring, Some(call), NOW);
    let other = "chat.example.org/theo/message:m1";
    client.tapped(other, Some(place("general", "m1")), NOW);
    assert_eq!(client.joining(), None);
    let saved = Saved {
        accounts: vec![super::super::kept("mira"), super::super::kept("theo")],
        visit: None,
    };
    client.handle(Event::Recalled(Ok(saved)), NOW);
    let mira = client.accounts.all()[0].number;
    assert_eq!(client.joining(), Some((mira, &id("c1"))));
}

#[test]
fn two_declined_calls_both_reach_the_server() {
    let mut phone = Phone::with_two();
    phone.call(|client, now| client.shown(false, now));
    phone.out.clear();
    for name in ["mira", "theo"] {
        let place = Place::Call {
            call: id("c1"),
            channel: Some(id("general")),
        };
        let ring = format!("chat.example.org/{name}/ring:c1");
        phone.call(|client, now| client.declined(&ring, Some(place), now));
    }
    let sent = phone.left("calls.decline");
    assert_eq!(sent.len(), 2);
    // Theo's connection is the last one that the phone has heard of.
    phone.done(&sent[1], Value::Null);
    assert!(phone.client.is_declining(), "Mira's is still on its way");
    phone.pass(20_000);
    assert!(!phone.client.is_declining());
}

/// Newer replies can fill what the phone loads of a thread.
#[test]
fn a_notice_about_a_reply_leads_to_that_reply() {
    const LOCATE: &str = "/v2/query/chat.locate";
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.client.use_notices(None, 0);
    let own = "chat.example.org/mira/message:m5";
    let to = Place::Thread {
        channel: id("general"),
        thread: id("m1"),
        message: Some(id("m5")),
    };
    phone.call(|client, now| client.tapped(own, Some(to), now));
    let thread = Room {
        thread: Some(id("m1")),
        ..phone.room()
    };
    assert_eq!(view(&mut phone.client).shape.room, Some(thread.clone()));
    assert_eq!(phone.body(LOCATE)["message"], "m5");
    let reply = Message {
        thread: Some(id("m1")),
        ..message(5, "theo")
    };
    let window = json!({"messages": [message(1, "theo")], "older": false, "newer": false});
    let found = json!({"message": reply, "root": message(1, "theo"), "window": window});
    assert!(phone.answer(LOCATE, found));
    let replies = json!({"messages": [reply], "older": true, "newer": true});
    let whole = json!({"root": message(1, "theo"), "replies": replies, "following": true});
    phone.client.hints();
    assert!(phone.answer("/v2/query/chat.thread", whole));
    assert!(
        phone
            .client
            .hints()
            .contains(&Hint::Show(thread.clone(), 5))
    );
    assert_eq!(view(&mut phone.client).shape.room, Some(thread));
}

#[test]
fn a_declined_call_holds_the_app_until_the_server_knows() {
    let mut phone = Phone::noticing(true, None);
    phone.allow();
    phone.call(|client, now| client.shown(false, now));
    phone.out.clear();
    assert!(!phone.client.is_declining());
    let place = Place::Call {
        call: id("c1"),
        channel: Some(id("general")),
    };
    let ring = "chat.example.org/mira/ring:c1";
    phone.call(|client, now| client.declined(ring, Some(place), now));
    assert!(phone.client.is_declining());
    let sent = phone.left("calls.decline");
    phone.done(&sent[0], Value::Null);
    assert!(!phone.client.is_declining());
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
    came_beside(kept, files, wake, there).1
}

/// The same, with the process as it is when it has something.
fn came_beside(kept: &str, files: &Shared, wake: &str, there: bool) -> (Apart<Shared>, Outcome) {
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
            return (apart, outcome);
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

/// Somebody does something in the app while the server is asked.
#[test]
fn a_push_that_comes_too_late_says_nothing_of_what_it_is_about() {
    let (apart, outcome) = came_beside("{}", &Shared::default(), "w5", true);
    assert!(matches!(outcome, Outcome::Shown(_)));
    let saved = |accounts| Saved {
        accounts,
        visit: None,
    };
    let mira = super::super::kept("mira");
    let still = |saved: Option<&Saved>, kept| apart.still(outcome.clone(), (saved, kept));
    let same = saved(vec![super::super::kept("theo"), mira.clone()]);
    assert_eq!(still(Some(&same), Some("{}")), outcome);

    let left = saved(vec![super::super::kept("theo")]);
    let again = saved(vec![Kept {
        session: id("s2"),
        ..mira
    }]);
    for (what, saved) in [
        ("signed out", Some(&left)),
        ("signed in again", Some(&again)),
        ("nobody can say", None),
    ] {
        assert_eq!(still(saved, Some("{}")), Outcome::Unreachable, "{what}");
    }
    let less = r#"{"settings":{"content":"nothing"}}"#;
    let off = r#"{"settings":{"on":false}}"#;
    for kept in [Some(less), Some(off), Some(""), None] {
        assert_eq!(still(Some(&same), kept), Outcome::Unreachable, "{kept:?}");
    }
    // What says nothing stays as it is.
    let nothing = apart.still(Outcome::Nothing, (None, None));
    assert_eq!(nothing, Outcome::Nothing);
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

/// Where the app and the process for pushes have the settings.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("aulora-notices-{name}-{}", std::process::id());
        let folder = Self(std::env::temp_dir().join(name));
        let _ = fs::remove_dir_all(&folder.0);
        fs::create_dir_all(&folder.0).unwrap();
        folder
    }

    fn file(&self) -> KeptFile {
        KeptFile::new(self.0.join("notices.json"))
    }

    /// What a process that starts now says about this push.
    fn says(&self, wake: &str) -> String {
        let kept = self.file().read().expect("there is a file");
        let Outcome::Shown(notice) = beside(&kept, &Shared::default(), wake, true) else {
            panic!("it wasn’t shown")
        };
        format!("{notice:?}")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Phone {
    /// Someone chooses how much a notice shows. Returns what the app has to write.
    fn shows(&mut self, content: Content) -> String {
        let mut settings = self.client.notice_settings().unwrap().clone();
        settings.content = content;
        self.call(|client, now| client.settle_notices(settings, now));
        let alerts = self.client.alerts();
        kept(&alerts).expect("it is written").to_owned()
    }

    fn notes_of_settings(&mut self) -> Vec<String> {
        self.act(&Action::OpenAccount(self.account));
        self.press("Notifications");
        let rows = view(&mut self.client).rows.into_iter();
        let titles = rows.map(|row| row.title);
        let titles = titles.filter(|title| title.starts_with("What you chose"));
        let titles = titles.collect();
        for _ in 0..2 {
            self.act(&Action::Back);
        }
        titles
    }
}

/// The disk is full, or iOS doesn't let the app replace the file. Then nobody may see more than
/// what was chosen last.
#[test]
fn a_choice_that_cant_be_written_shows_the_least_and_is_tried_again() {
    for fails in ["to write", "to rename"] {
        let folder = Folder::new(&fails.replace(' ', "-"));
        let file = folder.file();
        let mut phone = Phone::noticing(true, None);
        let before = phone.shows(Content::Who);
        assert!(file.write(&before));
        phone.call(|client, now| {
            client.kept_notices(true, now);
            vec![]
        });
        assert!(folder.says("w5").contains("Theo Park"));
        assert!(phone.notes_of_settings().is_empty());

        let wanted = phone.shows(Content::Nothing);
        let part = folder.0.join("notices.part");
        let is_written = if fails == "to write" {
            // Nobody can write a file where a folder is.
            fs::create_dir(&part).unwrap();
            file.write(&wanted)
        } else {
            file.put(&wanted, |_, _| Err(io::Error::other("made up")))
        };
        assert!(!is_written, "{fails}");
        phone.call(|client, now| {
            client.kept_notices(is_written, now);
            vec![]
        });
        let said = folder.says("w6");
        assert!(!said.contains("Theo") && !said.contains("text 6"), "{said}");
        assert_eq!(
            phone.notes_of_settings(),
            ["What you chose isn’t saved yet"]
        );

        // After a while it tries again by itself.
        let _ = fs::remove_dir(&part);
        phone.client.alerts();
        phone.pass(29_000);
        assert_eq!(kept(&phone.client.alerts()), None);
        phone.pass(1_000);
        let alerts = phone.client.alerts();
        assert_eq!(kept(&alerts), Some(wanted.as_str()));
        assert!(file.write(&wanted));
        phone.call(|client, now| {
            client.kept_notices(true, now);
            vec![]
        });
        assert!(phone.notes_of_settings().is_empty());
        let mut next = Phone::noticing(true, file.read().as_deref());
        assert!(next.notes_of_settings().is_empty());
        let settings = next.client.notice_settings().unwrap();
        assert_eq!(settings.content, Content::Nothing);
    }
}

/// Something else couldn't be written, such as the address of the phone. What someone chose is
/// still what stands there.
#[test]
fn a_write_that_changes_no_choice_leaves_the_file_alone() {
    let folder = Folder::new("same");
    let file = folder.file();
    let kept = r#"{"settings":{"content":"who"},"later":false}"#;
    assert!(file.write(kept));
    let next = r#"{"settings":{"content":"who"},"later":true}"#;
    assert!(!file.put(next, |_, _| Err(io::Error::other("made up"))));
    assert_eq!(file.read().as_deref(), Some(kept));
}

#[test]
fn settings_that_cant_be_read_show_the_least() {
    let folder = Folder::new("broken");
    let file = folder.0.join("notices.json");
    let broken = [
        "",
        "null",
        r#"{"settings":{"content":"full""#,
        r#"{"settings":{"content":"of a later version"}}"#,
        r#"{"settings":null,"later":true}"#,
    ];
    for text in broken {
        fs::write(&file, text).unwrap();
        let said = folder.says("w5");
        let is_quiet = !said.contains("Theo") && !said.contains("text 5");
        assert!(is_quiet, "{text:?} says {said}");
    }
    fs::write(&file, [0xff, 0xfe]).unwrap();
    assert_eq!(folder.file().read().as_deref(), Some(""));

    // The app says so too, until someone chooses again.
    let mut phone = Phone::noticing(true, Some(""));
    let settings = phone.client.notice_settings().unwrap();
    assert_eq!(settings.content, Content::Nothing);
    assert_eq!(
        phone.notes_of_settings(),
        ["What you chose can’t be read any more"]
    );
    phone.client.alerts();
    // Also if they choose what is there already.
    let wanted = phone.shows(Content::Nothing);
    phone.call(|client, now| {
        client.kept_notices(true, now);
        vec![]
    });
    assert!(phone.notes_of_settings().is_empty());
    let mut next = Phone::noticing(true, Some(&wanted));
    assert!(next.notes_of_settings().is_empty());

    // On a new phone nobody has chosen anything.
    fs::remove_file(&file).unwrap();
    assert_eq!(folder.file().read(), None);
    let phone = Phone::noticing(true, None);
    let settings = phone.client.notice_settings().unwrap();
    assert_eq!(settings.content, Content::Full);
}

#[test]
fn whoever_signs_out_has_every_notice_hidden_that_the_system_still_shows() {
    let mut phone = Phone::noticing(true, None);
    phone.client.alerts();
    let begins = phone.client.begins().unwrap();
    let own = "chat.example.org/mira/message:m1";
    assert!(!is_left_over(own, &begins));
    // Somebody else on the same server, and nobody at all.
    assert!(is_left_over("chat.example.org/theo/message:m1", &begins));
    assert!(!is_left_over("trial", &begins));
    phone.act(&Action::SignOut(phone.account));
    let hides = Alert::HideAll("chat.example.org/mira/".into());
    assert!(phone.client.alerts().contains(&hides));
    assert!(is_left_over(own, &phone.client.begins().unwrap()));
}

/// The key store of the phone is slow, or isn't open yet. The app has been in front for a while by
/// the time that anybody knows who is signed in.
#[test]
fn what_is_left_of_others_goes_as_soon_as_the_accounts_are_here() {
    let hides = |client: &mut Client| {
        let alerts = client.alerts().into_iter();
        let hides = alerts.filter_map(|alert| match alert {
            Alert::HideOthers(begins) => Some(begins),
            _ => None,
        });
        hides.collect::<Vec<_>>()
    };
    let (mut client, _) = started(Err(Unopened::Busy));
    client.use_notices(None, 0);
    client.shown(true, NOW);
    client.tick(NOW);
    assert!(hides(&mut client).is_empty());
    let saved = Saved {
        accounts: vec![super::super::kept("mira")],
        visit: None,
    };
    client.handle(Event::Recalled(Ok(saved)), NOW);
    let mira = vec!["chat.example.org/mira/".to_owned()];
    assert_eq!(hides(&mut client), std::slice::from_ref(&mira));
    // Once for each time that somebody comes to the app.
    client.tick(NOW);
    client.shown(false, NOW);
    assert!(hides(&mut client).is_empty());
    client.shown(true, NOW);
    assert_eq!(hides(&mut client), std::slice::from_ref(&mira));
    client.sweep(NOW);
    assert_eq!(hides(&mut client), [mira]);
}

fn named(name: &str) -> String {
    format!("made.up.{name}")
}

impl Phone {
    /// What there is to wake this phone, besides the system.
    fn woken_by(&mut self, google: bool, names: &[&str]) {
        let all = names.iter().map(|name| Distributor {
            app: named(name),
            name: (*name).into(),
        });
        let wakers = Wakers {
            google,
            distributors: all.collect(),
        };
        self.call(|client, now| client.can_be_woken_by(wakers, now));
    }

    /// Whom the app asks for an address, and whom it leaves.
    fn registers(&mut self) -> (Option<Registration>, Option<Registration>) {
        let (mut asked, mut left) = (None, None);
        for alert in self.client.alerts() {
            match alert {
                Alert::Register(at) => assert!(asked.replace(at).is_none(), "asked twice"),
                Alert::Unregister(at) => assert!(left.replace(at).is_none(), "left twice"),
                Alert::FindAddress => panic!("nobody wants Google"),
                _ => {}
            }
        }
        (asked, left)
    }

    fn told(&mut self, said: Said) {
        self.call(|client, now| client.distributor_said(said, now));
    }

    /// The distributor gives this address, and the server gets it.
    fn found_at(&mut self, at: &Registration, address: &str) -> Vec<(String, Value)> {
        self.told(Said::Address {
            token: at.token.clone(),
            address: address.into(),
            keys: None,
        });
        self.devices(false)
    }

    /// Where the phone says that it can be woken.
    fn devices(&mut self, relay: bool) -> Vec<(String, Value)> {
        let mut asked = self.serve(relay);
        asked.retain(|(path, _)| path == "/v2/push/device");
        asked
    }

    /// Lets time pass on a connection that lasts.
    fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds / 10 {
            self.pass(10_000);
            self.hear(Server::Pong);
        }
    }

    fn says_of_waking(&mut self) -> String {
        let open = account::Act::Open(account::Pane::Notices);
        self.act(&Action::Own(self.account, open));
        self.row("What wakes Aulora").detail
    }
}

fn unified(address: &str) -> (String, Value) {
    let target = json!({"type": "unifiedPush", "endpoint": address, "keys": null});
    let body = json!({"platform": "android", "target": target});
    ("/v2/push/device".into(), body)
}

#[test]
fn without_google_another_app_wakes_the_phone() {
    let mut phone = Phone::noticing(false, None);
    phone.woken_by(false, &["ntfy"]);
    assert_eq!(phone.above()[0], "Turn on notifications");
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let alerts = phone.client.alerts();
    let asked = alerts.iter().find_map(|alert| match alert {
        Alert::Register(at) => Some(at.clone()),
        _ => None,
    });
    let at = asked.unwrap();
    assert_eq!(at.app, named("ntfy"));
    // Before it starts for a push, the app knows what counts.
    let last = kept(&alerts).unwrap().to_owned();
    assert_eq!(registration(&last), Some(at.clone()));
    assert!(!format!("{at:?}").contains(&at.token), "it is a secret");

    let guess = Registration {
        token: "a guess".into(),
        ..at.clone()
    };
    assert!(phone.found_at(&guess, "https://evil.example/1").is_empty());
    assert!(phone.found_at(&at, "not an address").is_empty());
    let first = "https://ntfy.example/up1";
    assert_eq!(phone.found_at(&at, first), [unified(first)]);
    // It says the same at every start, and another one if that has changed.
    assert!(phone.found_at(&at, first).is_empty());
    let second = "https://ntfy.example/up2";
    assert_eq!(phone.found_at(&at, second), [unified(second)]);
    assert_eq!(phone.says_of_waking(), "ntfy");

    let mut again = Phone::noticing(false, Some(&last));
    again.woken_by(false, &["ntfy"]);
    again.call(|client, now| client.allowed(Allowed::Yes, now));
    assert_eq!(again.registers(), (Some(at.clone()), None));

    let mut settings = phone.client.notice_settings().unwrap().clone();
    settings.on = false;
    phone.call(|client, now| client.set_notices(settings, now));
    assert_eq!(phone.registers(), (None, Some(at)));
    assert_eq!(phone.left("notifications.revoke_device").len(), 1);
}

#[test]
fn the_server_gets_what_seals_a_push_for_this_phone() {
    let mut phone = Phone::noticing(false, None);
    phone.woken_by(false, &["ntfy"]);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let at = phone.registers().0.unwrap();
    let address = "https://ntfy.example/up1";
    let mut found = |auth: &str| {
        phone.told(Said::Address {
            token: at.token.clone(),
            address: address.into(),
            keys: Some(PushKeys {
                p256dh: "made-up".into(),
                auth: auth.into(),
            }),
        });
        phone.devices(false)
    };
    let sent = found("one");
    let keys = json!({"p256dh": "made-up", "auth": "one"});
    assert_eq!(sent[0].1["target"]["keys"], keys);
    assert!(found("one").is_empty());
    // The phone had to make others, and the address is the same.
    assert_eq!(found("two")[0].1["target"]["keys"]["auth"], "two");
}

#[test]
fn an_app_that_wants_to_know_the_server_hears_its_key() {
    let failed = |at: &Registration| Said::Failed {
        token: at.token.clone(),
        why: "VAPID_REQUIRED".into(),
    };
    WEB_KEY.set(Some("made-up-key"));
    let mut phone = Phone::noticing(false, None);
    phone.woken_by(false, &["Sunup"]);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let first = phone.registers().0.unwrap();
    // Nobody hears it without a reason, because then only one server could send.
    assert_eq!(first.vapid, None);
    phone.told(failed(&first));
    let alerts = phone.client.alerts();
    let last = kept(&alerts).unwrap().to_owned();
    let second = registration(&last).unwrap();
    assert!(alerts.contains(&Alert::Register(second.clone())), "at once");
    assert_eq!(second.vapid.as_deref(), Some("made-up-key"));
    assert_ne!(second.token, first.token);
    let address = "https://sunup.example/1";
    assert_eq!(phone.found_at(&second, address), [unified(address)]);
    assert_eq!(phone.says_of_waking(), "Sunup");

    // The server has another key after a restart, so it couldn't send there any more.
    WEB_KEY.set(Some("another-key"));
    let mut again = Phone::noticing(false, Some(&last));
    again.woken_by(false, &["Sunup"]);
    again.call(|client, now| client.allowed(Allowed::Yes, now));
    let (third, left) = again.registers();
    let third = third.unwrap();
    assert_eq!(
        (third.vapid.as_deref(), left),
        (Some("another-key"), Some(second))
    );

    // It wants something else than that key.
    again.told(failed(&third));
    again.wait(3_600);
    assert_eq!(again.registers(), (None, None));
    let words = "Sunup asks for something that Aulora can’t do. Another app, such as ntfy, can \
                 wake it.";
    assert_eq!(again.says_of_waking(), words);

    // And a server without a key has none to give.
    WEB_KEY.set(None);
    let mut bare = Phone::noticing(false, None);
    bare.woken_by(false, &["Sunup"]);
    bare.call(|client, now| client.allowed(Allowed::Yes, now));
    let at = bare.registers().0.unwrap();
    bare.told(failed(&at));
    bare.wait(3_600);
    assert_eq!(bare.registers(), (None, None));
    assert_eq!(bare.says_of_waking(), words);
}

#[test]
fn a_push_through_another_app_has_what_google_brings() {
    let push = br#"{"serverId": "ridge", "channelId": "-", "messageId": "w5", "kind": "message"}"#;
    let read = read_push(push);
    let same = Push {
        server: "ridge".into(),
        wake: Some("w5".into()),
        kind: Some("message".into()),
    };
    assert_eq!(read, Some(same));
    assert_eq!(read_push(br#"{"messageId": "w5"}"#), None);
    assert_eq!(read_push(b"\xff\x00"), None);
    assert_eq!(registration("not ours"), None);
    assert_eq!(registration("{}"), None);
}

#[test]
fn someone_chooses_between_several_and_the_choice_can_go() {
    let mut phone = Phone::noticing(false, None);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    phone.client.alerts();
    phone.woken_by(false, &["ntfy", "Sunup"]);
    assert_eq!(phone.registers(), (None, None));
    assert_eq!(phone.above()[..2], ["Choose what wakes Aulora", "Not now"]);
    phone.press("Choose what wakes Aulora");
    phone.press("Sunup");
    let at = phone.registers().0.unwrap();
    assert_eq!(at.app, named("Sunup"));
    assert_eq!(phone.above()[0], "For you");
    phone.found_at(&at, "https://sunup.example/1");

    // It is uninstalled. Nothing is left to choose, so the other one does it.
    phone.woken_by(false, &["ntfy"]);
    let (next, left) = phone.registers();
    let next = next.unwrap();
    assert_eq!(
        (next.app.as_str(), left),
        ("made.up.ntfy", Some(at.clone()))
    );
    assert_ne!(next.token, at.token);
    // Whatever the old one still says counts for nothing.
    assert!(phone.found_at(&at, "https://sunup.example/2").is_empty());
    let address = "https://ntfy.example/up1";
    assert_eq!(phone.found_at(&next, address), [unified(address)]);

    phone.woken_by(false, &[]);
    assert_eq!(phone.registers(), (None, Some(next)));
    assert_eq!(
        phone.says_of_waking(),
        "Install an app such as ntfy to be notified while Aulora is closed."
    );
    assert!(phone.row("What wakes Aulora").tap.is_none());
}

#[test]
fn google_stays_until_someone_chooses_something_else() {
    let mut phone = Phone::noticing(true, None);
    phone.woken_by(true, &["ntfy"]);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    assert!(phone.client.alerts().contains(&Alert::FindAddress));
    let google = |token: &str| {
        Some(PushTarget::Android {
            token: token.into(),
        })
    };
    phone.call(|client, now| client.reachable_at(google("one"), now));
    assert_eq!(phone.devices(true).len(), 1);
    assert_eq!(phone.says_of_waking(), "Google’s services");

    phone.act(&Action::WakeBy(Some(named("ntfy"))));
    let alerts = phone.client.alerts();
    assert!(alerts.contains(&Alert::DropAddress), "{alerts:?}");
    let at = registration(kept(&alerts).unwrap()).unwrap();
    assert!(alerts.contains(&Alert::Register(at.clone())), "{alerts:?}");
    // Google says something once more, and nobody asked.
    phone.call(|client, now| client.reachable_at(google("two"), now));
    assert!(phone.devices(true).is_empty());
    let address = "https://ntfy.example/up1";
    assert_eq!(phone.found_at(&at, address), [unified(address)]);

    phone.act(&Action::WakeBy(None));
    let alerts = phone.client.alerts();
    assert!(alerts.contains(&Alert::Unregister(at)), "{alerts:?}");
    assert!(alerts.contains(&Alert::FindAddress), "{alerts:?}");
    // With Google alone there is nothing to choose.
    phone.woken_by(true, &[]);
    let rows = view(&mut phone.client).rows;
    assert!(rows.iter().all(|row| row.title != "What wakes Aulora"));
}

#[test]
fn a_distributor_that_fails_is_asked_again_when_that_makes_sense() {
    let mut phone = Phone::noticing(false, None);
    phone.woken_by(false, &["ntfy"]);
    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    let first = phone.registers().0.unwrap();
    // It never answers.
    phone.wait(30);
    assert_eq!(phone.registers(), (Some(first.clone()), None));
    let failed = |at: &Registration, why: &str| Said::Failed {
        token: at.token.clone(),
        why: why.into(),
    };
    phone.told(failed(&first, "NETWORK"));
    assert_eq!(phone.registers(), (None, None));
    phone.wait(130);
    let second = phone.registers().0.unwrap();
    assert_ne!(second.token, first.token);

    // Only somebody can help here.
    phone.told(failed(&second, "ACTION_REQUIRED"));
    phone.wait(3_600);
    assert_eq!(phone.registers(), (None, None));
    let words = "ntfy waits for you. Open it, and then come back.";
    assert_eq!(phone.says_of_waking(), words);
    phone.woken_by(false, &["ntfy"]);
    let third = phone.registers().0.unwrap();
    phone.found_at(&third, "https://ntfy.example/up3");
    assert_eq!(phone.says_of_waking(), "ntfy");
    // This comes too late.
    phone.told(failed(&third, "INTERNAL_ERROR"));
    phone.wait(3_600);
    assert_eq!(phone.registers(), (None, None));

    // Somebody removes Aulora there.
    phone.told(Said::Gone {
        token: third.token.clone(),
    });
    phone.wait(30);
    let fourth = phone.registers().0.unwrap();
    assert_ne!(fourth.token, third.token);
}
