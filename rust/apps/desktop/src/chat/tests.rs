//! The whole view, with real accounts and a store in memory. The test plays the server, and
//! nothing here ever reaches a network.
use super::*;
use crate::{
    desktop::{
        Desktop,
        tests::{start, type_in, windows},
    },
    people::id_of,
};
use aulora_account::{Do, Event, Kept, Saved, fixtures};
use aulora_api::{
    Code, Failure, Server,
    access::Permission,
    chat::{ChannelSnapshot, Mentions, Window as Messages},
};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_ui_gpui::Shell;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use jiff::civil::date;
use serde_json::{Value, json};
use std::rc::Rc;

fn id(text: &str) -> Id {
    fixtures::id(text)
}

fn message(seq: i64, author: &str, body: &str) -> Message {
    Message {
        id: id(&format!("m{seq}")),
        channel: id("general"),
        seq,
        author: id(author),
        // Far apart, so that each has its name.
        at: 1_800_000_000_000 + seq * 600_000,
        body: Some(body.into()),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Mentions::default(),
        mentions_me: false,
        reactions: vec![],
        replies: None,
        edited_at: None,
        deleted_at: None,
        pinned_at: None,
        system: None,
    }
}

/// Mira's app, with a window on the channel `general`.
struct Stage {
    desktop: Rc<Desktop>,
    people: Entity<People>,
    window: WindowHandle<Shell>,
    socket: u64,
    /// What went to the server on the connection.
    frames: Vec<Value>,
    /// The tickets of questions for names.
    names: Vec<u64>,
    _events: async_channel::Receiver<crate::Event>,
}

impl Stage {
    fn new(cx: &mut TestAppContext) -> Self {
        let (desktop, events) = start(cx);
        // The store has a thread of its own.
        cx.executor().allow_parking();
        let people = cx.update(People::played);
        cx.update(|cx| desktop.connect(people.clone(), cx));
        let opener = desktop.clone();
        cx.update(|cx| crate::open(opener, None, &[], crate::DEFAULT_SIZE, None, cx));
        let window = windows(&desktop, cx)[0];
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_accessibility_activation();
        let mut this = Self {
            desktop,
            people,
            window,
            socket: 0,
            frames: vec![],
            names: vec![],
            _events: events,
        };
        let mira = Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
        };
        let saved = Saved {
            accounts: vec![mira],
            visit: None,
        };
        this.happens(Event::Recalled(Ok(saved)), cx);
        this.wait("a connection", cx, |this, _| this.socket != 0);
        this.hear(
            Server::Welcome {
                epoch: 1_800_000_000_000,
                user: id("mira"),
                session: id("s1"),
            },
            cx,
        );
        this.snapshot("user:mira", 1, fixtures::user(true, &[], false), cx);
        let mut general = fixtures::channel("general", "text", 0);
        let rights = [
            Permission::ViewChannel,
            Permission::ReadHistory,
            Permission::SendMessages,
        ];
        let rights = rights
            .into_iter()
            .fold(0_u64, |all, one| all | (1 << one as u64));
        general["permissions"] = json!(rights.to_string());
        let workspace = fixtures::workspace(&[], &[general]);
        this.snapshot("workspace", 1, workspace, cx);
        let id = this.server(cx);
        let link = format!("aulora://open/{id}/chat/channel/general");
        cx.update(|cx| this.desktop.follow(&link, cx));
        this.wait("the channel's stream", cx, |this, _| {
            let own =
                |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == "chat:general";
            this.frames.iter().any(own)
        });
        this
    }

    /// The account's name in the shell.
    fn server(&self, cx: &mut TestAppContext) -> SharedString {
        cx.update(|cx| id_of(&self.people.read(cx).accounts().all()[0]).unwrap())
    }

    /// Until `done`, which can depend on the store's thread.
    fn wait(
        &mut self,
        what: &str,
        cx: &mut TestAppContext,
        done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        for _ in 0..2_000 {
            cx.run_until_parked();
            for order in cx.update(|cx| self.people.read(cx).orders()) {
                match order {
                    Do::Open { socket, .. } => self.socket = socket,
                    Do::Frame { text, .. } => {
                        self.frames.push(serde_json::from_str(&text).unwrap());
                    }
                    Do::Send { ticket, ask, .. } if ask.path.ends_with("/people.by_id") => {
                        self.names.push(ticket);
                    }
                    _ => {}
                }
            }
            if done(self, cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{what} never came. The server got {:?}", self.frames);
    }

    fn happens(&self, event: Event, cx: &mut TestAppContext) {
        cx.update(|cx| {
            self.people
                .update(cx, |people, cx| people.hear_of(event, cx))
        });
        cx.run_until_parked();
    }

    fn hear(&self, frame: Server, cx: &mut TestAppContext) {
        let socket = self.socket;
        self.happens(Event::Received { socket, frame }, cx);
    }

    fn snapshot(&self, stream: &str, head: i64, data: Value, cx: &mut TestAppContext) {
        let stream = stream.to_owned();
        let frame = Server::Snapshot {
            stream: stream.clone(),
            head,
            data,
        };
        self.hear(frame, cx);
        let cursor = head;
        self.hear(Server::Ready { stream, cursor }, cx);
    }

    /// The channel has these messages, and Mira has read up to `read`.
    fn has(&self, messages: Vec<Message>, read: i64, cx: &mut TestAppContext) {
        let window = Messages {
            messages,
            older: false,
            newer: false,
        };
        let data = serde_json::to_value(ChannelSnapshot { window, read }).unwrap();
        self.snapshot("chat:general", 10, data, cx);
    }

    fn event(&self, seq: i64, message: &Message, cx: &mut TestAppContext) {
        let frame = Server::Event {
            stream: "chat:general".into(),
            seq,
            kind: "message".into(),
            data: Some(serde_json::to_value(message).unwrap()),
        };
        self.hear(frame, cx);
    }

    /// Answers whoever asked for names.
    fn name_everyone(&mut self, cx: &mut TestAppContext) {
        self.wait("a question for names", cx, |this, _| !this.names.is_empty());
        for ticket in std::mem::take(&mut self.names) {
            let all = json!([
                fixtures::person("theo", "Theo Park", None),
                fixtures::person("mira", "Mira Solen", None),
            ]);
            let reply = Some(Reply {
                status: 200,
                body: all.to_string(),
            });
            let refused = None;
            let event = Event::Replied {
                ticket,
                reply,
                refused,
            };
            self.happens(event, cx);
        }
    }

    /// Everything that a screen reader finds in the window.
    fn page(&self, cx: &mut TestAppContext) -> String {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        view.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.debug_a11y_tree_json().unwrap()
        })
    }

    fn press(&self, keys: &str, cx: &mut TestAppContext) {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        view.simulate_keystrokes(keys);
        view.run_until_parked();
    }

    /// The operations with this name that went out.
    fn left(&self, name: &str) -> Vec<&Value> {
        let own = self.frames.iter().filter(|frame| frame["name"] == name);
        own.collect()
    }
}

#[test]
fn a_day_has_the_shortest_name_that_is_clear() {
    let today = date(2026, 12, 28);
    for (day, name) in [
        (today, "Today"),
        (date(2026, 12, 27), "Yesterday"),
        (date(2026, 12, 24), "Thursday, 24 December"),
        (date(2025, 12, 28), "28 December 2025"),
    ] {
        assert_eq!(day_name(day, today), name);
    }
    let new_year = date(2027, 1, 1);
    assert_eq!(day_name(date(2026, 12, 31), new_year), "Yesterday");
}

#[test]
fn a_message_that_is_too_long_says_by_how_much() {
    assert_eq!(why(Unsendable::Empty), None);
    assert!(why(Unsendable::TooLong(1)).unwrap().contains("one"));
    assert!(why(Unsendable::TooLong(12)).unwrap().contains("12"));
}

#[gpui::test]
fn messages_are_read_written_and_sent(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let first = message(1, "theo", "The **tiles** are ready");
    stage.has(vec![first, message(2, "theo", "See you there")], 2, cx);
    stage.name_everyone(cx);
    let page = stage.page(cx);
    assert!(
        page.contains("general") && page.contains("Theo Park"),
        "{page}"
    );
    // The marks are drawn, and not read out.
    assert!(page.contains("The tiles are ready") && !page.contains("**"));

    // The keyboard is in the composer from the start.
    type_in(stage.window, "On my way", cx);
    stage.wait("the signal that Mira types", cx, |this, _| {
        this.frames.iter().any(|frame| frame["kind"] == "typing")
    });
    stage.press("enter", cx);
    stage.wait("the message", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    let sent = stage.left("chat.send")[0].clone();
    assert_eq!(sent["args"]["body"], "On my way");
    assert_eq!(sent["args"]["channel"], "general");
    let page = stage.page(cx);
    assert!(page.contains("Sending…"));
    // The server has it, and says so in both ways.
    let op = id(sent["op"].as_str().unwrap());
    let own = message(3, "mira", "On my way");
    stage.event(11, &own, cx);
    let output = json!({"id": "m3", "seq": 3, "at": own.at});
    stage.hear(Server::Done { op, output }, cx);
    stage.wait("the end of sending", cx, |this, cx| {
        !this.page(cx).contains("Sending…")
    });
    assert!(stage.page(cx).contains("Mira Solen"));
    // Enter sent it once, and the field is empty.
    stage.press("enter", cx);
    assert_eq!(stage.left("chat.send").len(), 1);
}

#[gpui::test]
fn only_what_someone_sees_counts_as_read(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let all = vec![message(1, "theo", "One"), message(2, "theo", "Two")];
    stage.has(all, 1, cx);
    stage.name_everyone(cx);
    assert!(stage.page(cx).contains("Two"));
    // Longer than a glance.
    let read = |stage: &mut Stage, cx: &mut TestAppContext| {
        stage.page(cx);
        std::thread::sleep(Duration::from_millis(600));
        cx.executor().advance_clock(Duration::from_millis(600));
        stage.wait("nothing", cx, |_, _| true);
        let marks = stage.left("chat.mark_read").into_iter();
        marks
            .map(|mark| mark["args"]["seq"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(read(&mut stage, cx), [2]);
    // Another app is in front.
    VisualTestContext::from_window(stage.window.into(), cx).deactivate_window();
    stage.event(11, &message(3, "theo", "Three"), cx);
    assert_eq!(read(&mut stage, cx), [2]);
    let _ = stage.window.update(cx, |_, w, _| w.activate_window());
    cx.run_until_parked();
    assert_eq!(read(&mut stage, cx), [2, 3]);
}

#[gpui::test]
fn lost_access_leaves_only_what_the_person_wrote(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Between us")], 1, cx);
    stage.name_everyone(cx);
    type_in(stage.window, "Half a thought", cx);
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "chat:general".into();
    stage.hear(Server::Closed { stream, error }, cx);
    let (notice, detail) = cx.pending_prompt().unwrap();
    assert_eq!(notice, "Some of your work couldn’t come along");
    assert!(detail.contains("Half a thought") && !detail.contains("Between us"));
    assert!(!stage.page(cx).contains("Between us"));
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
}
