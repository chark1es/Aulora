//! Notices in the whole app, with real accounts. The test plays the server, and GPUI's test
//! platform the system.
use super::*;
use crate::chat::tests::{ELSEWHERE, Stage, kept, message};
use crate::desktop::tests::settle;
use crate::update::tests as update;
use aulora_account::fixtures;
use aulora_api::{Server, SessionOver};
use aulora_client_notices::{Kind, Place, Sounds};
use gpui::{SystemNotificationResponse, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

#[test]
fn a_time_stands_after_the_body() {
    let mut notice = Notice {
        id: "n".into(),
        account: 1,
        kind: Kind::Meeting,
        place: Place::ForYou,
        title: "Trail plan is planned".into(),
        body: "You are invited.".into(),
        when: Some(1_800_000_000_000),
        group: "g".into(),
        cue: None,
        until: None,
    };
    let utc = || jiff::tz::TimeZone::UTC;
    let words = "You are invited. Friday, 15 January, 08:00";
    assert_eq!(body(&notice, utc()), words);
    notice.body.clear();
    assert_eq!(body(&notice, utc()), "Friday, 15 January, 08:00");
    notice.when = None;
    assert_eq!(body(&notice, utc()), "");
}

/// Everything that is asked once before anything can be announced.
fn know(stage: &mut Stage, cx: &mut TestAppContext) {
    let choices = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
        "noConnections": false, "channels": [], "next": null});
    stage.answer("notifications.preferences", &choices, cx);
    let status = json!({"choice": "automatic",
        "presence": {"user": "mira", "status": "online", "text": null, "version": 1}});
    stage.answer("people.status", &status, cx);
    stage.answer("chat.unread", &json!([counts(0, 7)]), cx);
    stage.answer("connections.list", &json!([]), cx);
    stage.snapshot("for_you:mira", 1, json!({"entries": []}), cx);
}

fn counts(unread: u32, cursor: i64) -> Value {
    let last = (unread > 0).then(|| message(1, "theo", ""));
    let (at, seq) = (last.as_ref().map(|one| one.at), last.map(|one| one.seq));
    json!({"channel": "general", "read": 0, "unread": unread, "mentions": unread,
        "massMentions": 0, "threads": 0, "lastAt": at, "lastSeq": seq,
        "lastAuthor": "theo", "cursor": cursor})
}

/// Theo names Mira in `general`, while another app is in front.
fn mention(stage: &mut Stage, cx: &mut TestAppContext) {
    VisualTestContext::from_window(stage.window.into(), cx).deactivate_window();
    let frame = Server::Event {
        stream: "activity:general".into(),
        seq: 8,
        kind: "activity".into(),
        data: Some(counts(1, 8)),
    };
    stage.hear(frame, cx);
    let mut own = message(1, "theo", "@Mira look");
    own.mentions_me = true;
    let window = json!({"messages": [own], "older": false, "newer": false});
    stage.answer("chat.history", &window, cx);
}

/// Opens a page of the server, as a link does.
fn go(stage: &Stage, page: &str, cx: &mut TestAppContext) {
    let link = format!("aulora://open/{}/{page}", stage.server(cx));
    cx.update(|cx| stage.desktop.follow(&link, cx));
    cx.run_until_parked();
}

/// What the window in front shows.
fn route(stage: &Stage, cx: &mut TestAppContext) -> String {
    let window = stage.window;
    window.update(cx, |_, w, _| w.activate_window()).unwrap();
    cx.run_until_parked();
    let seen = window.update(cx, |shell, w, cx| shell.in_front(w, cx));
    seen.unwrap().pop().unwrap().route.to_string()
}

#[gpui::test]
fn a_mention_is_announced_and_a_click_leads_to_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    assert_eq!(route(&stage, cx), "for-you");
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    let shown = cx.delivered_system_notifications();
    assert_eq!(shown.len(), 1);
    assert_eq!(&*shown[0].title, "Theo Park in #general");
    assert_eq!(&*shown[0].body, "@Mira look");
    // The page that is open has it, too.
    assert!(
        stage
            .page(cx)
            .contains("Mark as seen: Theo Park in #general")
    );

    let response = SystemNotificationResponse {
        tag: shown[0].tag.clone(),
        action_id: None,
    };
    cx.simulate_system_notification_response(response);
    let mut clicked = None;
    while let Ok(event) = stage.events.try_recv() {
        if matches!(event, Event::Notice(_)) {
            clicked = Some(event);
        }
    }
    let clicked = clicked.expect("a click");
    cx.update(|cx| stage.desktop.handle(clicked, cx));
    cx.run_until_parked();
    assert_eq!(route(&stage, cx), "chat/channel/general");
    // Whatever comes later, nobody hears of it twice.
    assert_eq!(cx.shown_system_notifications().len(), 1);
}

#[gpui::test]
fn the_keyboard_alone_goes_from_the_list_to_the_message(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    stage.answer("chat.threads", &json!({"items": [], "next": null}), cx);
    assert!(stage.page(cx).contains("Nothing waits for you."));
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    route(&stage, cx);
    let row = "New, Theo Park in #general, @Mira look";
    for _ in 0..60 {
        if stage.focused(cx).starts_with(row) {
            break;
        }
        stage.press("tab", cx);
    }
    assert!(stage.focused(cx).starts_with(row), "{}", stage.page(cx));
    stage.press("enter", cx);
    assert_eq!(route(&stage, cx), "chat/channel/general");
}

#[gpui::test]
fn the_list_of_channels_leads_there_and_says_how_much_waits(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    route(&stage, cx);
    stage.tab_to("For you", cx);
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    route(&stage, cx);
    stage.tab_to("For you, 1 waiting", cx);
    stage.press("enter", cx);
    assert_eq!(route(&stage, cx), "for-you");
}

#[gpui::test]
fn a_switch_answers_the_keyboard_and_says_what_it_is(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "notifications", cx);
    route(&stage, cx);
    stage.tab_to("Show notifications", cx);
    stage.press("space", cx);
    let on = |cx: &mut TestAppContext| {
        cx.update(|cx| stage.desktop.alerts().unwrap().read(cx).settings().on)
    };
    assert!(!on(cx));
    mention(&mut stage, cx);
    // Nobody asks for a name that no notice needs.
    let theo = json!([fixtures::person("theo", "Theo Park", None)]);
    assert!(!stage.is_asked("people.by_id", &theo));
    assert!(cx.shown_system_notifications().is_empty());
}

/// Whoever had no sounds in 1.x comes with all of them switched off.
#[gpui::test]
fn every_sound_can_be_switched_on_again(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    let alerts = cx.update(|_| stage.desktop.alerts().unwrap());
    let off = Sounds::of_1x(&json!({"enabled": false})).unwrap();
    alerts.update(cx, |alerts, cx| alerts.set(|own| own.sounds = off, cx));
    go(&stage, "notifications", cx);
    route(&stage, cx);
    for name in [
        "Messages",
        "Mentions",
        "Incoming call",
        "Call connects",
        "Someone joins",
        "Someone leaves",
    ] {
        stage.tab_to(name, cx);
        stage.press("space", cx);
    }
    let sounds = alerts.read_with(cx, |alerts, _| alerts.settings().sounds);
    assert_eq!(sounds, Sounds::default());
}

/// GPUI stops a test as soon as two things on a page have the same ID.
#[gpui::test]
fn a_screen_reader_finds_every_setting_that_can_be_opened(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "notifications", cx);
    route(&stage, cx);
    stage.tab_to("Quiet hours", cx);
    stage.press("space", cx);
    assert!(stage.reads("They begin on", cx));
    let words = "These are only for this device. During quiet times messages still count.";
    assert!(stage.reads(words, cx));
    stage.tab_to("general, As the workspace", cx);
    stage.press("enter", cx);
    // Now its own answers are there too, beside those of the workspace.
    stage.tab_to("As the workspace", cx);
}

#[gpui::test]
fn signing_out_takes_its_notices_away(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    cx.update(|cx| {
        let people = stage.people.clone();
        people.update(cx, |people, cx| people.sign_out(number, cx));
    });
    cx.run_until_parked();
    assert!(cx.delivered_system_notifications().is_empty());
}

#[gpui::test]
fn a_session_that_is_over_takes_its_notices_away(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    let reason = Some(SessionOver::PasswordChanged);
    stage.hear(Server::SignInRequired { reason }, cx);
    assert!(cx.delivered_system_notifications().is_empty());
}

#[gpui::test]
fn one_account_is_heard_while_another_waits_for_its_password(cx: &mut TestAppContext) {
    let mut stage = Stage::beside(vec![kept(ELSEWHERE, "mira")], cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    stage.ends_elsewhere(cx);
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    assert_eq!(cx.delivered_system_notifications().len(), 1);
}

/// A click on a notice of the version before would lead nowhere.
#[gpui::test]
fn a_restart_takes_the_notices_away(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    know(&mut stage, cx);
    go(&stage, "for-you", cx);
    let updating = cx.update(|cx| update::offered(&stage.desktop, cx));
    mention(&mut stage, cx);
    stage.name_everyone(cx);
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    let mut restarts = cx.expect_restart();
    cx.update(|cx| stage.desktop.request_restart(cx));
    settle(&stage.people, cx);
    // Until the new version is in its place, this one can go on after all.
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    assert_eq!(restarts.try_recv(), Ok(None));
    cx.update(|cx| update::exchange(&updating, cx));
    settle(&stage.people, cx);
    assert!(cx.delivered_system_notifications().is_empty());
    assert!(restarts.try_recv().unwrap().is_some());
}

/// Where 1.x has left its sounds, and 2.0 keeps its settings.
struct Room(std::path::PathBuf);

impl Room {
    fn new(test: &str) -> Self {
        let name = format!("aulora-notices-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let theirs = folder.join("theirs/migration/v1");
        std::fs::create_dir_all(&theirs).unwrap();
        let sounds = json!({"enabled": true, "volume": 0.3, "events": {"call-ring": false}});
        let choices = json!({"format": "aulora-choices-handoff", "version": 1, "theme": null,
            "messageAlignment": null, "voice": null, "sounds": sounds});
        std::fs::write(theirs.join("choices.json"), choices.to_string()).unwrap();
        Self(folder)
    }

    fn past(&self) -> Past {
        let places = aulora_from_1x::Places {
            data: Some(self.0.join("theirs")),
            web: None,
            cache: None,
        };
        Past::open(&self.0.join("ours"), &places).unwrap()
    }

    /// The app starts, and finds what 1.x has left.
    fn start(&self, file: NoticesFile, cx: &mut TestAppContext) -> Sounds {
        let stage = Stage::new(cx);
        let model = cx.update(|_| stage.desktop.alerts().unwrap());
        cx.update(|cx| take_when_read(file, &stage.people, &model, cx));
        let past = self.past();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        cx.run_until_parked();
        model.read_with(cx, |model, _| model.settings().sounds)
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[gpui::test]
fn the_sounds_of_the_earlier_app_go_on_until_somebody_chooses_others(cx: &mut TestAppContext) {
    let room = Room::new("take");
    let file = || NoticesFile::in_dir(room.0.join("ours"));
    let sounds = room.start(file(), cx);
    assert!(!sounds.ring && sounds.message && sounds.volume == 30);
    let saved = file().load().unwrap().unwrap();
    let saved: Settings = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved.sounds, sounds);
    assert!(room.past().sounds().is_none(), "that is over");
}

#[gpui::test]
fn what_somebody_chose_here_counts_more_than_the_earlier_app(cx: &mut TestAppContext) {
    let room = Room::new("own");
    let file = || NoticesFile::in_dir(room.0.join("ours"));
    let own = serde_json::to_string(&Settings::default()).unwrap();
    file().save(&own).unwrap();
    assert!(room.start(file(), cx).ring);
    assert_eq!(file().load().unwrap(), Some(own));
    assert!(room.past().sounds().is_none());
}

#[gpui::test]
fn sounds_that_could_not_be_saved_are_offered_again(cx: &mut TestAppContext) {
    let room = Room::new("full");
    // No folder can be made below a file.
    let blocked = room.0.join("blocked");
    std::fs::write(&blocked, "").unwrap();
    room.start(NoticesFile::in_dir(blocked.join("ours")), cx);
    assert!(room.past().sounds().is_some());
}
