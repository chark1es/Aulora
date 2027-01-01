//! The model against an account whose server is the test, and a system that writes down what it
//! is told.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use aulora_client_notices::{Badge, Cue, Notice, Place, Settings, View};
use aulora_feature::fixtures::{Played, SERVER, access, channel, id, person};
use aulora_workspace::Route;
use gpui::{App, Context, Entity, TestAppContext};
use serde_json::{Value, json};

use crate::{Model, Opened, System, model::RING};

fn pass(time: Duration, cx: &mut TestAppContext) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

#[derive(Default)]
struct Told {
    screen: RefCell<Vec<Notice>>,
    cues: RefCell<Vec<Cue>>,
    badge: Cell<Badge>,
    front: RefCell<Vec<View>>,
    kept: Cell<usize>,
}

struct Fake(Rc<Told>);

impl System for Fake {
    fn show(&self, notice: &Notice, _: &mut App) {
        self.0.screen.borrow_mut().push(notice.clone());
    }
    fn hide(&self, id: &str, _: &mut App) {
        self.0.screen.borrow_mut().retain(|one| one.id != id);
    }
    fn play(&self, cue: Cue, _: u8, _: &mut App) {
        self.0.cues.borrow_mut().push(cue);
    }
    fn badge(&self, badge: Badge, _: &mut App) {
        self.0.badge.set(badge);
    }
    fn count(&self, _: u64, _: &mut App) {}
    fn front(&self, _: &mut App) -> Option<Vec<View>> {
        Some(self.0.front.borrow().clone())
    }
    fn keep(&self, _: &Settings, _: &mut App) {
        self.0.kept.set(self.0.kept.get() + 1);
    }
    fn tell(&self, words: &str, _: &mut App) {
        panic!("{words}");
    }
}

struct Stage {
    server: Entity<Played>,
    model: Entity<Model>,
    told: Rc<Told>,
}

const NOW: i64 = 1_800_000_000_000;

impl Stage {
    /// Mira is in `general`, and all that has to be known first is known.
    fn new(cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        cx.run_until_parked();
        let told = Rc::new(Told::default());
        let system = Rc::new(Fake(told.clone()));
        let model = cx.update(|cx| Model::start(Settings::default(), system, cx));
        let this = Self {
            server,
            model,
            told,
        };
        let mut general = channel("general", "text", 0);
        general["permissions"] = json!("1125899906842623");
        this.play(cx, |server, cx| {
            server.event(
                "workspace",
                2,
                "access",
                Some(access(&[general], false)),
                cx,
            );
        });
        let choices = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
            "noConnections": false, "channels": [], "next": null});
        let status = json!({"choice": "automatic", "presence": {"user": "mira",
            "status": "online", "text": null, "version": 1}});
        this.play(cx, |server, cx| {
            server.answer("notifications.preferences", &choices, cx);
            server.answer("people.status", &status, cx);
            server.answer("chat.unread", &json!([counts(0, 7)]), cx);
        });
        this
    }

    fn play(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Played, &mut Context<Played>)) {
        self.server.update(cx, act);
        cx.run_until_parked();
        // The app does this whenever the accounts change.
        self.model.update(cx, |model, cx| {
            let behind = aulora_feature::accounts(cx).is_some_and(|all| model.is_behind(all));
            if behind {
                model.look(cx);
            }
        });
        cx.run_until_parked();
    }

    fn say(&self, cx: &mut TestAppContext) {
        self.play(cx, |server, cx| {
            server.event("activity:general", 8, "activity", Some(counts(1, 8)), cx);
        });
        if !self
            .server
            .read_with(cx, |server, _| server.is_asked("chat.history"))
        {
            return;
        }
        let message = json!({"id": "m1", "channel": "general", "seq": 1, "author": "theo",
            "at": NOW + 1, "body": "hello", "thread": null, "replyTo": null, "attachments": [],
            "mentions": {}, "mentionsMe": false, "reactions": [], "replies": null,
            "editedAt": null, "deletedAt": null, "pinnedAt": null, "system": null});
        let window = json!({"messages": [message], "older": false, "newer": false});
        self.play(cx, |server, cx| server.answer("chat.history", &window, cx));
        let theo = json!([person("theo", "Theo Park", None)]);
        self.play(cx, |server, cx| server.answer("people.by_id", &theo, cx));
    }

    /// Theo calls Mira.
    fn rings(&self, cx: &mut TestAppContext) {
        self.calls(cx);
        let theo = json!([person("theo", "Theo Park", None)]);
        self.play(cx, |server, cx| server.answer("people.by_id", &theo, cx));
    }

    /// The server says so, and nobody has asked yet who that is.
    fn calls(&self, cx: &mut TestAppContext) {
        let theo = json!({"user": "theo", "generation": 1, "identity": "theo", "guest": null,
            "joinedAt": 1, "media": {"muted": false, "deafened": false, "camera": false,
            "sharing": false}, "silenced": false, "client": null, "rights": null});
        let call = json!({"id": "k", "channel": "general", "kind": "voice", "status": "ringing",
            "initiator": "theo", "version": 1, "room": 1, "startedAt": 1, "ringing": ["mira"],
            "sharer": null, "participants": [theo], "aloneDeadline": null,
            "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
            "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 1});
        self.play(cx, |server, cx| {
            let none = json!({"available": true, "calls": []});
            server.snapshot("calls", 1, none, cx);
            let new = json!({"id": "k", "call": call});
            server.event("calls", 2, "call", Some(new), cx);
        });
    }

    fn titles(&self) -> Vec<String> {
        let screen = self.told.screen.borrow();
        screen.iter().map(|one| one.title.clone()).collect()
    }
}

fn counts(unread: u32, cursor: i64) -> Value {
    let last = (unread > 0).then_some(NOW + 1);
    let seq = (unread > 0).then_some(1);
    json!({"channel": "general", "read": 0, "unread": unread, "mentions": 0,
        "massMentions": 0, "threads": 0, "lastAt": last, "lastSeq": seq,
        "lastAuthor": "theo", "cursor": cursor})
}

fn general() -> Place {
    Place::Channel {
        channel: id("general"),
        message: None,
    }
}

#[gpui::test]
fn a_message_is_shown_heard_and_counted_once(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.say(cx);
    assert_eq!(stage.titles(), ["Theo Park in #general"]);
    assert_eq!(*stage.told.cues.borrow(), [Cue::Message]);
    let badge = Badge {
        count: 0,
        dot: true,
    };
    assert_eq!(stage.told.badge.get(), badge);
    let opened = Rc::new(RefCell::new(vec![]));
    let heard = opened.clone();
    cx.update(|cx| {
        let hears = cx.subscribe(&stage.model, move |_, opened: &Opened, _| {
            heard.borrow_mut().push(opened.place.clone());
        });
        hears.detach();
    });
    let id = stage.told.screen.borrow()[0].id.clone();
    stage.model.update(cx, |model, cx| model.clicked(&id, cx));
    cx.run_until_parked();
    let place = Place::Channel {
        channel: self::id("general"),
        message: Some(self::id("m1")),
    };
    assert_eq!(*opened.borrow(), [place]);
}

#[gpui::test]
fn what_a_window_shows_is_silent(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let account = cx.update(|cx| aulora_feature::account(SERVER, cx).unwrap().number());
    let place = general();
    stage.told.front.replace(vec![View { account, place }]);
    stage.say(cx);
    assert!(stage.titles().is_empty() && stage.told.cues.borrow().is_empty());
}

#[gpui::test]
fn a_call_has_one_sound_whoever_plays_it(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let rings = |stage: &Stage| std::mem::take(&mut *stage.told.cues.borrow_mut()).len();
    let loud = |cx: &mut TestAppContext| stage.model.read_with(cx, |model, _| model.ringing());
    stage.rings(cx);
    assert_eq!(stage.titles(), ["Theo Park is calling"]);
    assert_eq!((loud(cx), rings(&stage)), (Some(70), 1));
    pass(RING, cx);
    assert_eq!(rings(&stage), 1);

    // A window with the call is there, and the app plays it by itself.
    stage
        .model
        .update(cx, |model, cx| model.rings_itself(true, cx));
    pass(RING * 3, cx);
    assert_eq!((loud(cx), rings(&stage)), (Some(70), 0));
    // It can't after all.
    stage
        .model
        .update(cx, |model, cx| model.rings_itself(false, cx));
    assert_eq!(rings(&stage), 1);

    // Someone doesn't want to hear it, and then does.
    let set = |on: bool, cx: &mut TestAppContext| {
        stage
            .model
            .update(cx, |model, cx| model.set(|own| own.sounds.ring = on, cx));
        pass(RING, cx);
    };
    set(false, cx);
    assert_eq!((loud(cx), rings(&stage)), (None, 0));
    set(true, cx);
    assert_eq!((loud(cx), rings(&stage)), (Some(70), 2));

    stage.play(cx, |server, cx| {
        let over = json!({"id": "k", "call": null});
        server.event("calls", 3, "call", Some(over), cx);
    });
    assert_eq!(loud(cx), None);
    rings(&stage);
    pass(RING * 3, cx);
    assert!(!stage.told.cues.borrow().contains(&Cue::Ring));
}

#[gpui::test]
fn settings_are_kept_and_closing_takes_notices_away(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.model.update(cx, |model, cx| {
        model.set(|own| own.sounds.message = false, cx);
        // The same again is nothing to write.
        model.set(|own| own.sounds.message = false, cx);
    });
    assert_eq!(stage.told.kept.get(), 1);
    stage.say(cx);
    assert!(stage.told.cues.borrow().is_empty());
    assert_eq!(stage.titles().len(), 1);
    let waits = stage.model.update(cx, |model, cx| model.close(cx));
    assert!(waits.is_none(), "this one hides them at once");
    assert!(stage.titles().is_empty());
}

/// The system takes its time to take away what it shows, and the app waits for that.
#[gpui::test]
fn whatever_comes_while_the_app_ends_is_neither_shown_nor_heard(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let access = cx.update(|cx| aulora_feature::account(SERVER, cx).unwrap());
    let route = |id: &str| Route::object("mail", "letter", id).unwrap();
    let notify = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| access.notify("Export", "Done", route(id), cx));
        cx.run_until_parked();
    };
    notify("l1", cx);
    assert_eq!(stage.titles(), ["Export"]);
    let waits = stage.model.update(cx, |model, cx| model.close(cx));
    assert!(waits.is_none() && stage.titles().is_empty());
    stage.told.cues.borrow_mut().clear();
    notify("l2", cx);
    stage.say(cx);
    stage.calls(cx);
    pass(RING * 2, cx);
    assert!(stage.titles().is_empty(), "{:?}", stage.titles());
    assert!(stage.told.cues.borrow().is_empty());
    let loud = stage.model.read_with(cx, |model, _| model.ringing());
    assert_eq!(loud, None);
}

#[gpui::test]
fn signing_out_leaves_nothing(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.say(cx);
    stage.play(cx, |server, cx| server.sign_out(cx));
    assert!(stage.titles().is_empty());
    assert_eq!(stage.told.badge.get(), Badge::default());
}

#[gpui::test]
fn what_a_feature_says_goes_the_same_way(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let access = cx.update(|cx| aulora_feature::account(SERVER, cx).unwrap());
    let route = Route::object("mail", "letter", "l1").unwrap();
    let say = |words: &'static str, cx: &mut TestAppContext| {
        let route = route.clone();
        cx.update(|cx| access.notify("Export", words, route, cx));
        cx.run_until_parked();
        let screen = stage.told.screen.borrow();
        screen
            .iter()
            .map(|one| one.body.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(say("Done", cx), ["Done"]);
    let place = stage.told.screen.borrow()[0].place.clone();
    let way = cx.update(|cx| crate::way(access.number(), &place, cx));
    let Some(crate::Way::Here(link)) = way else {
        panic!("it leads nowhere");
    };
    assert_eq!(link.route, route);
    // Its page is open in front of someone.
    let seen = aulora_ui_gpui::features::Seen {
        server: SERVER.into(),
        route: route.clone(),
        within: vec![],
    };
    let views = cx.update(|cx| crate::views(&[seen], cx));
    stage.told.front.replace(views);
    assert!(say("Again", cx).is_empty());
}
