//! One's own camera, in a call with a made-up room and a camera that counts who has it open.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use aulora_calls::fixtures::{self, Room as Seats};
use aulora_media::{
    audio::device::{Device, DeviceError},
    camera::{CameraHost, CameraSink, OpenCamera},
    control::SeatIdentity,
    engine::{Hosts, TileKey},
    session::TranscriptNotice,
    transport::{Source, TrackKey},
    video::{Layer, Planes},
};

use super::*;
use crate::{
    calling::{Act, Sound},
    camera::{BACK, FRONT},
};

/// Remembers which cameras were opened, and how many are open now.
#[derive(Clone, Default)]
struct Eyes {
    open: Arc<AtomicUsize>,
    all: Arc<Mutex<Vec<String>>>,
}

pub(super) struct Opened(pub Arc<AtomicUsize>);

impl Drop for Opened {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl CameraHost for Eyes {
    fn devices(&self) -> Vec<Device> {
        vec![]
    }

    fn open(&self, id: Option<&str>, _: Layer, _: CameraSink) -> Result<OpenCamera, DeviceError> {
        self.all.lock().unwrap().push(id.unwrap_or("any").into());
        self.open.fetch_add(1, Ordering::SeqCst);
        Ok(OpenCamera {
            broken: Default::default(),
            keep: Box::new(Opened(Arc::clone(&self.open))),
        })
    }
}

impl Eyes {
    fn are_open(&self) -> bool {
        self.open.load(Ordering::SeqCst) > 0
    }
}

impl Phone {
    /// Goes on until this is so. The engine has threads of its own.
    pub(super) fn until(&mut self, what: &str, mut is_so: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_so(self) {
            assert!(Instant::now() < end, "{what} never came");
            thread::sleep(Duration::from_millis(5));
            self.call(Client::calls_work);
        }
    }

    pub(super) fn camera(&mut self, act: Act) {
        self.act(&Action::Call(self.account, act));
    }

    fn sees_camera(&self) -> bool {
        let call = self.client.call();
        call.and_then(|call| call.camera)
            .is_some_and(|own| own.is_on)
    }

    /// Something happened to the call.
    pub(super) fn changed(&mut self, call: Value) {
        self.tell("calls", "call", json!({"id": "c1", "call": call}));
    }
}

/// What the room of a call was told about Mira's microphone, by the token for it.
fn told(room: &Seats, token: &str) -> Vec<bool> {
    let all = room.1.lock().unwrap();
    let own = all.iter().filter(|(own, _)| own == token);
    own.map(|(_, muted)| *muted).collect()
}

/// Mira and Theo are in a call, and connected. Nobody knows yet what 1.x has left.
fn connected() -> (Phone, Eyes) {
    let eyes = Eyes::default();
    let own = eyes.clone();
    let phone = in_a_call(
        move |hosts| Hosts {
            camera: Arc::new(own.clone()),
            ..hosts
        },
        Client::with_camera,
    );
    (phone, eyes)
}

/// The same with whatever devices, for an app that can do this with them.
pub(super) fn in_a_call(
    devices: impl Fn(Hosts) -> Hosts + Send + 'static,
    can: impl FnOnce(&mut Client),
) -> Phone {
    in_this_room(Seats::default(), devices, can)
}

/// The same with a room that remembers what it is told.
fn in_this_room(
    room: Seats,
    devices: impl Fn(Hosts) -> Hosts + Send + 'static,
    can: impl FnOnce(&mut Client),
) -> Phone {
    let make = fixtures::hosts(room);
    let hosts = move |control| devices(make(control));
    let mut phone = Phone::new();
    phone.call(|client, now| client.shown(true, now));
    let channels = ["voice", "general"].map(|name| {
        let mut channel = channel(name, "voice", 0);
        channel["permissions"] = json!(Permissions::ALL);
        channel
    });
    phone.may(&[], &channels);
    let wake = || {};
    phone
        .client
        .with_calls(id("this-app"), Some(Box::new(hosts)), wake);
    can(&mut phone.client);
    phone.call(Client::calls_work);
    let theo = fixtures::call(1, &[("theo", 1)]);
    phone.hear(snapshot(
        "calls",
        json!({"available": true, "calls": [theo]}),
    ));
    phone.act(&Action::Call(phone.account, Act::Join(id("voice"))));
    phone.until("the wish to join", |phone| {
        !phone.left("calls.start").is_empty()
    });
    let join = phone.left("calls.start").remove(0);
    let entered = fixtures::call(2, &[("theo", 1), ("mira", 4)]);
    let joined = json!({"type": "joined", "call": entered, "generation": 4, "created": false});
    phone.done(&join, joined);
    let grant = json!({"type": "grant", "grant": {
        "url": "wss://calls.example.org", "token": "t", "generation": 4, "room": 1,
        "expiresAt": 9_000_000, "serverNow": 1_000,
        "rights": {"speak": true, "camera": true, "share": true},
    }});
    phone.until("the question for a grant", |phone| {
        phone.answer("/v2/query/calls.grant", grant.clone())
    });
    let relay = json!({"urls": ["turn:relay.example.org"], "username": "u", "credential": "p",
        "ttlSeconds": 3_600, "expiresAt": 3_600});
    phone.until("the question for a relay", |phone| {
        phone.answer("/v2/query/calls.relay", relay.clone())
    });
    phone.until("the call", |phone| {
        let call = phone.client.call();
        call.is_some_and(|call| call.is_on() && call.state.is_none())
    });
    phone.client.hints();
    phone
}

/// Mira and Theo with Mira's camera on. Nothing was ever hidden.
fn filming() -> (Phone, Eyes) {
    let (mut phone, eyes) = connected();
    assert!(phone.client.calls_from_1x(None));
    phone.camera(Act::Camera(true));
    assert_eq!(phone.client.hints(), [Hint::Camera]);
    phone.call(|client, now| client.camera(true, now));
    phone.until("the camera", |phone| eyes.are_open() && phone.sees_camera());
    (phone, eyes)
}

#[test]
fn the_camera_goes_off_on_every_way_out() {
    type Way = (&'static str, fn(&mut Phone));
    let ways: [Way; 10] = [
        ("they turn it off", |phone| phone.camera(Act::Camera(false))),
        ("they leave", |phone| phone.camera(Act::Leave)),
        ("the call ends", |phone| phone.changed(Value::Null)),
        ("someone puts them out", |phone| {
            phone.changed(fixtures::call(3, &[("theo", 1)]));
        }),
        ("they join with another device", |phone| {
            // The same person with a newer seat, which isn't this app's.
            phone.changed(fixtures::call(3, &[("theo", 1), ("mira", 5)]));
        }),
        ("they may not show themselves any more", |phone| {
            let mut call = fixtures::call(3, &[("theo", 1), ("mira", 4)]);
            call["participants"][1]["rights"]["camera"] = false.into();
            phone.changed(call);
        }),
        ("something else takes the sound", |phone| {
            phone.call(|client, now| client.call_sound(Sound::Ended, now));
        }),
        ("they join another call", |phone| {
            phone.camera(Act::Join(id("general")));
            phone.until("the second wish to join", |phone| {
                phone.left("calls.start").len() == 2
            });
            let join = phone.left("calls.start").remove(1);
            let mut entered = fixtures::call(1, &[("mira", 1)]);
            (entered["id"], entered["channel"]) = ("c2".into(), "general".into());
            let joined = json!({"type": "joined", "call": entered, "generation": 1,
                "created": true});
            phone.done(&join, joined);
        }),
        ("they sign out", |phone| {
            phone.act(&Action::SignOut(phone.account));
        }),
        ("they go to another app", |phone| {
            phone.call(|client, now| client.shown(false, now));
        }),
    ];
    for (why, goes) in ways {
        let (mut phone, eyes) = filming();
        goes(&mut phone);
        phone.until(why, |phone| !eyes.are_open() && !phone.sees_camera());
        // It doesn't come back by itself, not even with the app.
        phone.call(|client, now| client.shown(true, now));
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(5));
            phone.call(Client::calls_work);
        }
        assert!(!eyes.are_open() && !phone.sees_camera(), "{why}");
        assert_eq!(eyes.all.lock().unwrap().len(), 1, "{why}");
    }
}

#[test]
fn whoever_chose_to_be_seen_joins_with_their_camera_on() {
    let joined = |seen: bool, left: Option<&str>| {
        let eyes = Eyes::default();
        let own = eyes.clone();
        let mut phone = in_a_call(
            move |hosts| Hosts {
                camera: Arc::new(own.clone()),
                ..hosts
            },
            |client| {
                client.with_camera();
                client.calls_from_1x(left);
                client.join_seen(seen);
            },
        );
        // The question for the microphone still stands there, and the camera waits for it.
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(5));
            phone.call(Client::calls_work);
        }
        assert!(!phone.client.hints().contains(&Hint::Camera));
        phone.call(|client, now| client.microphone(true, now));
        (phone, eyes)
    };
    let (mut phone, eyes) = joined(true, None);
    assert_eq!(phone.client.hints(), [Hint::Camera]);
    phone.call(|client, now| client.camera(true, now));
    phone.until("the camera", |phone| eyes.are_open() && phone.sees_camera());
    // Once off, it stays off in this call.
    phone.camera(Act::Camera(false));
    phone.until("its end", |phone| !eyes.are_open() && !phone.sees_camera());
    phone.call(Client::calls_work);
    assert!(phone.client.hints().is_empty());

    let (mut phone, _) = joined(false, None);
    assert!(phone.client.hints().is_empty(), "nobody has chosen that");

    // What was hidden isn't shown without a question here either.
    let blur = chose(&json!({"backgroundEffect": "blur"}));
    let (mut phone, eyes) = joined(true, Some(&blur));
    assert_eq!(view(&mut phone.client).shape.title, "Turn on the camera?");
    assert!(!phone.client.hints().contains(&Hint::Camera) && !eyes.are_open());
}

/// Mira asks for the call in another channel. The server has the question now, and the first call
/// goes on until it answers.
pub(super) fn goes_over(phone: &mut Phone) -> Value {
    phone.camera(Act::Join(id("general")));
    phone.until("the second wish to join", |phone| {
        phone.left("calls.start").len() == 2
    });
    phone.left("calls.start").remove(1)
}

/// The server lets her into it, and she is connected there.
pub(super) fn comes_in(phone: &mut Phone, join: &Value) {
    let mut entered = fixtures::call(1, &[("mira", 1)]);
    (entered["id"], entered["channel"]) = ("c2".into(), "general".into());
    let joined = json!({"type": "joined", "call": entered, "generation": 1, "created": true});
    phone.done(join, joined);
    let grant = json!({"type": "grant", "grant": {
        "url": "wss://calls.example.org", "token": "t2", "generation": 1, "room": 1,
        "expiresAt": 9_000_000, "serverNow": 1_000,
        "rights": {"speak": true, "camera": true, "share": true},
    }});
    phone.until("the question for a grant", |phone| {
        phone.answer("/v2/query/calls.grant", grant.clone())
    });
    let relay = json!({"urls": ["turn:relay.example.org"], "username": "u", "credential": "p",
        "ttlSeconds": 3_600, "expiresAt": 3_600});
    phone.until("the question for a relay", |phone| {
        phone.answer("/v2/query/calls.relay", relay.clone())
    });
    phone.until("the second call", |phone| {
        let call = phone.client.call();
        call.is_some_and(|call| call.title == "general" && call.is_on() && call.state.is_none())
    });
}

/// Mira is muted in the first call and is on her way into the second one, where she would be
/// heard. The server hasn't answered yet.
fn on_the_way() -> (Phone, Seats, Value) {
    let room = Seats::default();
    let mut phone = in_this_room(room.clone(), |hosts| hosts, Client::with_camera);
    phone.call(|client, now| client.microphone(true, now));
    phone.until("being heard", |_| told(&room, "t").last() == Some(&false));
    phone.camera(Act::Mute(true));
    phone.until("being muted", |_| told(&room, "t").last() == Some(&true));
    room.1.lock().unwrap().clear();
    let join = goes_over(&mut phone);
    (phone, room, join)
}

/// Gives the engine time for whatever it could still do.
pub(super) fn goes_on(phone: &mut Phone) {
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(5));
        phone.call(Client::calls_work);
    }
}

#[test]
fn nobody_is_unmuted_in_the_call_that_they_leave() {
    let is_quiet = |phone: &mut Phone, room: &Seats| {
        goes_on(phone);
        assert!(!told(room, "t").contains(&false), "the first call hears it");
        assert!(phone.client.call().unwrap().is_muted);
    };
    // The answer is late, and then it is no.
    let (mut phone, room, join) = on_the_way();
    is_quiet(&mut phone, &room);
    phone.done(&join, json!({"type": "full"}));
    is_quiet(&mut phone, &room);
    phone.camera(Act::Dismiss);
    is_quiet(&mut phone, &room);

    // The answer is late, and then it is yes.
    let (mut phone, room, join) = on_the_way();
    is_quiet(&mut phone, &room);
    comes_in(&mut phone, &join);
    phone.until("being heard in the second call", |_| {
        told(&room, "t2").last() == Some(&false)
    });
    assert!(
        !told(&room, "t").contains(&false),
        "the first call hears it"
    );
}

/// Mira shows something with the camera at the back of her phone.
fn filming_the_room() -> (Phone, Eyes) {
    let (mut phone, eyes) = filming();
    phone.camera(Act::TurnAround);
    phone.until("the other camera", |_| {
        *eyes.all.lock().unwrap() == [FRONT, BACK]
    });
    (phone, eyes)
}

#[test]
fn the_camera_does_not_turn_around_in_a_call_that_goes_on() {
    let shows_the_room = |phone: &mut Phone, eyes: &Eyes| {
        goes_on(phone);
        // Whatever else is chosen meanwhile.
        phone.camera(Act::Mirror(false));
        goes_on(phone);
        assert_eq!(*eyes.all.lock().unwrap(), [FRONT, BACK], "they see Mira");
        assert!(eyes.are_open() && phone.sees_camera());
        assert!(phone.client.call().unwrap().camera.unwrap().is_back);
    };
    // The answer is late, and then it is no.
    let (mut phone, eyes) = filming_the_room();
    let join = goes_over(&mut phone);
    shows_the_room(&mut phone, &eyes);
    phone.done(&join, json!({"type": "full"}));
    shows_the_room(&mut phone, &eyes);
    phone.camera(Act::Dismiss);
    shows_the_room(&mut phone, &eyes);

    // The answer is late, and then it is yes. The next call begins with the front.
    let (mut phone, eyes) = filming_the_room();
    let join = goes_over(&mut phone);
    shows_the_room(&mut phone, &eyes);
    comes_in(&mut phone, &join);
    phone.until("its end", |phone| !eyes.are_open() && !phone.sees_camera());
    assert!(!phone.client.call().unwrap().camera.unwrap().is_back);
    phone.client.hints();
    phone.camera(Act::Camera(true));
    assert_eq!(phone.client.hints(), [Hint::Camera]);
    phone.call(|client, now| client.camera(true, now));
    phone.until("the camera", |phone| eyes.are_open() && phone.sees_camera());
    assert_eq!(*eyes.all.lock().unwrap(), [FRONT, BACK, FRONT]);
}

/// She asks for it in the first call, while the second one takes its time to let her in.
#[test]
fn what_the_system_allows_for_one_call_changes_nothing_in_the_next() {
    let (mut phone, eyes) = connected();
    assert!(phone.client.calls_from_1x(None));
    // She comes in quiet, or she would want to be heard there anyway.
    phone.camera(Act::JoinMuted(true));
    let join = goes_over(&mut phone);
    phone.client.hints();
    phone.camera(Act::Mute(false));
    phone.camera(Act::Camera(true));
    let hints = phone.client.hints();
    assert!(hints.contains(&Hint::Microphone) && hints.contains(&Hint::Camera));
    assert!(phone.client.call().unwrap().wants_microphone);
    comes_in(&mut phone, &join);
    assert!(!phone.client.call().unwrap().wants_microphone);
    phone.call(|client, now| client.microphone(true, now));
    phone.call(|client, now| client.camera(true, now));
    goes_on(&mut phone);
    let call = phone.client.call().unwrap();
    assert!(call.is_muted && !phone.sees_camera());
    assert!(eyes.all.lock().unwrap().is_empty());

    // In the same call it counts, however long the other one takes.
    let (mut phone, eyes) = connected();
    assert!(phone.client.calls_from_1x(None));
    phone.camera(Act::JoinMuted(true));
    goes_over(&mut phone);
    phone.camera(Act::Mute(false));
    phone.camera(Act::Camera(true));
    phone.call(|client, now| client.microphone(true, now));
    phone.call(|client, now| client.camera(true, now));
    phone.until("being heard and seen", |phone| {
        !phone.client.call().unwrap().is_muted && eyes.are_open() && phone.sees_camera()
    });
}

#[test]
fn whoever_mutes_themselves_on_the_way_is_not_heard_in_the_next_call() {
    // Whoever wants to hear nothing doesn't want to be heard either.
    for quiet in [Act::Mute(true), Act::Deafen(true)] {
        let (mut phone, ..) = on_the_way();
        assert!(phone.client.calling.coming.as_ref().unwrap().heard);
        phone.camera(quiet);
        assert!(!phone.client.calling.coming.as_ref().unwrap().heard);
    }

    // Nor by an answer to the question from the call before.
    let (mut phone, _) = connected();
    assert!(phone.client.call().unwrap().wants_microphone);
    phone.camera(Act::JoinMuted(true));
    phone.camera(Act::Join(id("general")));
    assert!(!phone.client.call().unwrap().wants_microphone);
}

#[test]
fn a_late_answer_about_the_microphone_unmutes_nobody_who_fell_silent() {
    for quiet in [Act::Mute(true), Act::Deafen(true)] {
        let is_deaf = quiet == Act::Deafen(true);
        let room = Seats::default();
        let mut phone = in_this_room(room.clone(), |hosts| hosts, Client::with_camera);
        // The question of the system still stands there.
        assert!(phone.client.call().unwrap().wants_microphone);
        phone.camera(quiet);
        assert!(!phone.client.call().unwrap().wants_microphone);
        phone.call(|client, now| client.microphone(true, now));
        goes_on(&mut phone);
        assert!(!told(&room, "t").contains(&false), "they are heard");
        let call = phone.client.call().unwrap();
        assert_eq!((call.is_muted, call.is_deafened), (true, is_deaf));
        // It is still theirs to change.
        phone.camera(Act::Mute(false));
        phone.until("being heard", |_| told(&room, "t").last() == Some(&false));
    }
}

#[test]
fn a_camera_that_is_just_starting_stays_off_once_the_app_is_left() {
    let (room, eyes) = (Seats::default(), Eyes::default());
    let own = eyes.clone();
    let mut phone = in_this_room(
        room.clone(),
        move |hosts| Hosts {
            camera: Arc::new(own.clone()),
            ..hosts
        },
        Client::with_camera,
    );
    phone.client.calls_from_1x(None);
    phone.camera(Act::Camera(true));
    // The engine stands still, because it waits for the room to hear this.
    let still = room.1.lock().unwrap();
    phone.camera(Act::Mute(true));
    phone.call(|client, now| client.camera(true, now));
    phone.call(|client, now| client.shown(false, now));
    drop(still);
    goes_on(&mut phone);
    phone.until("its end", |phone| !eyes.are_open() && !phone.sees_camera());
    phone.call(|client, now| client.shown(true, now));
    let said = status(&mut phone.client);
    assert!(said.starts_with("Your camera went off"), "{said}");
    goes_on(&mut phone);
    assert!(!eyes.are_open() && !phone.sees_camera());
}

#[test]
fn whoever_holds_the_button_is_heard_only_as_long_as_that() {
    let (mut phone, _) = connected();
    phone.call(|client, now| client.microphone(true, now));
    let sends = |phone: &mut Phone| {
        let view = phone.client.engine().unwrap().view();
        let view = view.borrow();
        view.transmitting
    };
    phone.camera(Act::Mute(false));
    phone.until("their voice", sends);
    phone.camera(Act::PushToTalk(true));
    phone.until("silence", |phone| !sends(phone));
    let first = |phone: &Phone| phone.client.call().unwrap().buttons().remove(0);
    assert_eq!(first(&phone).1, "Hold to talk");
    phone.camera(Act::Talk(true));
    phone.until("their voice", sends);
    assert!(phone.client.call().unwrap().is_talking);
    phone.camera(Act::Talk(false));
    phone.until("silence", |phone| !sends(phone));
    // The finger is gone in every other way too, and nobody is heard by themselves later.
    let ways: [fn(&mut Phone); 3] = [
        |phone| {
            phone.camera(Act::Mute(true));
            assert!(!phone.client.call().unwrap().is_talking);
            phone.until("being muted", |phone| phone.client.call().unwrap().is_muted);
            phone.camera(Act::Mute(false));
        },
        |phone| {
            phone.call(|client, now| client.shown(false, now));
            phone.call(|client, now| client.shown(true, now));
        },
        |phone| {
            phone.camera(Act::PushToTalk(false));
            phone.camera(Act::PushToTalk(true));
        },
    ];
    for lets_go in ways {
        // Nobody can hold it before it is there again.
        phone.until("the button", |phone| phone.client.call().unwrap().holds);
        phone.camera(Act::Talk(true));
        phone.until("their voice", sends);
        lets_go(&mut phone);
        assert!(!phone.client.call().unwrap().is_talking);
        phone.until("silence", |phone| !sends(phone));
    }
}

#[test]
fn the_button_is_let_go_when_the_server_ends_what_it_was_for() {
    type Way = (&'static str, fn(&mut Phone));
    let ways: [Way; 4] = [
        ("someone puts them out", |phone| {
            phone.changed(fixtures::call(3, &[("theo", 1)]));
        }),
        ("they may not speak any more", |phone| {
            let mut call = fixtures::call(3, &[("theo", 1), ("mira", 4)]);
            call["participants"][1]["rights"]["speak"] = false.into();
            phone.changed(call);
        }),
        ("they are in another call", |phone| {
            phone.camera(Act::Join(id("general")));
            phone.until("the second wish to join", |phone| {
                phone.left("calls.start").len() == 2
            });
            let join = phone.left("calls.start").remove(1);
            let mut entered = fixtures::call(1, &[("mira", 1)]);
            (entered["id"], entered["channel"]) = ("c2".into(), "general".into());
            let joined = json!({"type": "joined", "call": entered, "generation": 1,
                "created": true});
            phone.done(&join, joined);
        }),
        ("they hear nothing", |phone| {
            phone.camera(Act::Deafen(true));
        }),
    ];
    for (why, ends) in ways {
        let (mut phone, _) = connected();
        phone.call(|client, now| client.microphone(true, now));
        phone.camera(Act::PushToTalk(true));
        phone.until("the button", |phone| phone.client.call().unwrap().holds);
        phone.camera(Act::Talk(true));
        goes_on(&mut phone);
        assert!(phone.client.call().unwrap().is_talking, "{why}");
        ends(&mut phone);
        // There is still something to show, and the button in it isn't pressed.
        phone.until(why, |phone| !phone.client.call().unwrap().is_talking);
    }
}

#[test]
fn a_notice_behind_another_app_does_not_count() {
    let (mut phone, _) = connected();
    let notice = |phone: &Phone| {
        let view = phone.client.engine().unwrap().view();
        let view = view.borrow();
        view.transcription.as_ref().map(|about| about.notice)
    };
    let mut call = fixtures::call(3, &[("theo", 1), ("mira", 4)]);
    call["transcript"] = "t1".into();
    phone.changed(call);
    let is = |wanted| move |phone: &mut Phone| notice(phone) == Some(wanted);
    phone.until("the transcript", is(TranscriptNotice::Missing));
    // The app has drawn it, and they go to another one at once.
    phone.client.notice_shown(true);
    phone.until("the beginning of its time", is(TranscriptNotice::Showing));
    phone.call(|client, now| client.shown(false, now));
    phone.until("the end of its time", is(TranscriptNotice::Missing));
    phone.client.notice_shown(true);
    goes_on(&mut phone);
    assert_eq!(notice(&phone), Some(TranscriptNotice::Missing));
    // It begins anew when they are back.
    phone.call(|client, now| client.shown(true, now));
    phone.until("its time once more", is(TranscriptNotice::Showing));
    phone.until("having stood", is(TranscriptNotice::Stood));
}

#[test]
fn someone_is_not_heard_by_one_person_alone() {
    let (mut phone, _) = connected();
    phone.press("Sound and people");
    // The first row is the heading, and nobody else is here.
    let theo = |phone: &mut Phone| view(&mut phone.client).rows.remove(1);
    let row = theo(&mut phone);
    assert_eq!((row.check, row.detail.as_str()), (Some(true), ""));
    phone.act(&row.tap.unwrap().0);
    let row = theo(&mut phone);
    let quiet = (Some(false), "Only you don’t hear them");
    assert_eq!((row.check, row.detail.as_str()), quiet);
    // The page goes with the call.
    phone.camera(Act::Leave);
    phone.until("its end", |phone| phone.client.call().is_none());
    assert_ne!(view(&mut phone.client).shape.title, "Sound and people");
}

#[test]
fn whoever_left_the_app_is_told_that_their_camera_is_off() {
    let (mut phone, _) = filming();
    phone.call(|client, now| client.shown(false, now));
    phone.call(|client, now| client.shown(true, now));
    let said = status(&mut phone.client);
    assert!(said.starts_with("Your camera went off"), "{said}");
}

/// The `choices.json` of somebody who chose this for calls in 1.x.
fn chose(voice: &Value) -> String {
    json!({"format": "aulora-choices-handoff", "version": 1, "voice": voice}).to_string()
}

/// As both apps say what 1.x has left.
fn left_by_1x(phone: &mut Phone, text: Option<&str>) {
    phone.call(|client, now| client.choices_from_1x(text, now).0);
}

#[test]
fn nobody_shows_a_hidden_room_without_being_asked() {
    let effect = |effect: &str| Some(Some(chose(&json!({"backgroundEffect": effect}))));
    // What 1.x has left, and whether the camera asks. Only two reasons let it go on at once.
    let cases = [
        ("it hasn't been read yet", None, true),
        ("there was no 1.x", Some(None), false),
        ("it can't be read", Some(Some(String::new())), true),
        (
            "it makes no sense",
            Some(Some("{\"voice\": 7}".into())),
            true,
        ),
        ("they hid their room", effect("blur"), true),
        ("they hid it behind a picture", effect("image"), true),
        ("they hid it in an unknown way", effect("later"), true),
        ("they hid nothing", effect("none"), false),
        ("they chose nothing", Some(Some(chose(&Value::Null))), false),
    ];
    for (why, left, asks) in cases {
        let (mut phone, eyes) = connected();
        if let Some(left) = &left {
            left_by_1x(&mut phone, left.as_deref());
        }
        phone.client.hints();
        phone.camera(Act::Camera(true));
        let is_asked = view(&mut phone.client).shape.title == "Turn on the camera?";
        assert_eq!(is_asked, asks, "{why}");
        let asks_system = phone.client.hints().contains(&Hint::Camera);
        assert_eq!(asks_system, !asks, "{why}");
        if !asks {
            continue;
        }
        // "Leave it off" is the first button, and it does that.
        phone.press("Leave it off");
        assert!(view(&mut phone.client).shape.call);
        // Also if the app asked the system anyway, nothing opens.
        phone.call(|client, now| client.camera(true, now));
        phone.camera(Act::Camera(true));
        phone.press("Turn on the camera anyway");
        assert!(!eyes.are_open(), "the system wasn't asked yet");
        assert!(phone.client.hints().contains(&Hint::Camera));
        phone.call(|client, now| client.camera(true, now));
        phone.until("the camera", |phone| eyes.are_open() && phone.sees_camera());
        // The answer stays, also over what 1.x has left, which may only be known by now.
        assert!(phone.client.call_settings().background_shown);
        let blur = chose(&json!({"backgroundEffect": "blur"}));
        left_by_1x(&mut phone, Some(&blur));
        assert!(phone.client.call_settings().background_shown);
        phone.camera(Act::Camera(false));
        phone.camera(Act::Camera(true));
        assert!(view(&mut phone.client).shape.call, "nobody is asked twice");
    }
}

#[test]
fn an_open_question_says_only_what_is_known() {
    let blur = chose(&json!({"backgroundEffect": "blur"}));
    for (left, hid) in [(None, false), (Some(blur), true)] {
        let (mut phone, eyes) = connected();
        let says_hid = |phone: &mut Phone| {
            let shape = view(&mut phone.client).shape;
            assert_eq!(shape.title, "Turn on the camera?");
            shape.text.unwrap().starts_with("You hid your background")
        };
        phone.camera(Act::Camera(true));
        assert!(!says_hid(&mut phone), "nobody knows that yet");
        left_by_1x(&mut phone, left.as_deref());
        assert_eq!(says_hid(&mut phone), hid);
        assert!(!phone.client.hints().contains(&Hint::Camera));
        assert!(!eyes.are_open());
        phone.press("Turn on the camera anyway");
        assert!(phone.client.hints().contains(&Hint::Camera));
    }
}

#[test]
fn a_refusal_says_where_to_change_it() {
    let (mut phone, eyes) = connected();
    phone.client.calls_from_1x(None);
    phone.camera(Act::Camera(true));
    phone.call(|client, now| client.camera(false, now));
    assert!(status(&mut phone.client).contains("in this phone’s settings"));
    // An answer that comes when nobody waits for it any more opens nothing.
    phone.camera(Act::Camera(true));
    phone.camera(Act::Leave);
    phone.call(|client, now| client.camera(true, now));
    phone.until("the end", |phone| phone.client.call().is_none());
    assert!(!eyes.are_open() && eyes.all.lock().unwrap().is_empty());
}

#[test]
fn only_the_front_camera_is_a_mirror() {
    let (mut phone, eyes) = filming();
    let mirrors = |phone: &Phone| phone.client.engine_settings().mirror_camera;
    assert!(mirrors(&phone));
    phone.camera(Act::TurnAround);
    phone.until("the other camera", |_| eyes.all.lock().unwrap().len() == 2);
    assert_eq!(*eyes.all.lock().unwrap(), [FRONT, BACK]);
    assert!(!mirrors(&phone));
    let names: Vec<_> = phone.client.call().unwrap().buttons();
    let names: Vec<_> = names.into_iter().map(|(_, name)| name).collect();
    assert!(names.contains(&"Use the front camera"), "{names:?}");
    // The next call begins at the front again.
    phone.camera(Act::Leave);
    phone.until("the end", |phone| phone.client.call().is_none());
    let next = phone.client.engine_settings().camera_device_id;
    assert_eq!(next.as_deref(), Some(FRONT));
}

/// See `seeing`: a sink that the engine still has would go on getting pictures.
#[test]
fn others_are_not_loaded_while_the_app_is_in_the_background() {
    let (mut phone, _) = connected();
    let theo = TileKey::Remote(TrackKey {
        seat: SeatIdentity("xtheo1".into()),
        source: Source::Camera,
    });
    let kept = Arc::new(());
    let look = |phone: &mut Phone| {
        let wanted = [(theo.clone(), (320, 240))];
        phone.client.see(&wanted, |_| {
            let own = Arc::clone(&kept);
            Box::new(move |_: Planes<'_>| {
                let _ = &own;
            })
        });
    };
    look(&mut phone);
    assert_eq!(Arc::strong_count(&kept), 2);
    // The app says nothing about the pictures here, and they end all the same.
    phone.call(|client, now| client.shown(false, now));
    assert_eq!(Arc::strong_count(&kept), 1);
    look(&mut phone);
    assert_eq!(Arc::strong_count(&kept), 1);
    phone.call(|client, now| client.shown(true, now));
    look(&mut phone);
    assert_eq!(Arc::strong_count(&kept), 2);
}

#[test]
fn a_small_window_keeps_its_one_picture_in_the_background() {
    let (mut phone, _) = connected();
    let mut call = fixtures::call(3, &[("theo", 1), ("mira", 4), ("ana", 1)]);
    for at in [0, 2] {
        call["participants"][at]["media"]["camera"] = true.into();
    }
    phone.changed(call);
    let pictures = |phone: &Phone| -> Vec<TileKey> {
        let stage = phone.client.call().unwrap().stage.into_iter();
        stage.filter_map(|one| one.picture).collect()
    };
    phone.until("both pictures", |phone| pictures(phone).len() == 2);
    let has_button = |phone: &Phone| {
        let buttons = phone.client.call().unwrap().buttons();
        buttons.iter().any(|(act, _)| *act == Act::Float)
    };
    assert!(!has_button(&phone), "this app has no such window yet");
    phone.client.with_small_window();
    assert!(has_button(&phone));
    let kept = [Arc::new(()), Arc::new(())];
    let look = |phone: &mut Phone| {
        let all = pictures(phone);
        let wanted: Vec<_> = all.iter().map(|tile| (tile.clone(), (320, 240))).collect();
        phone.client.see(&wanted, |tile| {
            let at = all.iter().position(|own| own == tile).unwrap();
            let own = Arc::clone(&kept[at]);
            Box::new(move |_: Planes<'_>| {
                let _ = &own;
            })
        });
    };
    let loaded = || kept.each_ref().map(|own| Arc::strong_count(own) == 2);
    look(&mut phone);
    assert_eq!(loaded(), [true, true]);
    phone.client.floats(true);
    phone.call(|client, now| client.shown(false, now));
    assert_eq!(loaded(), [true, false]);
    look(&mut phone);
    assert_eq!(loaded(), [true, false]);
    // The workspace turns such windows off, because something is wrong with them.
    let mut about = workspace(&[], &[])["workspace"].take();
    about["pipVideoEnabled"] = false.into();
    phone.tell("workspace", "workspace", about.clone());
    assert!(!phone.client.may_float() && !has_button(&phone));
    look(&mut phone);
    assert_eq!(loaded(), [false, false]);
    about["pipVideoEnabled"] = true.into();
    phone.tell("workspace", "workspace", about);
    assert!(phone.client.may_float() && has_button(&phone));
    look(&mut phone);
    assert_eq!(loaded(), [true, false]);
    // Somebody closes it while they are in another app.
    phone.client.floats(false);
    assert_eq!(loaded(), [false, false]);
    phone.call(|client, now| client.shown(true, now));
    look(&mut phone);
    assert_eq!(loaded(), [true, true]);
}
