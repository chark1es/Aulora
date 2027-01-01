//! The whole view, with real accounts and a store in memory. The test plays the server, and
//! nothing here ever reaches a network.
use super::{
    lane::{day_name, why},
    *,
};
use crate::{
    desktop::{
        Desktop,
        tests::{BUSY, ON_LOOK, compose, settle, start, type_in, windows},
    },
    people::id_of,
    update::tests as update,
};
use aulora_account::{Bytes, Do, Event, Kept, Saved, fixtures};
use aulora_api::{
    Code, Failure, Server, SessionOver,
    access::{Permission, Permissions},
    attachments::{Discard, PART},
    chat::{ChannelSnapshot, Located, Mentions, Reaction, Replies, ThreadView, Window as Messages},
};
use aulora_api_client::{Link, News, Origin, Reply, Secret};
use aulora_client_chat::{text::Unsendable, unread::Total};
use aulora_client_update::Phase;
use aulora_ui_gpui::{
    Shell,
    settings::{Settings, System},
};
use gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, WindowHandle};
use jiff::civil::date;
use serde_json::{Value, json};
use std::{collections::BTreeMap, rc::Rc, time::Duration};

pub(crate) fn id(text: &str) -> Id {
    fixtures::id(text)
}

pub(crate) fn message(seq: i64, author: &str, body: &str) -> Message {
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
pub(crate) struct Stage {
    pub(crate) desktop: Rc<Desktop>,
    pub(crate) people: Entity<People>,
    pub(crate) window: WindowHandle<Shell>,
    pub(crate) socket: u64,
    /// What went to the server on the connection.
    pub(crate) frames: Vec<Value>,
    /// Requests that wait for an answer: ticket and path.
    pub(crate) asked: Vec<(u64, String)>,
    /// What each question says, by its ticket.
    questions: BTreeMap<u64, Value>,
    /// Parts of files on their way to the server: ticket and bytes.
    pub(crate) puts: Vec<(u64, Vec<u8>)>,
    /// Tickets of files that were asked for.
    pub(crate) fetches: Vec<u64>,
    /// The same for the versions of servers.
    pub(crate) checks: Vec<u64>,
    /// Connections to other servers than Mira's.
    pub(crate) others: Vec<u64>,
    pub(crate) events: async_channel::Receiver<crate::Event>,
}

/// Where Mira is.
pub(crate) const HOME: &str = "https://chat.example.org";

/// Another server, for tests with two.
pub(crate) const ELSEWHERE: &str = "https://games.example.net";

/// How the key store has the sign-in of this person at this server.
pub(crate) fn kept(origin: &str, user: &str) -> Kept {
    Kept {
        origin: Origin::parse(origin).unwrap(),
        user: id(user),
        session: id("s1"),
        token: Secret::new("t0ken"),
        deleting: false,
        lapsed: None,
    }
}

impl Stage {
    /// The app has started again, and no server has answered yet.
    pub(crate) fn offline(cx: &mut TestAppContext) -> Self {
        Self::starts(vec![], cx)
    }

    /// The same if somebody is signed in to these servers too.
    fn starts(others: Vec<Kept>, cx: &mut TestAppContext) -> Self {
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
            asked: vec![],
            questions: BTreeMap::new(),
            puts: vec![],
            fetches: vec![],
            checks: vec![],
            others: vec![],
            events,
        };
        let mut accounts = vec![kept(HOME, "mira")];
        accounts.extend(others);
        let saved = Saved {
            accounts,
            visit: None,
        };
        this.happens(Event::Recalled(Ok(saved)), cx);
        this.wait("a connection", cx, |this, _| this.socket != 0);
        this
    }

    pub(crate) fn new(cx: &mut TestAppContext) -> Self {
        Self::beside(vec![], cx)
    }

    /// The same if somebody is signed in to these servers too.
    pub(crate) fn beside(others: Vec<Kept>, cx: &mut TestAppContext) -> Self {
        let mut this = Self::starts(others, cx);
        this.arrives("s1", cx);
        this.go("chat/channel/general", cx);
        this.follows_general(cx);
        this
    }

    /// Mira's server takes this session, and says what is in her workspace.
    pub(crate) fn arrives(&self, session: &str, cx: &mut TestAppContext) {
        self.hear(
            Server::Welcome {
                epoch: 1_800_000_000_000,
                user: id("mira"),
                session: id(session),
            },
            cx,
        );
        self.snapshot("user:mira", 1, fixtures::user(true, &[], false), cx);
        let mut general = fixtures::channel("general", "text", 0);
        let rights = [
            Permission::ViewChannel,
            Permission::ReadHistory,
            Permission::SendMessages,
            Permission::SendInThreads,
            Permission::CreateThreads,
            Permission::AddReactions,
            Permission::PinMessages,
            Permission::AttachFiles,
        ];
        let rights = rights
            .into_iter()
            .fold(0_u64, |all, one| all | (1 << one as u64));
        general["permissions"] = json!(rights.to_string());
        let workspace = fixtures::workspace(&[], &[general]);
        self.snapshot("workspace", 1, workspace, cx);
    }

    /// The other server doesn't take its session any more, because the password there is new.
    pub(crate) fn ends_elsewhere(&mut self, cx: &mut TestAppContext) {
        self.wait("the other connection", cx, |this, _| {
            !this.others.is_empty()
        });
        let refusal = Event::Unauthorized {
            socket: self.others[0],
            reason: Some(SessionOver::PasswordChanged),
        };
        self.happens(refusal, cx);
    }

    pub(crate) fn follows_general(&mut self, cx: &mut TestAppContext) {
        self.wait("the channel's stream", cx, |this, _| {
            let own =
                |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == "chat:general";
            this.frames.iter().any(own)
        });
    }

    /// Opens this route in the window.
    pub(crate) fn go(&self, route: &str, cx: &mut TestAppContext) {
        let link = format!("aulora://open/{}/{route}", self.server(cx));
        cx.update(|cx| self.desktop.follow(&link, cx));
    }

    /// The account's name in the shell.
    pub(crate) fn server(&self, cx: &mut TestAppContext) -> SharedString {
        cx.update(|cx| id_of(&self.people.read(cx).accounts().all()[0]).unwrap())
    }

    /// Until `done`, which can depend on the store's thread.
    pub(crate) fn wait(
        &mut self,
        what: &str,
        cx: &mut TestAppContext,
        done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        for _ in 0..2_000 {
            cx.run_until_parked();
            for order in cx.update(|cx| self.people.read(cx).orders()) {
                match order {
                    Do::Open { socket, origin, .. } if origin.as_str() == HOME => {
                        self.socket = socket;
                    }
                    Do::Open { socket, .. } => self.others.push(socket),
                    Do::Check { ticket, .. } => self.checks.push(ticket),
                    Do::Frame { text, .. } => {
                        self.frames.push(serde_json::from_str(&text).unwrap());
                    }
                    Do::Send { ticket, ask, .. } => {
                        let says = ask.body.as_ref().map(|body| body.expose());
                        let says = says.map(|says| serde_json::from_str(says).unwrap());
                        self.questions.extend(says.map(|says| (ticket, says)));
                        self.asked.push((ticket, ask.path));
                    }
                    Do::Put { ticket, bytes, .. } => self.puts.push((ticket, bytes.0)),
                    Do::Fetch { ticket, .. } => self.fetches.push(ticket),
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

    /// Until the store has done everything, and all that follows from its answers. It has a
    /// thread of its own, so they can come at any time.
    pub(crate) fn rests(&mut self, cx: &mut TestAppContext) {
        let news = Rc::new(std::cell::Cell::new(false));
        let (heard, people) = (news.clone(), self.people.clone());
        let _hears = cx.update(|cx| cx.observe(&people, move |_, _| heard.set(true)));
        let mut quiet = 0;
        for _ in 0..100 {
            let done = Rc::new(std::cell::Cell::new(false));
            let ends = done.clone();
            cx.update(|cx| {
                let saved = self.people.read(cx).saved();
                cx.spawn(async move |_| {
                    saved.await;
                    ends.set(true);
                })
                .detach();
            });
            self.wait("the store", cx, |_, _| done.get());
            // One answer can lead to the next question without a word about it.
            quiet = if news.replace(false) { 0 } else { quiet + 1 };
            if quiet == 3 {
                return;
            }
        }
        panic!("the store never came to rest");
    }

    pub(crate) fn happens(&self, event: Event, cx: &mut TestAppContext) {
        cx.update(|cx| {
            self.people
                .update(cx, |people, cx| people.hear_of(event, cx))
        });
        cx.run_until_parked();
    }

    pub(crate) fn hear(&self, frame: Server, cx: &mut TestAppContext) {
        let socket = self.socket;
        self.happens(Event::Received { socket, frame }, cx);
    }

    pub(crate) fn snapshot(&self, stream: &str, head: i64, data: Value, cx: &mut TestAppContext) {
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
    pub(crate) fn has(&self, messages: Vec<Message>, read: i64, cx: &mut TestAppContext) {
        let window = Messages {
            messages,
            older: false,
            newer: false,
        };
        let data = serde_json::to_value(ChannelSnapshot { window, read }).unwrap();
        self.snapshot("chat:general", 10, data, cx);
    }

    pub(crate) fn event(&self, seq: i64, message: &Message, cx: &mut TestAppContext) {
        let frame = Server::Event {
            stream: "chat:general".into(),
            seq,
            kind: "message".into(),
            data: Some(serde_json::to_value(message).unwrap()),
        };
        self.hear(frame, cx);
    }

    /// The part of this answer that a server would give to an open question. Nothing if it is
    /// another question. One about people names them, and gets nobody else.
    ///
    /// The app also asks about whoever's picture it shows, such as Mira's own. That is a moment
    /// later, by the clock of the computer, so nobody knows during which part of a test.
    fn fitting(&self, (ticket, to): &(u64, String), query: &str, answer: &Value) -> Option<Value> {
        if !to.ends_with(&format!("/{query}")) {
            return None;
        }
        let people = answer.as_array().filter(|_| query == "people.by_id");
        let Some(people) = people else {
            return Some(answer.clone());
        };
        let named = self.questions[ticket]["users"].as_array().unwrap();
        let mut people = people.clone();
        people.retain(|person| named.contains(&person["user"]));
        (!people.is_empty()).then(|| people.into())
    }

    /// Whether a question waits that this would answer.
    pub(crate) fn is_asked(&self, query: &str, answer: &Value) -> bool {
        let mut asked = self.asked.iter();
        asked.any(|one| self.fitting(one, query, answer).is_some())
    }

    /// What the question of this kind says that waits for an answer.
    pub(crate) fn question(&self, query: &str) -> Option<&Value> {
        let end = format!("/{query}");
        let (ticket, _) = self.asked.iter().find(|(_, to)| to.ends_with(&end))?;
        self.questions.get(ticket)
    }

    /// Waits for a question of this kind, and answers all of them.
    pub(crate) fn answer(&mut self, query: &str, answer: &Value, cx: &mut TestAppContext) {
        self.wait(query, cx, |this, _| this.is_asked(query, answer));
        for one in std::mem::take(&mut self.asked) {
            let Some(answer) = self.fitting(&one, query, answer) else {
                self.asked.push(one);
                continue;
            };
            let (ticket, _) = one;
            let reply = Reply {
                status: 200,
                body: answer.to_string(),
            };
            let event = Event::Replied {
                ticket,
                reply: Some(reply),
                refused: None,
            };
            self.happens(event, cx);
        }
    }

    /// The same if each question of this kind gets an answer of its own.
    pub(crate) fn answer_each(
        &mut self,
        query: &str,
        answer: impl Fn(&Value) -> Value,
        cx: &mut TestAppContext,
    ) {
        let end = format!("/{query}");
        self.wait(query, cx, |this, _| {
            this.asked.iter().any(|(_, to)| to.ends_with(&end))
        });
        for one in std::mem::take(&mut self.asked) {
            if !one.1.ends_with(&end) {
                self.asked.push(one);
                continue;
            }
            let (ticket, _) = one;
            let reply = Reply {
                status: 200,
                body: answer(&self.questions[&ticket]).to_string(),
            };
            let event = Event::Replied {
                ticket,
                reply: Some(reply),
                refused: None,
            };
            self.happens(event, cx);
        }
    }

    pub(crate) fn name_everyone(&mut self, cx: &mut TestAppContext) {
        let all = json!([fixtures::person("theo", "Theo Park", None)]);
        self.answer("people.by_id", &all, cx);
    }

    /// The server says where a message is that a tab goes to.
    pub(crate) fn locate(&mut self, message: Message, root: Message, cx: &mut TestAppContext) {
        let first = root.clone();
        let next = super::tests::message(first.seq + 1, "theo", "See you there");
        let window = Messages {
            messages: vec![first, next],
            older: false,
            newer: false,
        };
        let located = Located {
            message,
            root: Some(root),
            window,
        };
        let located = serde_json::to_value(located).unwrap();
        self.answer("chat.locate", &located, cx);
    }

    /// Everything that a screen reader finds in the window. On every page that a test looks at,
    /// whatever can be used says what it is and what it does.
    pub(crate) fn page(&self, cx: &mut TestAppContext) -> String {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        let page = view.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.debug_a11y_tree_json().unwrap()
        });
        let silent = silent(&page);
        assert!(
            silent.is_empty(),
            "without a role, a name or the keyboard: {silent:#?}"
        );
        page
    }

    pub(crate) fn press(&self, keys: &'static str, cx: &mut TestAppContext) {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        for key in keys.split(' ') {
            view.simulate_keystrokes(key);
            // A button answers when the key comes up again.
            let keystroke = Keystroke::parse(key).unwrap();
            view.simulate_event(KeyUpEvent { keystroke });
        }
        view.run_until_parked();
    }

    /// The name of what has the keyboard.
    pub(crate) fn focused(&self, cx: &mut TestAppContext) -> String {
        let page: Value = serde_json::from_str(&self.page(cx)).unwrap();
        let focus = page["gpui_focus"].as_str().unwrap_or_default();
        let label = page["nodes"][focus]["aria"]["label"].as_str();
        label.unwrap_or_default().to_owned()
    }

    /// Whether a screen reader finds a text with exactly these words that stands by itself.
    pub(crate) fn reads(&self, words: &str, cx: &mut TestAppContext) -> bool {
        let page: Value = serde_json::from_str(&self.page(cx)).unwrap();
        let mut nodes = page["nodes"].as_object().unwrap().values();
        nodes.any(|node| node["aria"]["role"] == "Label" && node["aria"]["value"] == words)
    }

    /// Goes on with Tab until something with this name has the keyboard.
    pub(crate) fn tab_to(&self, name: &str, cx: &mut TestAppContext) {
        let mut passed = vec![];
        for _ in 0..60 {
            let here = self.focused(cx);
            if here == name {
                return;
            }
            passed.push(here);
            self.press("tab", cx);
        }
        panic!("Tab never came to {name}, only to {passed:?}");
    }

    /// What of the conversation someone sees, if they see it.
    pub(crate) fn within(&self, cx: &mut TestAppContext) -> Option<Vec<String>> {
        let window = self.window;
        window.update(cx, |_, w, _| w.activate_window()).unwrap();
        cx.run_until_parked();
        let seen = window.update(cx, |shell, w, cx| shell.in_front(w, cx));
        let seen = seen.unwrap().pop()?;
        assert_eq!(seen.route.id(), Some("general"));
        Some(seen.within)
    }

    /// The operations with this name that went out.
    pub(crate) fn left(&self, name: &str) -> Vec<&Value> {
        let own = self.frames.iter().filter(|frame| frame["name"] == name);
        own.collect()
    }
}

/// Entries of these kinds don't take the keyboard themselves. Their list has it, and says which one
/// it is at.
const LISTED: [&str; 7] = [
    "ListItem",
    "ListBoxOption",
    "GridCell",
    "Cell",
    "Row",
    "TreeItem",
    "MenuItem",
];

/// What can be used in this window, and has no role or no name for a screen reader, or can't be
/// reached with the keyboard. What has no role at all isn't in here: `clickable.py` finds that.
fn silent(page: &str) -> Vec<String> {
    let page: Value = serde_json::from_str(page).unwrap();
    let nodes = page["nodes"].as_object().unwrap();
    let mut silent = vec![];
    for whole in nodes.values() {
        let node = &whole["aria"];
        // A status is empty until it has news.
        if node["on_action"].is_null() || node["role"] == "Status" {
            continue;
        }
        let role = node["role"].as_str().unwrap_or_default();
        let name = node["label"].as_str().unwrap_or_default();
        let does = |action: &str| {
            let all = node["on_action"].as_array();
            all.is_some_and(|all| all.iter().any(|one| one == action))
        };
        let is_out_of_reach = does("Click") && !does("Focus") && !LISTED.contains(&role);
        if name.trim().is_empty()
            || matches!(role, "" | "GenericContainer" | "Unknown")
            || is_out_of_reach
        {
            // It also says where in the code it comes from.
            silent.push(whole.to_string());
        }
    }
    silent
}

#[test]
fn what_can_be_used_has_a_role_and_a_name() {
    let node = |role: &str, label: &str, acts: Value| {
        let page = json!({"nodes": {"1": {"aria": {"role": role, "label": label,
            "on_action": acts}}}});
        silent(&page.to_string()).len()
    };
    let acts = || json!(["Click", "Focus"]);
    assert_eq!(node("Button", "Send", acts()), 0);
    assert_eq!(node("Button", " ", acts()), 1);
    assert_eq!(node("GenericContainer", "Send", acts()), 1);
    assert_eq!(node("Status", "", acts()), 0);
    // Only a mouse reaches this one. An entry has its list for that.
    assert_eq!(node("Button", "Send", json!(["Click"])), 1);
    assert_eq!(node("ListItem", "Send", json!(["Click"])), 0);
    assert_eq!(node("GenericContainer", "", Value::Null), 0);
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
    assert!(stage.page(cx).contains("You, "));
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

#[gpui::test]
fn everything_about_a_message_works_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let own = message(2, "mira", "On my wya");
    stage.has(vec![message(1, "theo", "Ready?"), own.clone()], 2, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    // One step from the composer to the newest message, and Up to the one before.
    stage.press("shift-tab", cx);
    assert!(stage.focused(cx).contains("On my wya"));
    stage.press("up", cx);
    assert!(stage.focused(cx).starts_with("Theo Park"));
    // Someone else's message can't be changed.
    assert!(!stage.page(cx).contains("Edit message"));
    stage.tab_to("React with an emoji", cx);
    stage.press("enter", cx);
    assert!(
        stage.focused(cx).contains("Ready?"),
        "Tab goes on from there"
    );
    stage.tab_to("red heart", cx);
    stage.press("enter", cx);
    stage.wait("the reaction", cx, |this, _| {
        !this.left("chat.react").is_empty()
    });
    let args = json!({"message": "m1", "emoji": "❤️", "on": true});
    assert_eq!(stage.left("chat.react")[0]["args"], args);

    stage.press("down", cx);
    stage.tab_to("Edit message", cx);
    stage.press("enter", cx);
    // The field has the text and the keyboard.
    assert_eq!(stage.focused(cx), "Edit message");
    stage.press("backspace backspace backspace w a y enter", cx);
    stage.wait("the new text", cx, |this, _| {
        !this.left("chat.edit").is_empty()
    });
    let edit = stage.left("chat.edit")[0].clone();
    assert_eq!(
        edit["args"],
        json!({"message": "m2", "body": "On my way", "seen": 0})
    );
    let edited = Message {
        body: Some("On my way".into()),
        edited_at: Some(own.at + 1),
        ..own
    };
    stage.event(11, &edited, cx);
    let op = id(edit["op"].as_str().unwrap());
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    assert!(stage.page(cx).contains("On my way, edited"));
    assert_eq!(stage.focused(cx), "Message", "back in the composer");

    stage.press("shift-tab", cx);
    stage.tab_to("Delete message", cx);
    stage.press("enter", cx);
    assert_eq!(cx.pending_prompt().unwrap().0, "Delete this message?");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(stage.left("chat.delete").is_empty());
}

#[gpui::test]
fn a_screen_reader_finds_what_stands_between_the_messages(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    assert!(stage.reads("Nobody has written here yet.", cx));
    stage.event(11, &message(1, "theo", "Hello"), cx);
    stage.name_everyone(cx);
    assert!(!stage.reads("Nobody has written here yet.", cx));
    // Rows only say the time, so the day has to be there too.
    let zone = jiff::tz::TimeZone::system();
    let at = message(1, "theo", "").at;
    let at = jiff::Timestamp::from_millisecond(at).unwrap();
    let there = at.to_zoned(zone.clone()).date();
    let today = jiff::Timestamp::now().to_zoned(zone).date();
    assert!(stage.reads(&day_name(there, today), cx));
}

#[gpui::test]
fn a_thread_opens_beside_the_channel(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let root = Message {
        replies: Some(Replies {
            count: 1,
            last_at: 0,
            people: vec![id("theo")],
        }),
        ..message(1, "theo", "Where do we meet?")
    };
    stage.has(vec![root.clone()], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.press("shift-tab", cx);
    stage.tab_to("1 reply", cx);
    stage.press("enter", cx);
    let reply = Message {
        thread: Some(id("m1")),
        ..message(2, "theo", "At the boat house")
    };
    let thread = ThreadView {
        root,
        replies: Messages {
            messages: vec![reply],
            older: false,
            newer: false,
        },
        following: false,
    };
    let thread = serde_json::to_value(thread).unwrap();
    stage.answer("chat.thread", &thread, cx);
    let page = stage.page(cx);
    assert!(page.contains("At the boat house") && page.contains("Where do we meet?"));
    // The first message stands over the list, and not in a row of it.
    assert!(stage.reads("Where do we meet?", cx), "{page}");
    // What arrives is read out once, by the list that it is in.
    let new = Message {
        thread: Some(id("m1")),
        ..message(3, "theo", "Bring a lamp")
    };
    stage.event(11, &new, cx);
    stage.event(12, &message(4, "theo", "Who has the key?"), cx);
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    for words in ["Theo Park: Bring a lamp", "Theo Park: Who has the key?"] {
        let nodes = page["nodes"].as_object().unwrap().values();
        let said = nodes.filter(|node| node["aria"]["label"] == words);
        assert_eq!(said.count(), 1, "{words}");
    }
    // Whoever writes now replies in the thread.
    assert_eq!(stage.focused(cx), "Reply in the thread");
    type_in(stage.window, "Fine", cx);
    stage.press("enter", cx);
    stage.wait("the reply", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    let sent = &stage.left("chat.send")[0]["args"];
    assert_eq!(sent["thread"], "m1");
    assert_eq!(sent["body"], "Fine");
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "Message");
    assert!(!stage.page(cx).contains("At the boat house"));
}

#[gpui::test]
fn a_reply_goes_to_the_channel_too_if_someone_wants_that(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let root = message(1, "theo", "Where do we meet?");
    stage.has(vec![root.clone()], 1, cx);
    stage.name_everyone(cx);
    assert!(!stage.page(cx).contains("Also send to the channel"));
    stage.press("shift-tab", cx);
    stage.tab_to("Open the thread", cx);
    stage.press("enter", cx);
    let thread = ThreadView {
        root,
        replies: Messages {
            messages: vec![],
            older: false,
            newer: false,
        },
        following: false,
    };
    let thread = serde_json::to_value(thread).unwrap();
    stage.answer("chat.thread", &thread, cx);
    assert_eq!(stage.focused(cx), "Reply in the thread");
    type_in(stage.window, "At the boat house", cx);
    stage.tab_to("Also send to the channel", cx);
    stage.press("enter", cx);
    for _ in 0..10 {
        if stage.focused(cx) == "Reply in the thread" {
            break;
        }
        stage.press("shift-tab", cx);
    }
    stage.press("enter", cx);
    // The server takes them one by one.
    let take = |stage: &mut Stage, nth: usize, cx: &mut TestAppContext| {
        stage.wait("a message", cx, |this, _| {
            this.left("chat.send").len() > nth
        });
        let sent = stage.left("chat.send")[nth].clone();
        let seq = 2 + nth as i64;
        let output = json!({"id": format!("m{seq}"), "seq": seq, "at": seq});
        let op = id(sent["op"].as_str().unwrap());
        stage.hear(Server::Done { op, output }, cx);
        sent
    };
    let reply = take(&mut stage, 0, cx);
    let copy = take(&mut stage, 1, cx);
    assert_eq!(reply["args"]["thread"], "m1");
    assert!(copy["args"]["thread"].is_null(), "{copy}");
    assert_eq!(copy["args"]["body"], "At the boat house");
    assert_ne!(copy["op"], reply["op"]);

    // It counts for one reply.
    type_in(stage.window, "Fine", cx);
    stage.press("enter", cx);
    let next = take(&mut stage, 2, cx);
    assert_eq!(next["args"]["body"], "Fine");
    assert_eq!(next["args"]["thread"], "m1");
    let limits = aulora_api::attachments::GetLimits {};
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    // What was asked after it is on its way, and no other message.
    cx.update(|cx| access.ask(&limits, cx)).detach();
    stage.wait("a later question", cx, |this, _| {
        this.asked.iter().any(|(_, to)| to.ends_with("limits"))
    });
    assert_eq!(stage.left("chat.send").len(), 3);
}

#[gpui::test]
fn a_bot_and_a_webhook_have_their_names_and_say_what_they_are(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let messages = vec![
        message(1, "bot_b1", "Good morning"),
        message(2, "webhook_w1", "Release 7 is out"),
        message(3, "theo", "Nice"),
    ];
    stage.has(messages, 3, cx);
    let known = json!([
        fixtures::person("theo", "Theo Park", None),
        fixtures::person("bot_b1", "Helper", None),
    ]);
    stage.answer("people.by_id", &known, cx);
    let hooks = json!([{"user": "webhook_w1", "name": "Deploys"}]);
    stage.answer("webhooks.names", &hooks, cx);
    let page = stage.page(cx);
    assert!(page.contains("Helper, Bot, "), "{page}");
    assert!(page.contains("Deploys, Webhook, "), "{page}");
    assert!(!page.contains("Theo Park, Bot") && !page.contains("Former member"));

    stage.press("shift-tab", cx);
    stage.press("up", cx);
    stage.tab_to("Copy the text of this message", cx);
    stage.press("enter", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("Release 7 is out"));
    assert!(stage.focused(cx).starts_with("Deploys"), "back on the row");
}

#[gpui::test]
fn a_conversation_has_options_for_whoever_reads_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Hello")], 1, cx);
    stage.name_everyone(cx);
    assert!(!stage.page(cx).contains("Hide from list"));
    stage.tab_to("Options of this conversation", cx);
    stage.press("enter", cx);
    stage.tab_to("Hide from list", cx);
    stage.press("enter", cx);
    stage.wait("the change", cx, |this, _| {
        !this.left("access.hide_channel").is_empty()
    });
    let args = &stage.left("access.hide_channel")[0]["args"];
    assert_eq!(*args, json!({"channel": "general", "hidden": true}));
    // What had the keyboard is gone.
    assert_eq!(stage.focused(cx), "Message");
    assert!(!stage.page(cx).contains("Hide from list"));
}

#[gpui::test]
fn everyone_who_reacted_can_be_seen(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let reaction = |emoji: &str, count, users: &[&str]| Reaction {
        emoji: emoji.into(),
        count,
        mine: users.contains(&"mira"),
        users: users.iter().map(|user| id(user)).collect(),
    };
    let own = Message {
        reactions: vec![
            reaction("🚀", 2, &["theo", "mira"]),
            reaction("🎉", 3, &["theo"]),
        ],
        ..message(1, "theo", "Ready?")
    };
    stage.has(vec![own.clone(), message(2, "theo", "Yes")], 2, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.press("shift-tab", cx);
    // Nobody has reacted to this one.
    assert!(!stage.page(cx).contains("Show who reacted"));
    stage.press("up", cx);
    stage.tab_to("Show who reacted", cx);
    stage.press("enter", cx);
    assert!(stage.focused(cx).contains("Ready?"));
    // The message has everyone for one emoji, and the first few for the other.
    assert!(stage.reads("🚀 Theo Park and you", cx));
    assert!(stage.reads("🎉 Theo Park and 2 others", cx));
    let all = json!({"items": ["theo", "ana", "sam"], "next": null});
    stage.answer("chat.reactors", &all, cx);
    let more = json!([fixtures::person("ana", "Ana Holm", None)]);
    stage.answer("people.by_id", &more, cx);
    assert!(stage.reads("🎉 Theo Park, Ana Holm and Former member", cx));
    // As many as before, but not the same people. What the server said is older than that.
    let mut changed = own;
    changed.reactions[1] = reaction("🎉", 3, &["mira"]);
    stage.event(11, &changed, cx);
    assert!(stage.reads("🎉 You and 2 others", cx));
    stage.tab_to("Show who reacted", cx);
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("Ana Holm"));
}

#[gpui::test]
fn names_can_be_chosen_while_someone_types(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Who comes along?")], 1, cx);
    stage.name_everyone(cx);
    type_in(stage.window, "hi @th", cx);
    // Who can read this is only asked now, and then what they are called.
    stage.answer("access.readers", &json!(["mira", "theo", "thea"]), cx);
    let both = json!([
        fixtures::person("theo", "Theo Park", None),
        fixtures::person("thea", "Thea Holm", None),
    ]);
    stage.answer("people.by_id", &both, cx);
    // Theo's name was there first. It stays chosen when a better one comes above it, or
    // Enter would take somebody else from one moment to the next.
    let page = stage.page(cx);
    assert!(page.contains("Theo Park, person, 2 of 2"), "{page}");
    // The arrow keys and Enter belong to the list for as long as it is there.
    stage.press("up", cx);
    assert!(stage.page(cx).contains("Thea Holm, person, 1 of 2"));
    stage.press("down", cx);
    assert!(stage.page(cx).contains("Theo Park, person, 2 of 2"));
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("Theo Park, person"));
    assert_eq!(stage.focused(cx), "Message");
    assert!(stage.left("chat.send").is_empty());
    stage.press("enter", cx);
    stage.wait("the message", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    let sent = stage.left("chat.send")[0]["args"].clone();
    assert_eq!(sent["body"], "hi @Theo Park");
    assert_eq!(sent["mentions"]["users"], json!(["theo"]));
    let op = id(stage.left("chat.send")[0]["op"].as_str().unwrap());
    let own = message(2, "mira", "hi @Theo Park");
    stage.event(11, &own, cx);
    let output = json!({"id": "m2", "seq": 2, "at": own.at});
    stage.hear(Server::Done { op, output }, cx);

    // Whoever wants none of them says so with Escape, and stays in the composer.
    type_in(stage.window, "@th", cx);
    assert!(stage.page(cx).contains("Thea Holm, person, 1 of 2"));
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Thea Holm, person"));
    assert_eq!(stage.focused(cx), "Message");
    stage.press("enter", cx);
    stage.wait("the second message", cx, |this, _| {
        this.left("chat.send").len() == 2
    });
    assert_eq!(stage.left("chat.send")[1]["args"]["body"], "@th");
}

#[gpui::test]
fn somebody_who_was_let_in_meanwhile_can_be_named(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Who comes along?")], 1, cx);
    stage.name_everyone(cx);
    type_in(stage.window, "@t", cx);
    stage.answer("access.readers", &json!(["mira", "theo"]), cx);
    // His name is here since his message, so nobody asks for it again.
    assert!(stage.page(cx).contains("Theo Park, person, 1 of 1"));
    // Another letter asks nobody.
    type_in(stage.window, "h", cx);
    stage.wait("whatever it asks", cx, |_, _| true);
    let asks = |stage: &Stage| {
        let mut asked = stage.asked.iter();
        asked.any(|(_, path)| path.ends_with("access.readers"))
    };
    assert!(!asks(&stage));

    // After a break nobody knows who came, and the next letter asks.
    let channel = id("general");
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            let number = people.accounts().all()[0].number;
            let gone = News::Link(Link::Offline);
            people.with(number, &channel, cx, |talk, now| talk.hear(&gone, now));
        });
    });
    type_in(stage.window, "e", cx);
    assert!(stage.page(cx).contains("Theo Park, person, 1 of 1"));
    stage.answer("access.readers", &json!(["mira", "theo", "thea"]), cx);
    let thea = json!([fixtures::person("thea", "Thea Holm", None)]);
    stage.answer("people.by_id", &thea, cx);
    // The choice stays on the one who was there.
    let page = stage.page(cx);
    assert!(page.contains("Theo Park, person, 2 of 2"), "{page}");
}

#[gpui::test]
fn a_message_is_found_from_anywhere_and_opens_in_its_place(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let old = message(1, "theo", "The **tiles** are ready");
    stage.has(
        vec![old.clone(), message(2, "theo", "See you there")],
        2,
        cx,
    );
    stage.name_everyone(cx);
    let mac = cfg!(target_os = "macos");
    // The field in the title bar hands its phrase on, as no channel has that name.
    let find = if mac { "cmd-shift-f" } else { "ctrl-shift-f" };
    stage.press(find, cx);
    type_in(stage.window, "TILES ready", cx);
    assert!(stage.page(cx).contains("Search messages"));
    stage.press("enter", cx);
    // The server has the last word about each hit.
    stage.answer("chat.messages", &json!([old]), cx);
    let page = stage.page(cx);
    assert!(page.contains("1 message") && page.contains("The tiles are ready"));
    assert!(!page.contains("See you there"), "{page}");
    assert_eq!(stage.focused(cx), "Search messages");
    let result = |name: &str| name.starts_with("Theo Park: The tiles are ready");
    for _ in 0..10 {
        if result(&stage.focused(cx)) {
            break;
        }
        stage.press("tab", cx);
    }
    assert!(result(&stage.focused(cx)));
    stage.press("enter", cx);
    // The channel was open a moment ago, and all of it is here.
    stage.wait("the message", cx, |this, cx| {
        let there = this.focused(cx);
        there.starts_with("Theo Park, ") && there.contains("The tiles are ready")
    });
    assert!(stage.page(cx).contains("See you there"));

    stage.tab_to("Copy the link to this message", cx);
    stage.press("enter", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    let server = stage.server(cx);
    let link = format!("aulora://open/{server}/chat/channel/general?at=m1");
    assert_eq!(copied, Some(link));
}

#[gpui::test]
fn jump_offers_the_channels_of_this_account(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let mac = cfg!(target_os = "macos");
    stage.press(if mac { "cmd-k" } else { "ctrl-k" }, cx);
    type_in(stage.window, "gener", cx);
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let nodes = page["nodes"].as_object().unwrap().values();
    let mut offers = nodes.filter(|node| node["aria"]["role"] == "ListBoxOption");
    assert!(offers.any(|node| node["aria"]["label"] == "general"));
}

#[gpui::test]
fn a_link_in_a_message_opens_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let one = message(1, "theo", "The map: https://maps.test/pier");
    let two = message(
        2,
        "theo",
        "See https://a.test/one or **https://b.test/two**",
    );
    stage.has(vec![one, two], 2, cx);
    stage.name_everyone(cx);
    stage.tab_to("Show the links in this message", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Open https://b.test/two", cx);
    stage.press("enter", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://b.test/two"));
    // The message has the keyboard again, and the one above it has only one link.
    stage.page(cx);
    stage.press("up", cx);
    stage.page(cx);
    stage.tab_to("Open https://maps.test/pier", cx);
    stage.press("enter", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://maps.test/pier"));
}

#[gpui::test]
fn a_link_to_a_reply_opens_its_thread(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let root = Message {
        replies: Some(Replies {
            count: 1,
            last_at: 0,
            people: vec![id("theo")],
        }),
        ..message(1, "theo", "Where do we meet?")
    };
    let reply = Message {
        thread: Some(id("m1")),
        ..message(9, "theo", "At the boat house")
    };
    stage.has(vec![message(5, "theo", "Long after that")], 5, cx);
    stage.name_everyone(cx);
    let server = stage.server(cx);
    let link = format!("aulora://open/{server}/chat/channel/general?at=m9");
    cx.update(|cx| stage.desktop.follow(&link, cx));
    stage.locate(reply.clone(), root.clone(), cx);
    let thread = ThreadView {
        root,
        replies: Messages {
            messages: vec![reply],
            older: false,
            newer: false,
        },
        following: false,
    };
    let thread = serde_json::to_value(thread).unwrap();
    stage.answer("chat.thread", &thread, cx);
    let page = stage.page(cx);
    assert!(page.contains("Where do we meet?"), "{page}");
    let there = stage.focused(cx);
    assert!(there.contains("At the boat house"), "{there}");
    assert_eq!(stage.within(cx), Some(vec!["m1".to_owned()]));

    // A notice is about one that is further up in the thread that is open now.
    let earlier = Message {
        thread: Some(id("m1")),
        ..message(7, "theo", "By the pier")
    };
    let place = aulora_client_notices::Place::Thread {
        channel: id("general"),
        thread: id("m1"),
        message: Some(earlier.id.clone()),
    };
    let way = cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        aulora_for_you::way(number, &place, cx)
    });
    let Some(aulora_for_you::Way::Here(link)) = way else {
        panic!("{way:?}");
    };
    cx.update(|cx| stage.desktop.follow(&link.to_string(), cx));
    let root = message(1, "theo", "Where do we meet?");
    stage.locate(earlier.clone(), root.clone(), cx);
    let thread = ThreadView {
        root,
        replies: Messages {
            messages: vec![earlier],
            older: false,
            newer: true,
        },
        following: false,
    };
    stage.answer("chat.thread", &serde_json::to_value(thread).unwrap(), cx);
    let there = stage.focused(cx);
    assert!(there.contains("By the pier"), "{there}");
    assert_eq!(stage.within(cx), Some(vec!["m1".to_owned()]));
}

#[gpui::test]
fn the_app_asks_while_something_is_on_its_way(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let desktop = stage.desktop.clone();
    let quit = |cx: &mut TestAppContext| {
        cx.update(|cx| desktop.request_quit(cx));
        cx.run_until_parked();
    };
    BUSY.set(Some("A card is still being moved."));
    quit(cx);
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora before everything has arrived?");
    assert_eq!(detail, "A card is still being moved.");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    // It has arrived, so there is nothing to ask any more.
    BUSY.set(None);
    quit(cx);
    assert!(!cx.has_pending_prompt());
    // The store has a thread of its own, and the app waits for that.
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

#[gpui::test]
fn a_restart_asks_while_something_is_on_its_way(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let updating = cx.update(|cx| update::offered(&stage.desktop, cx));
    let phase = |cx: &mut TestAppContext| updating.read_with(cx, |it, _| it.phase());
    let restart = |cx: &mut TestAppContext| {
        cx.update(|cx| stage.desktop.request_restart(cx));
        settle(&stage.people, cx);
    };
    let answer = |button: &str, cx: &mut TestAppContext| {
        cx.simulate_prompt_answer(button);
        settle(&stage.people, cx);
        assert!(!cx.has_pending_prompt());
    };
    BUSY.set(Some("A card is still being moved."));
    restart(cx);
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Restart Aulora before everything has arrived?");
    assert_eq!(detail, "A card is still being moved.");
    answer("Cancel", cx);
    assert_eq!(phase(cx), Phase::Ready);

    restart(cx);
    answer("Restart anyway", cx);
    assert_eq!(phase(cx), Phase::Installing);
    let mut restarts = cx.expect_restart();
    assert_eq!(restarts.try_recv(), Ok(None), "it isn't in its place yet");
    // It says how far it is, and somebody has agreed to that already.
    BUSY.set(Some("The card is almost there."));
    cx.update(|cx| update::exchange(&updating, cx));
    settle(&stage.people, cx);
    assert!(restarts.try_recv().unwrap().is_some());
}

#[gpui::test]
fn what_begins_during_an_update_keeps_the_app_open(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let updating = cx.update(|cx| update::offered(&stage.desktop, cx));
    // Nothing to ask about.
    cx.update(|cx| stage.desktop.request_restart(cx));
    settle(&stage.people, cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        updating.read_with(cx, |it, _| it.phase()),
        Phase::Installing
    );
    // The system can ask for a password meanwhile, and that can take long.
    BUSY.set(Some("A card is still being moved."));
    let mut restarts = cx.expect_restart();
    cx.update(|cx| update::exchange(&updating, cx));
    settle(&stage.people, cx);
    assert_eq!(restarts.try_recv(), Ok(None));
    assert!(!crate::session::has_agreed());
}

/// On Windows the installer ends the app, so there is no second look after it has begun.
#[gpui::test]
fn an_installer_begins_only_once_nobody_can_write_any_more(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let updating = cx.update(|cx| update::offered(&stage.desktop, cx));
    let phase = |cx: &mut TestAppContext| updating.read_with(cx, |it, _| it.phase());
    let covered = |stage: &Stage, cx: &mut TestAppContext| {
        stage
            .window
            .update(cx, |shell, _, _| shell.has_cover())
            .unwrap()
    };
    // Something begins while the app waits for the disk.
    let goes_on = hold_the_disk(&stage, cx);
    cx.update(|cx| stage.desktop.request_restart(cx));
    cx.run_until_parked();
    assert!(covered(&stage, cx) && phase(cx) == Phase::Ready);
    BUSY.set(Some("A card is still being moved."));
    goes_on.send(()).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    assert!(!covered(&stage, cx) && phase(cx) == Phase::Ready);
    BUSY.set(None);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();

    cx.update(|cx| stage.desktop.request_restart(cx));
    stage.wait("the installer", cx, |_, cx| phase(cx) == Phase::Installing);
    assert!(covered(&stage, cx));
    assert!(stage.page(cx).contains("Installing"));
    // It couldn't begin after all.
    let refused =
        aulora_client_update::Event::Installed(Err(aulora_client_update::Problem::Declined));
    cx.update(|cx| updating.update(cx, |it, cx| it.hear(refused, true, cx)));
    cx.run_until_parked();
    assert!(!covered(&stage, cx) && !crate::session::has_agreed());

    cx.update(|cx| stage.desktop.request_restart(cx));
    stage.wait("the installer", cx, |_, cx| phase(cx) == Phase::Installing);
    cx.update(|cx| update::installer_waits(&updating, cx));
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

/// Version 2.0.2 arrives while somebody still looks at the question about 2.0.1.
#[gpui::test]
fn an_answer_about_one_version_installs_no_other(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let updating = cx.update(|cx| update::offered(&stage.desktop, cx));
    cx.update(|cx| {
        updating.update(cx, |updating, cx| {
            updating.hear(update::found("2.0.2"), true, cx);
            updating.hear(aulora_client_update::Event::Loaded(Ok(())), true, cx);
        });
        stage.desktop.request_restart_to("2.0.1".into(), cx);
    });
    settle(&stage.people, cx);
    assert_eq!(updating.read_with(cx, |it, _| it.phase()), Phase::Ready);
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "An update is ready");
    assert!(detail.contains("Aulora 2.0.2 is here."), "{detail}");
    cx.simulate_prompt_answer("Restart now");
    settle(&stage.people, cx);
    assert_eq!(
        updating.read_with(cx, |it, _| it.phase()),
        Phase::Installing
    );
}

#[gpui::test]
fn whoever_knows_more_says_what_waits(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let total = Total {
        for_you: 3,
        activity: true,
    };
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let before = stage.people.read(cx).profile().servers[0].for_you;
        assert_eq!(before, 0);
        stage.people.update(cx, |people, cx| {
            people.set_waiting(number, total, cx);
            // Nobody has this one.
            people.set_waiting(number + 1, total, cx);
        });
        let profile = stage.people.read(cx).profile();
        assert_eq!(profile.servers[0].for_you, 3);
        assert!(profile.servers[0].unread);
    });
}

#[gpui::test]
fn other_features_use_the_account_of_their_tab(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    cx.update(|cx| {
        assert!(access.is_online(cx));
        assert!(aulora_feature::account("elsewhere", cx).is_none());
    });
    let waits = |stage: &Stage, cx: &mut TestAppContext| {
        let number = access.number();
        cx.update(|cx| stage.people.read(cx).unsent_mark(number).is_some())
    };
    assert!(!waits(&stage, cx));
    let discard = Discard { id: id("a1") };
    cx.update(|cx| access.post("board:b1", &discard, None, cx).detach());
    stage.wait("the change", cx, |this, _| {
        !this.left("attachments.discard").is_empty()
    });
    // Whoever signs out now is asked first.
    assert!(waits(&stage, cx));
    let op = stage.left("attachments.discard")[0]["op"].clone();
    let done = Server::Done {
        op: id(op.as_str().unwrap()),
        output: Value::Null,
    };
    stage.hear(done, cx);
    stage.wait("its end", cx, |this, cx| !waits(this, cx));
    assert!(cx.update(|cx| access.posted(cx).is_empty()));
}

#[gpui::test]
fn the_app_ends_only_once_the_store_has_everything(cx: &mut TestAppContext) {
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::SeqCst};
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let written = Arc::new(AtomicBool::new(false));
    let slow = written.clone();
    let work = move |_: &mut aulora_storage::Store| {
        std::thread::sleep(Duration::from_millis(50));
        slow.store(true, SeqCst);
    };
    cx.update(|cx| access.store(work, cx)).detach();
    let ended = Rc::new(std::cell::Cell::new(None));
    let (ends, before) = (ended.clone(), written.clone());
    cx.update(|cx| {
        let saved = stage.people.read(cx).saved();
        cx.spawn(async move |_| {
            saved.await;
            ends.set(Some(before.load(SeqCst)));
        })
        .detach();
    });
    stage.wait("the store", cx, |_, _| ended.get().is_some());
    assert_eq!(ended.get(), Some(true));
}

const CLOSE: &str = if cfg!(target_os = "macos") {
    "cmd-w"
} else {
    "ctrl-w"
};

/// As on a computer whose key store refuses. In a test every store is in memory, and an app counts
/// that only from here on.
fn forgets_all(stage: &Stage, cx: &mut TestAppContext) -> u64 {
    cx.update(|cx| {
        stage.people.update(cx, |people, _| {
            let number = people.accounts().all()[0].number;
            assert!(people.risks(number).is_empty(), "a disk has it");
            people.forgets(number);
            number
        })
    })
}

/// Quits, and answers the question about unsent messages like this.
fn asks_about_messages(stage: &mut Stage, answer: &str, cx: &mut TestAppContext) {
    cx.update(|cx| stage.desktop.request_quit(cx));
    // The store says it, and that has a thread of its own.
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora without saving your changes?");
    assert!(
        detail.starts_with("Unsent messages will be lost."),
        "{detail}"
    );
    cx.simulate_prompt_answer(answer);
    cx.run_until_parked();
}

#[gpui::test]
fn words_that_go_with_the_app_are_asked_about_before_it_ends(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    let number = forgets_all(&stage, cx);
    for tabs in ["the conversation", "another page", "nothing"] {
        if tabs == "another page" {
            // The window keeps what was in its last tab, so there has to be one more.
            for route in ["for-you", "chat/channel/general"] {
                stage.go(route, cx);
                cx.run_until_parked();
            }
        }
        if tabs != "the conversation" {
            stage.press(CLOSE, cx);
            cx.update(|cx| {
                let people = stage.people.read(cx);
                assert!(people.conversation(number, &id("general")).is_none());
            });
        }
        asks_about_messages(&mut stage, "Cancel", cx);
        assert!(!crate::session::has_agreed(), "the tabs show {tabs}");
    }
    asks_about_messages(&mut stage, "Discard and quit", cx);
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

/// Whoever opens the channel again doesn't see the reply, and it is still there.
#[gpui::test]
fn a_reply_in_a_thread_that_nobody_has_open_is_asked_about_too(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Where do we meet?")], 1, cx);
    let number = forgets_all(&stage, cx);
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            people.with(number, &id("general"), cx, |talk, now| {
                let thread = aulora_conversation::Slot::Thread(id("m1"));
                talk.typed(thread, "At the boat house".into(), now)
            });
        });
    });
    for route in ["for-you", "chat/channel/general"] {
        stage.go(route, cx);
        cx.run_until_parked();
    }
    stage.press(CLOSE, cx);
    stage.go("chat/channel/general", cx);
    cx.run_until_parked();
    cx.update(|cx| {
        let talk = stage.people.read(cx).conversation(number, &id("general"));
        let thread = aulora_conversation::Slot::Thread(id("m1"));
        assert_eq!(talk.unwrap().draft(&thread), "", "no view has it");
    });
    asks_about_messages(&mut stage, "Cancel", cx);
}

/// The disk is full. Boards, notes, Drive and the notes about people all write into this store, and
/// it can be the last try that says so.
#[gpui::test]
fn words_that_the_disk_refuses_at_the_end_are_asked_about(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let writes = |stage: &Stage, slot: &'static str, text: String, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let number = stage.people.read(cx).accounts().all()[0].number;
            let access = aulora_feature::numbered(number, cx).unwrap();
            let write = move |store: &mut aulora_storage::Store| {
                let _ = store.save_draft("user:mira", slot, 0, &text);
            };
            access.store(write, cx).detach();
        });
    };
    let too_much = || "a".repeat(aulora_storage::MAX_DRAFT + 1);
    writes(&stage, "people.notes", too_much(), cx);
    writes(&stage, crate::workspace::closed::SLOT, too_much(), cx);
    for ends in [false, true] {
        cx.update(|cx| stage.desktop.request_quit(cx));
        stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
        assert!(!crate::session::has_agreed());
        let (question, detail) = cx.pending_prompt().unwrap();
        assert_eq!(question, "Quit Aulora without saving your changes?");
        let lost = "This computer couldn’t save everything that you wrote, and that will be lost.";
        assert_eq!(detail, lost);
        cx.simulate_prompt_answer(if ends { "Discard and quit" } else { "Cancel" });
        cx.run_until_parked();
    }
    // One answer is enough, although it tries once more.
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
    assert!(!cx.has_pending_prompt());
}

/// The store refuses something at the worst moment: the app has just looked what would be lost, and
/// goes ahead. Nobody has agreed to lose that.
fn refuses_after_the_look(asks: bool, cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let goes_on = hold_the_disk(&stage, cx);
    let (tells, told) = std::sync::mpsc::channel();
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        let write = |store: &mut aulora_storage::Store| {
            let long = "a".repeat(aulora_storage::MAX_DRAFT + 1);
            let _ = store.save_draft("user:mira", "people.notes", 0, &long);
        };
        access.store(write, cx).detach();
        // By then everybody can know of that.
        let next = move |_: &mut aulora_storage::Store| {
            let _ = tells.send(());
        };
        access.store(next, cx).detach();
    });
    if asks {
        BUSY.set(Some("A card is still being moved."));
        cx.update(|cx| stage.desktop.request_quit(cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
    }
    // The first look finds nothing new. If there is another one before the disk is done, it finds
    // the refusal.
    let (mut looks, mut goes_on) = (0, Some(goes_on));
    ON_LOOK.set(Some(Box::new(move || {
        looks += 1;
        if looks == 2 {
            drop(goes_on.take());
            told.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    })));
    if asks {
        cx.simulate_prompt_answer("Quit anyway");
        cx.run_until_parked();
    } else {
        cx.update(|cx| stage.desktop.request_quit(cx));
    }
    assert!(!cx.has_pending_prompt());
    // Now the disk goes on in any case.
    ON_LOOK.set(None);
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    assert!(!crate::session::has_agreed());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora without saving your changes?");
    let lost = "This computer couldn’t save everything that you wrote, and that will be lost.";
    assert!(detail.contains(lost), "{detail}");
    BUSY.set(None);
}

#[gpui::test]
fn a_refusal_right_after_the_app_has_looked_is_asked_about(cx: &mut TestAppContext) {
    refuses_after_the_look(false, cx);
}

#[gpui::test]
fn a_refusal_right_after_an_answer_is_asked_about_too(cx: &mut TestAppContext) {
    refuses_after_the_look(true, cx);
}

/// Whoever wrote it has tried before, and can say so in words of its own. The system asks at any
/// time, so this doesn't wait for the last try.
#[gpui::test]
fn what_the_disk_has_refused_is_asked_about_at_once_and_only_once(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    let write = |slot: &'static str, text: String, cx: &mut TestAppContext| {
        let write = move |store: &mut aulora_storage::Store| {
            let _ = store.save_draft("user:mira", slot, 0, &text);
        };
        cx.update(|cx| {
            let access = aulora_feature::numbered(number, cx).unwrap();
            access.store(write, cx).detach();
        });
    };
    let refused = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.people.read(cx).risks(number).len())
    };
    for slot in ["people.notes", "a.board"] {
        write(slot, "a".repeat(aulora_storage::MAX_DRAFT + 1), cx);
    }
    stage.wait("both refusals", cx, |stage, cx| refused(stage, cx) == 2);
    cx.update(|cx| stage.desktop.request_quit(cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    // Somebody goes on writing in another window, and that fails too. Nobody has agreed to lose it.
    let before = cx.update(|cx| stage.people.read(cx).risks(number));
    write(
        "people.notes",
        "b".repeat(aulora_storage::MAX_DRAFT + 1),
        cx,
    );
    stage.wait("the other words", cx, |stage, cx| {
        let now = cx.update(|cx| stage.people.read(cx).risks(number));
        now.len() == 2 && now != before
    });
    cx.simulate_prompt_answer("Discard and quit");
    stage.wait("another question", cx, |_, cx| cx.has_pending_prompt());
    assert!(!crate::session::has_agreed());
    // The disk takes one of them while the question is open. That is less than what it is about.
    write("a.board", "short".into(), cx);
    stage.wait("the other one", cx, |stage, cx| refused(stage, cx) == 1);
    cx.simulate_prompt_answer("Discard and quit");
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
    assert!(!cx.has_pending_prompt());
}

/// There is room again before the app ends. How the groups of the list stand is nobody's words.
#[gpui::test]
fn whatever_the_disk_takes_in_the_end_is_no_question(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        let write = |store: &mut aulora_storage::Store| {
            let long = "a".repeat(aulora_storage::MAX_DRAFT + 1);
            let _ = store.save_draft("user:mira", "people.notes", 0, &long);
            for slot in aulora_client_notices::SLOTS {
                let _ = store.save_draft("user:mira", slot, 0, &long);
            }
            let _ = store.save_draft("user:mira", crate::workspace::closed::SLOT, 0, &long);
            let _ = store.save_draft("user:mira", "people.notes", 0, "{}");
        };
        access.store(write, cx).detach();
        stage.desktop.request_quit(cx);
    });
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
    assert!(!cx.has_pending_prompt());
}

/// Whoever writes Japanese pauses while they choose a word, and another window has this draft too.
#[gpui::test]
fn a_word_goes_into_the_draft_only_once_it_is_chosen(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let draft = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let people = stage.people.read(cx);
            let number = people.accounts().all()[0].number;
            let talk = people.conversation(number, &id("general")).unwrap();
            talk.draft(&aulora_conversation::Slot::Channel).to_owned()
        })
    };
    type_in(stage.window, "On ", cx);
    compose(stage.window, Some("ろーぷ"), cx);
    assert_eq!(draft(cx), "On ");
    compose(stage.window, Some("ロープ"), cx);
    assert_eq!(draft(cx), "On ");
    compose(stage.window, None, cx);
    assert_eq!(draft(cx), "On ロープ");
    // The app ends in the middle of the next one.
    compose(stage.window, Some("地"), cx);
    cx.update(|cx| stage.desktop.request_quit(cx));
    cx.run_until_parked();
    assert_eq!(draft(cx), "On ロープ地");
}

/// Their draft comes from the store, or from another window, between two letters.
#[gpui::test]
fn a_draft_that_comes_while_a_word_is_chosen_stays(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    let general = id("general");
    let draft = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let talk = stage.people.read(cx).conversation(number, &general);
            let slot = aulora_conversation::Slot::Channel;
            talk.unwrap().draft(&slot).to_owned()
        })
    };
    compose(stage.window, Some("ろ"), cx);
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            people.with(number, &general, cx, |talk, now| {
                let slot = aulora_conversation::Slot::Channel;
                talk.typed(slot, "Bring the ".into(), now)
            });
        });
    });
    cx.run_until_parked();
    // Each letter tells the view that something is different.
    compose(stage.window, Some("ろーぷ"), cx);
    assert_eq!(draft(cx), "Bring the ");
    compose(stage.window, None, cx);
    let both = draft(cx);
    assert!(
        both.contains("Bring the ") && both.contains("ろーぷ"),
        "{both}"
    );
}

/// Quit in the Dock, logging out or shutting down, right after the last word.
#[gpui::test]
fn the_system_waits_for_the_disk_too(cx: &mut TestAppContext) {
    use crate::session::{Ends, may_end};
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    cx.update(|cx| stage.desktop.watch_session(cx));
    let goes_on = hold_the_disk(&stage, cx);
    type_in(stage.window, "Half a thought", cx);
    // Nothing is lost, so nobody is asked. But the disk doesn't have it yet.
    assert_eq!(may_end(), Ends::AfterSaving);
    let mut asked = false;
    while let Ok(event) = stage.events.try_recv() {
        asked |= event == crate::Event::Quit;
        cx.update(|cx| stage.desktop.handle(event, cx));
    }
    assert!(asked);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt() && !crate::session::has_agreed());
    assert_eq!(may_end(), Ends::AfterSaving, "it goes on waiting");
    goes_on.send(()).unwrap();
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
    assert_eq!(may_end(), Ends::Now);
}

/// Whoever is signed in and has everything on the disk isn't in the way of a shutdown.
#[gpui::test]
fn the_system_never_waits_for_an_app_that_has_saved_everything(cx: &mut TestAppContext) {
    use crate::session::{Ends, may_end, told};
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    cx.update(|cx| stage.desktop.watch_session(cx));
    stage.wait("a moment without work", cx, |_, _| may_end() == Ends::Now);
    // Also right after the last word: the disk needs only a moment.
    type_in(stage.window, "Half a thought", cx);
    stage.wait("the same again", cx, |_, _| may_end() == Ends::Now);
    // The app is in the middle of something, so nobody can know.
    assert_eq!(cx.update(|_| may_end()), Ends::AfterSaving);
    assert_eq!(told(), Some(Ends::AfterSaving));
}

/// The system waits for the disk, and then something would be lost. In that wait of macOS nobody
/// could be sure to reach the question.
#[gpui::test]
fn the_system_stops_waiting_before_somebody_is_asked(cx: &mut TestAppContext) {
    use crate::session::{Ends, may_end, told};
    let mut stage = Stage::new(cx);
    cx.update(|cx| stage.desktop.watch_session(cx));
    let goes_on = hold_the_disk(&stage, cx);
    assert_eq!(may_end(), Ends::AfterSaving);
    while let Ok(event) = stage.events.try_recv() {
        cx.update(|cx| stage.desktop.handle(event, cx));
    }
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(told(), Some(Ends::AfterSaving));
    BUSY.set(Some("A card is still being moved."));
    goes_on.send(()).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    assert_eq!(told(), Some(Ends::Asks));
    BUSY.set(None);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(told(), None);
}

/// Keeps the store busy until the test says something, or is over.
pub(crate) fn hold_the_disk(stage: &Stage, cx: &mut TestAppContext) -> std::sync::mpsc::Sender<()> {
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let (goes_on, waits) = std::sync::mpsc::channel::<()>();
    let work = move |_: &mut aulora_storage::Store| {
        let _ = waits.recv();
    };
    cx.update(|cx| access.store(work, cx)).detach();
    goes_on
}

fn later(seconds: u64, cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(seconds));
    cx.run_until_parked();
}

#[gpui::test]
fn quitting_waits_for_a_slow_disk_and_says_so(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let goes_on = hold_the_disk(&stage, cx);
    cx.update(|cx| stage.desktop.request_quit(cx));
    // Quitting twice is no way around it.
    cx.update(|cx| stage.desktop.request_quit(cx));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt() && !crate::session::has_agreed());
    let page = stage.page(cx);
    assert!(
        !page.contains("still saving"),
        "nobody has to read that yet"
    );
    // Whatever somebody typed now would come too late.
    let before = stage.window.update(cx, |shell, _, cx| shell.snapshot(cx));
    type_in(stage.window, "Too late", cx);
    stage.press("ctrl-t", cx);
    assert!(
        stage
            .window
            .update(cx, |shell, _, _| shell.has_cover())
            .unwrap()
    );
    let after = stage.window.update(cx, |shell, _, cx| shell.snapshot(cx));
    assert_eq!(after.unwrap(), before.unwrap());
    later(1, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Aulora is still saving what you wrote"),
        "{page}"
    );
    assert!(!page.contains(crate::saving::ANYWAY));
    assert!(!crate::session::has_agreed());
    goes_on.send(()).unwrap();
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

#[gpui::test]
fn a_disk_that_never_answers_can_be_given_up(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let _goes_on = hold_the_disk(&stage, cx);
    cx.update(|cx| stage.desktop.request_quit(cx));
    later(1, cx);
    later(9, cx);
    // It says that something can be lost, and waits for somebody who has read that.
    assert!(stage.page(cx).contains("may not be saved"));
    later(60, cx);
    assert!(!crate::session::has_agreed());
    stage.tab_to(crate::saving::ANYWAY, cx);
    stage.press("enter", cx);
    cx.run_until_parked();
    assert!(crate::session::has_agreed());
}

#[gpui::test]
fn the_last_window_stays_until_the_disk_has_everything(cx: &mut TestAppContext) {
    if cfg!(target_os = "macos") {
        // The Dock keeps the app there.
        return;
    }
    let mut stage = Stage::new(cx);
    let goes_on = hold_the_disk(&stage, cx);
    let close = |cx: &mut TestAppContext| {
        VisualTestContext::from_window(stage.window.into(), cx).simulate_close()
    };
    assert!(!close(cx));
    later(1, cx);
    assert!(stage.page(cx).contains("still saving"));
    assert!(!close(cx) && !crate::session::has_agreed());
    goes_on.send(()).unwrap();
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

/// A broken server, or one that means harm. It always has more than the app has just taken.
#[gpui::test]
fn whoever_is_flooded_can_still_sign_out(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let socket = stage.socket;
    let flood = move |people: &People| {
        let noise = |_| Event::Received {
            socket,
            frame: Server::Signal {
                stream: "chat:nowhere".into(),
                kind: "typing".into(),
                data: Value::Null,
            },
        };
        people.bring((0..40).map(noise).collect());
    };
    let rounds = Rc::new(std::cell::Cell::new(0));
    let count = rounds.clone();
    let _floods = cx.update(|cx| {
        cx.observe(&stage.people, move |people, cx| {
            count.set(count.get() + 1);
            assert!(count.get() < 100, "nothing else gets a turn");
            flood(people.read(cx));
        })
    });
    stage.people.update(cx, |people, _| flood(people));
    // This comes back, although the server never ends.
    cx.run_until_parked();
    let turn = |cx: &mut TestAppContext| {
        rounds.set(0);
        cx.executor().advance_clock(crate::people::TURN);
        cx.run_until_parked();
    };
    for _ in 0..3 {
        turn(cx);
        assert!(rounds.get() > 0, "it goes on");
    }
    assert!(stage.page(cx).contains("general"));

    stage.people.update(cx, |people, cx| {
        let number = people.accounts().all()[0].number;
        people.sign_out(number, cx);
    });
    cx.run_until_parked();
    assert!(stage.page(cx).contains("Add a workspace"));
    // The server hears of it too, although its own noise stands before that.
    stage.wait("the goodbye", cx, |this, cx| {
        turn(cx);
        let path = aulora_api::identity::path::SIGN_OUT;
        this.asked.iter().any(|(_, to)| to == path)
    });
}

#[gpui::test]
fn a_feature_that_does_nothing_wakes_nobody(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    // What the start has asked the store for wakes others too.
    stage.rests(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let heard = Rc::new(std::cell::Cell::new(0));
    let count = heard.clone();
    let people = stage.people.clone();
    cx.update(|cx| cx.observe(&people, move |_, _| count.set(count.get() + 1)))
        .detach();
    cx.update(|cx| access.run(cx, |_, _| ((), vec![])));
    cx.run_until_parked();
    assert_eq!(heard.get(), 0);
    // A question leaves, so something can look different.
    let limits = aulora_api::attachments::GetLimits {};
    cx.update(|cx| access.ask(&limits, cx)).detach();
    cx.run_until_parked();
    assert!(heard.get() > 0);
}

#[gpui::test]
fn any_emoji_can_be_found_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Ready?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    // For a reaction.
    stage.press("shift-tab", cx);
    stage.tab_to("React with an emoji", cx);
    stage.press("enter", cx);
    stage.tab_to("More emojis", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Search emojis");
    type_in(stage.window, "rocket", cx);
    assert!(stage.page(cx).contains("found. rocket"));
    stage.press("enter", cx);
    stage.wait("the reaction", cx, |this, _| {
        !this.left("chat.react").is_empty()
    });
    assert_eq!(stage.left("chat.react")[0]["args"]["emoji"], "🚀");
    let there = stage.focused(cx);
    assert!(there.contains("Ready?"), "{there}");
    // It is among the few on a message now.
    stage.tab_to("React with an emoji", cx);
    stage.press("enter", cx);
    stage.tab_to("rocket", cx);

    // In the grid, for the composer. The one from before comes first.
    stage.tab_to("Add an emoji", cx);
    stage.press("enter", cx);
    stage.press("down", cx);
    assert_eq!(stage.focused(cx), "Emojis");
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Message");
    // A code at its second colon, and one from the list.
    type_in(stage.window, " :tada: :eye", cx);
    let page = stage.page(cx);
    assert!(page.contains("🚀 🎉 :eye"), "{page}");
    assert!(page.contains(":eye:, eye, 1 of "), "{page}");
    stage.press("escape", cx);
    stage.press("enter", cx);
    stage.wait("the message", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    assert_eq!(stage.left("chat.send")[0]["args"]["body"], "🚀 🎉 :eye");

    // Escape leads back without a choice.
    stage.tab_to("Add an emoji", cx);
    stage.press("enter", cx);
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "Message");
}

/// Each row of them is one stop for Tab, and the arrow keys go through it.
#[gpui::test]
fn the_groups_and_the_tones_of_emojis_are_reached_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Ready?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.tab_to("Add an emoji", cx);
    stage.press("enter", cx);
    stage.press("tab", cx);
    assert_eq!(stage.focused(cx), "Smileys and emotions");
    stage.press("right", cx);
    assert_eq!(stage.focused(cx), "People and body");
    stage.press("end", cx);
    assert_eq!(stage.focused(cx), "Flags");
    // It leads into the grid.
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Emojis");
    stage.press("tab", cx);
    assert_eq!(stage.focused(cx), "No skin tone");
    stage.press("right", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "light skin tone");
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let mut nodes = page["nodes"].as_object().unwrap().values();
    let light = nodes.find(|node| node["aria"]["label"] == "light skin tone");
    assert_eq!(light.unwrap()["aria"]["selected"], true);
    stage.press("tab", cx);
    assert_eq!(stage.focused(cx), "Close the emojis");
}

#[gpui::test]
fn the_group_that_is_marked_follows_the_wheel(cx: &mut TestAppContext) {
    use aulora_client_emoji::Group;
    use gpui::{ScrollDelta, ScrollEvent, point, px};
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Ready?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.tab_to("Add an emoji", cx);
    stage.press("enter", cx);
    let names = Group::ALL.map(Group::name);
    // Where the marked one stands among all groups.
    let marked = |stage: &Stage, cx: &mut TestAppContext| {
        let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
        let nodes = page["nodes"].as_object().unwrap().values();
        let marked = nodes.filter(|node| node["aria"]["selected"] == true);
        let marked = marked.filter_map(|node| {
            let label = node["aria"]["label"].as_str()?;
            names.iter().position(|name| *name == label)
        });
        marked.collect::<Vec<_>>()
    };
    // Turns the wheel all over the window, so some of it is over the emojis.
    let wheel = |stage: &Stage, by: f32, cx: &mut TestAppContext| {
        let mut view = VisualTestContext::from_window(stage.window.into(), cx);
        for x in (50_u16..1440).step_by(100) {
            for y in (50_u16..900).step_by(100) {
                view.simulate_event(ScrollEvent {
                    position: point(px(x.into()), px(y.into())),
                    delta: ScrollDelta::Pixels(point(px(0.), px(by))),
                    ..ScrollEvent::default()
                });
            }
        }
        view.run_until_parked();
    };
    assert_eq!(marked(&stage, cx), [0]);
    wheel(&stage, -300., cx);
    let first = marked(&stage, cx);
    assert!(first.len() == 1 && first[0] > 0, "{first:?}");
    wheel(&stage, -300., cx);
    let second = marked(&stage, cx);
    assert!(second.len() == 1 && second[0] > first[0], "{second:?}");
    wheel(&stage, 3_000., cx);
    assert_eq!(marked(&stage, cx), [0]);
}

#[gpui::test]
fn files_are_chosen_sent_shown_and_saved(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("aulora-chat-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let source = folder.join("plan.txt");
    std::fs::write(&source, "tiles").unwrap();
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Do you have the plan?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.tab_to("Add files", cx);
    stage.press("enter", cx);
    assert!(cx.did_prompt_for_paths());
    let chosen = source.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    let starts = |this: &Stage, _: &mut TestAppContext| !this.left("attachments.start").is_empty();
    stage.wait("the upload", cx, starts);
    assert!(stage.page(cx).contains("plan.txt"));
    // The message goes first, and waits for the file.
    stage.tab_to("Message", cx);
    type_in(stage.window, "Here it is", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("Not sent yet: Here it is"), "{page}");
    assert!(page.contains("Sending, 0 bytes of 5 bytes"), "{page}");
    assert!(stage.left("chat.send").is_empty());

    let start = stage.left("attachments.start")[0].clone();
    assert_eq!(start["args"]["name"], "plan.txt");
    let op = |frame: &Value| id(frame["op"].as_str().unwrap());
    let output = json!({"id": "a1", "partSize": 4 * 1024 * 1024, "parts": 1});
    let done = Server::Done {
        op: op(&start),
        output,
    };
    stage.hear(done, cx);
    stage.wait("the part", cx, |this, _| !this.puts.is_empty());
    let (ticket, bytes) = stage.puts.remove(0);
    assert_eq!(bytes, b"tiles");
    let arrived = Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 204,
            body: String::new(),
        }),
        refused: None,
    };
    stage.happens(arrived, cx);
    stage.wait("the end of the upload", cx, |this, _| {
        !this.left("attachments.finish").is_empty()
    });
    let finish = stage.left("attachments.finish")[0].clone();
    let done = Server::Done {
        op: op(&finish),
        output: json!("a1"),
    };
    stage.hear(done, cx);
    stage.wait("the message", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    let sent = stage.left("chat.send")[0].clone();
    assert_eq!(sent["args"]["attachments"], json!(["a1"]));

    // One that came from someone else, whose name tries something.
    let theirs = Message {
        attachments: vec![id("f1")],
        ..message(2, "theo", "")
    };
    stage.event(11, &theirs, cx);
    let about = json!([{"id": "f1", "uploader": "theo", "size": 5, "name": "../map.pdf",
        "mime": "application/pdf", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/attachments/content/t1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    let page = stage.page(cx);
    assert!(page.contains("File map.pdf, 5 bytes"), "{page}");
    stage.tab_to("Message", cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Save map.pdf", cx);
    stage.press("enter", cx);
    assert!(cx.did_prompt_for_new_path());
    let target = folder.join("map.pdf");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    stage.wait("the download", cx, |this, _| !this.fetches.is_empty());
    let ticket = stage.fetches.remove(0);
    let bytes = Event::Fetched {
        ticket,
        status: 206,
        bytes: Some(Bytes(b"slate".to_vec())),
    };
    stage.happens(bytes, cx);
    let whole = target.clone();
    stage.wait("the saved file", cx, move |_, _| whole.exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"slate");
    assert!(stage.page(cx).contains("Saved"));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui::test]
fn someone_is_asked_before_a_place_can_leave(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("aulora-place-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // What cameras store without developing it can't be cleaned.
    let source = folder.join("lake.tif");
    let mut raw = b"II*\0\x08\0\0\0".to_vec();
    raw.resize(64, 0);
    std::fs::write(&source, raw).unwrap();
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "How was it?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    stage.tab_to("Add files", cx);
    stage.press("enter", cx);
    cx.simulate_path_prompt_response(move |_| Some(vec![source]));
    stage.wait("the question", cx, |this, cx| {
        this.page(cx).contains("Send anyway: lake.tif")
    });
    stage.tab_to("Message", cx);
    type_in(stage.window, "At the lake", cx);
    let asks = |stage: &Stage, cx: &mut TestAppContext| {
        stage.press("enter", cx);
        let there = stage.focused(cx);
        assert!(there.starts_with("lake.tif. "), "{there}");
        assert!(there.contains("leaves after your answer"), "{there}");
        assert!(stage.left("attachments.start").is_empty());
        assert!(!stage.page(cx).contains("Not sent yet"));
    };
    asks(&stage, cx);
    // They change their mind, and everything is still there.
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "Message");
    assert!(!stage.page(cx).contains("leaves after your answer"));
    asks(&stage, cx);
    stage.tab_to("Send anyway: lake.tif", cx);
    stage.press("enter", cx);
    stage.wait("the upload", cx, |this, _| {
        !this.left("attachments.start").is_empty()
    });
    assert_eq!(stage.focused(cx), "Message");
    let page = stage.page(cx);
    assert!(page.contains("Not sent yet: At the lake"), "{page}");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui::test]
fn a_film_plays_in_its_row_until_a_call_begins_or_its_message_goes(cx: &mut TestAppContext) {
    use aulora_player::{Frame, Look, Order, State, fixtures};
    // From here on no player of this computer is asked.
    assert!(fixtures::played().is_empty());
    let film = fixtures::samples::film(b"avc1", 1, false);
    let mut stage = Stage::new(cx);
    let theirs = Message {
        attachments: vec![id("f1"), id("f2")],
        ..message(1, "theo", "The lake")
    };
    stage.has(vec![theirs.clone()], 1, cx);
    stage.name_everyone(cx);
    let about = |id: &str, name: &str, size: usize| {
        json!({"id": id, "uploader": "theo", "size": size, "name": name,
            "mime": "video/mp4", "dimensions": null, "blurhash": null, "createdAt": 0,
            "url": format!("/v2/attachments/content/{id}"), "thumbnailUrl": null})
    };
    let list = b"#EXTM3U\nhttps://example.org/a.ts\n".to_vec();
    let all = json!([
        about("f1", "lake.mp4", film.len()),
        about("f2", "list.mp4", list.len())
    ]);
    stage.answer("attachments.get", &all, cx);
    stage.page(cx);
    let arrives = |stage: &mut Stage, bytes: Vec<u8>, cx: &mut TestAppContext| {
        stage.wait("the download", cx, |this, _| !this.fetches.is_empty());
        let event = Event::Fetched {
            ticket: stage.fetches.remove(0),
            status: 206,
            bytes: Some(Bytes(bytes)),
        };
        stage.happens(event, cx);
    };
    stage.tab_to("Message", cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Play lake.mp4", cx);
    stage.press("enter", cx);
    // The keyboard stays where the button was.
    assert_eq!(stage.focused(cx), "Stop loading lake.mp4");
    arrives(&mut stage, film, cx);
    stage.wait("the player", cx, |_, _| !fixtures::played().is_empty());
    let player = fixtures::played().remove(0);
    assert_eq!(player.orders().last(), Some(&Order::Play));
    // Nothing of the name that somebody sent is on the disk.
    let copy = player.path();
    assert!(copy.ends_with("Aulora.mp4") && copy.exists());
    player.says(Look {
        state: State::Playing,
        at: 12.,
        length: Some(60.),
        ..Look::default()
    });
    player.shows(Frame {
        wide: 2,
        high: 2,
        bytes: vec![9; 16],
    });
    cx.executor().advance_clock(Duration::from_millis(40));
    cx.run_until_parked();
    let page = stage.page(cx);
    assert!(page.contains("0:12 of 1:00"), "{page}");
    assert_eq!(stage.focused(cx), "Pause lake.mp4");
    stage.press("enter", cx);
    assert_eq!(player.orders(), [Order::Pause]);
    stage.tab_to("Position in lake.mp4", cx);
    stage.press("right", cx);
    assert_eq!(player.orders(), [Order::Seek(17.)]);
    stage.tab_to("Volume", cx);
    stage.press("home", cx);
    assert_eq!(player.orders(), [Order::Volume(0.)]);

    // A list of addresses with the name of a film never reaches a player.
    stage.tab_to("Play list.mp4", cx);
    stage.press("enter", cx);
    arrives(&mut stage, list, cx);
    stage.wait("the refusal", cx, |this, cx| {
        this.page(cx).contains("can’t play this kind of file")
    });
    assert_eq!(fixtures::played().len(), 1);
    assert_eq!(stage.focused(cx), "Try again list.mp4");

    stage.press("shift-tab", cx);
    stage.tab_to("Play lake.mp4", cx);
    stage.press("enter", cx);
    player.orders();
    let begins = aulora_ui_gpui::CallState {
        active: true,
        ..Default::default()
    };
    let call = aulora_ui_gpui::Call {
        state: begins,
        place: "Tiles".into(),
        server: "s".into(),
        route: aulora_workspace::Route::home("chat").unwrap(),
        elapsed: Duration::ZERO,
        push_to_talk: false,
    };
    let window = stage.window;
    window
        .update(cx, |shell, _, cx| shell.show_call(Some(call), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(player.orders(), [Order::Pause]);

    let gone = Message {
        deleted_at: Some(1_800_000_900_000),
        body: None,
        attachments: vec![],
        ..theirs
    };
    stage.event(11, &gone, cx);
    stage.page(cx);
    cx.run_until_parked();
    assert!(!player.is_open() && !copy.exists());
}

/// Somebody plays a film that comes in three parts and describes itself at its end. Its first
/// part and its last are here now, and it returns the one between them.
fn half_a_film(stage: &mut Stage, cx: &mut TestAppContext) -> Vec<u8> {
    use aulora_player::fixtures;
    // From here on no player of this computer is asked.
    assert!(fixtures::played().is_empty());
    let part = usize::try_from(PART).unwrap();
    let film = fixtures::samples::long_film(2 * part);
    let theirs = Message {
        attachments: vec![id("f1")],
        ..message(1, "theo", "The lake")
    };
    stage.has(vec![theirs], 1, cx);
    stage.name_everyone(cx);
    let about = json!([{"id": "f1", "uploader": "theo", "size": film.len(), "name": "lake.mp4",
        "mime": "video/mp4", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/attachments/content/f1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    stage.page(cx);
    stage.tab_to("Message", cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Play lake.mp4", cx);
    stage.press("enter", cx);
    part_comes(stage, 206, film[..part].to_vec(), cx);
    assert!(fixtures::played().is_empty());
    // Another part has another length, so it would be refused.
    part_comes(stage, 206, film[2 * part..].to_vec(), cx);
    stage.wait("the player", cx, |_, _| !fixtures::played().is_empty());
    film[part..2 * part].to_vec()
}

fn part_comes(stage: &mut Stage, status: u16, bytes: Vec<u8>, cx: &mut TestAppContext) {
    stage.wait("the question for a part", cx, |this, _| {
        !this.fetches.is_empty()
    });
    let event = Event::Fetched {
        ticket: stage.fetches.remove(0),
        status,
        bytes: Some(Bytes(bytes)),
    };
    stage.happens(event, cx);
}

#[gpui::test]
fn a_film_begins_before_all_of_it_is_here(cx: &mut TestAppContext) {
    use aulora_player::{Order, fixtures};
    let mut stage = Stage::new(cx);
    let rest = half_a_film(&mut stage, cx);
    let player = fixtures::played().remove(0);
    assert_eq!(player.orders().last(), Some(&Order::Play));
    assert!(stage.page(cx).contains("Loading, "));
    assert_eq!(stage.focused(cx), "Pause lake.mp4");
    part_comes(&mut stage, 206, rest, cx);
    stage.wait("the rest of it", cx, |this, cx| {
        !this.page(cx).contains("Loading, ")
    });
    // It goes on as if nothing had happened.
    assert_eq!((fixtures::played().len(), player.is_open()), (1, true));
    assert!(player.orders().is_empty());
}

#[gpui::test]
fn a_film_that_only_plays_as_a_whole_begins_once_it_is_here(cx: &mut TestAppContext) {
    use aulora_player::{Look, Order, Problem, fixtures};
    let mut stage = Stage::new(cx);
    let rest = half_a_film(&mut stage, cx);
    let first = fixtures::played().remove(0);
    first.says(Look {
        problem: Some(Problem::Missing("H.264 video".into())),
        ..Look::default()
    });
    cx.executor().advance_clock(Duration::from_millis(40));
    cx.run_until_parked();
    // Nobody can say yet whether that is true.
    let page = stage.page(cx);
    assert!(!page.contains("nothing that plays") && page.contains("Loading, "));
    part_comes(&mut stage, 206, rest, cx);
    stage.wait("another try", cx, |_, _| fixtures::played().len() == 2);
    let second = fixtures::played().remove(1);
    assert!(second.orders().contains(&Order::Play) && second.is_open());
    assert!(second.path().ends_with("Aulora.mp4") && !first.is_open());
}

#[gpui::test]
fn a_film_that_breaks_off_says_why(cx: &mut TestAppContext) {
    use aulora_player::fixtures;
    let mut stage = Stage::new(cx);
    half_a_film(&mut stage, cx);
    let player = fixtures::played().remove(0);
    let refusal = json!({"code": "denied", "message": "You can’t read this file."});
    part_comes(&mut stage, 403, refusal.to_string().into_bytes(), cx);
    stage.wait("the reason", cx, |this, cx| {
        this.page(cx).contains("You can’t read this file.")
    });
    assert_eq!(stage.focused(cx), "Try again lake.mp4");
    assert!(!player.is_open() && !player.path().exists());
}

#[gpui::test]
fn a_pdf_is_read_with_the_keyboard_and_leads_back(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let theirs = Message {
        attachments: vec![id("f1")],
        ..message(1, "theo", "The plan")
    };
    stage.has(vec![theirs], 1, cx);
    stage.name_everyone(cx);
    let about = json!([{"id": "f1", "uploader": "theo", "size": 5, "name": "plan.pdf",
        "mime": "application/pdf", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/attachments/content/f1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    stage.page(cx);
    stage.tab_to("Message", cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Open plan.pdf", cx);
    stage.press("enter", cx);
    let sizes = json!({"sizes": [[595.0, 842.0], [595.0, 842.0]], "url": "/v2/p"});
    stage.answer("files/pages", &sizes, cx);
    stage.wait("the pictures of the pages", cx, |this, cx| {
        this.page(cx);
        !this.fetches.is_empty()
    });
    let text = json!({"text": "Tiles for the roof", "boxes": vec![[1., 1., 2., 2.]; 18],
        "complete": true, "missing": true});
    stage.answer("files/page-text", &text, cx);
    let page = stage.page(cx);
    assert!(page.contains("Page 1 of 2. Some characters"), "{page}");
    assert!(page.contains("Tiles for the roof"), "{page}");
    // The pages have the keyboard at once.
    assert_eq!(stage.focused(cx), "PDF plan.pdf");
    stage.press("end", cx);
    stage.page(cx);
    let page = stage.page(cx);
    assert!(page.contains("Page 2 of 2"), "{page}");
    stage.answer("files/page-text", &text, cx);
    stage.tab_to("Copy the text of this page", cx);
    // Mod+F leads to the search, and Enter to each place, which is selected then.
    stage.press(
        if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        },
        cx,
    );
    assert_eq!(stage.focused(cx), "Find in this PDF");
    type_in(stage.window, "ROOF 0", cx);
    assert!(!stage.page(cx).contains("places."));
    stage.press("backspace", cx);
    assert!(stage.page(cx).contains("2 places."), "{}", stage.page(cx));
    stage.press("enter", cx);
    // It begins at the page that somebody reads.
    assert!(stage.page(cx).contains("2 of 2."), "{}", stage.page(cx));
    stage.tab_to("Copy what is selected", cx);
    stage.press("enter", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("roof"));
    // The first Escape lets go of the selection.
    stage.press("escape", cx);
    assert!(!stage.focused(cx).contains("The plan"));
    stage.press("escape", cx);
    assert!(stage.focused(cx).contains("The plan"));
}

#[gpui::test]
fn a_film_and_its_copy_go_with_the_account(cx: &mut TestAppContext) {
    use aulora_player::fixtures;
    assert!(fixtures::played().is_empty());
    let film = fixtures::samples::film(b"avc1", 1, false);
    let mut stage = Stage::new(cx);
    let theirs = Message {
        attachments: vec![id("f1")],
        ..message(1, "theo", "The lake")
    };
    stage.has(vec![theirs], 1, cx);
    let about = json!([{"id": "f1", "uploader": "theo", "size": film.len(), "name": "lake.mp4",
        "mime": "video/mp4", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/attachments/content/f1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    stage.page(cx);
    stage.tab_to("Message", cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Play lake.mp4", cx);
    stage.press("enter", cx);
    stage.wait("the download", cx, |this, _| !this.fetches.is_empty());
    let event = Event::Fetched {
        ticket: stage.fetches.remove(0),
        status: 206,
        bytes: Some(Bytes(film)),
    };
    stage.happens(event, cx);
    stage.wait("the player", cx, |_, _| !fixtures::played().is_empty());
    let player = fixtures::played().remove(0);
    let copy = player.path();
    assert!(player.is_open() && copy.exists());
    stage.people.update(cx, |people, cx| {
        let number = people.accounts().all()[0].number;
        people.sign_out(number, cx);
    });
    cx.run_until_parked();
    assert!(!player.is_open() && !copy.exists());
}

#[gpui::test]
fn a_picture_opens_in_place_of_the_conversation_and_leads_back(cx: &mut TestAppContext) {
    let mut png = vec![];
    let picture = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
    let to = &mut std::io::Cursor::new(&mut png);
    picture.write_to(to, image::ImageFormat::Png).unwrap();
    let mut stage = Stage::new(cx);
    let both = Message {
        attachments: vec![id("f1"), id("f2")],
        ..message(1, "theo", "The lake")
    };
    stage.has(vec![both], 1, cx);
    stage.name_everyone(cx);
    let about = |id: &str, name: &str| {
        json!({"id": id, "uploader": "theo", "size": png.len(), "name": name,
            "mime": "image/png", "dimensions": "3x2", "blurhash": null, "createdAt": 0,
            "url": format!("/v2/attachments/content/{id}"), "thumbnailUrl": null})
    };
    let all = json!([about("f1", "lake.png"), about("f2", "boat.png")]);
    stage.answer("attachments.get", &all, cx);
    // Rows load their pictures once they are in view.
    stage.page(cx);
    let load = |stage: &mut Stage, count: usize, cx: &mut TestAppContext| {
        stage.wait("the pictures", cx, |this, _| this.fetches.len() == count);
        for ticket in std::mem::take(&mut stage.fetches) {
            let bytes = Some(Bytes(png.clone()));
            let event = Event::Fetched {
                ticket,
                status: 206,
                bytes,
            };
            stage.happens(event, cx);
        }
    };
    load(&mut stage, 2, cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Show lake.png", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Picture lake.png");
    assert_eq!(stage.within(cx), None, "nobody sees the messages");
    let page = stage.page(cx);
    assert!(page.contains("1 of 2") && page.contains("Loading…"));
    assert!(
        !page.contains("The lake"),
        "nothing behind it can be reached"
    );
    load(&mut stage, 1, cx);
    assert!(stage.page(cx).contains("Actual size"));
    stage.press("right", cx);
    assert_eq!(stage.focused(cx), "Picture boat.png");
    // Somebody goes on before it is there, and its rest is for nobody.
    stage.press("left", cx);
    assert!(stage.page(cx).contains("1 of 2"));
    stage.press("escape", cx);
    let there = stage.focused(cx);
    assert!(there.contains("The lake"), "{there}");
}

#[gpui::test]
fn a_link_to_github_has_a_card_below_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let url = "https://github.com/ridgeline/maps/pull/7";
    let linked = message(1, "theo", &format!("Look at {url}"));
    stage.has(vec![linked, message(2, "theo", "Nothing else")], 2, cx);
    stage.name_everyone(cx);
    // What Theo showed everybody. It needs no account there.
    let shared = json!({"url": url, "title": "Show the tide", "kind": "pull", "state": "open"});
    let cards = json!([{"message": "m1", "shared": shared}]);
    stage.answer("github.cards", &cards, cx);
    let page = stage.page(cx);
    let card = "Show the tide, ridgeline/maps#7, Pull request, open";
    assert!(page.contains(&format!("From GitHub: {card}")), "{page}");
    // The first Tab leads to the row, and then its card is in reach.
    stage.press("shift-tab", cx);
    stage.press("up", cx);
    stage.tab_to(card, cx);
}

#[gpui::test]
fn whoever_may_only_read_still_has_the_keyboard_somewhere(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Where do we meet?")], 1, cx);
    stage.name_everyone(cx);
    assert_eq!(stage.focused(cx), "Message");
    let mut general = fixtures::channel("general", "text", 0);
    let rights = [Permission::ViewChannel, Permission::ReadHistory];
    general["permissions"] = json!(Permissions::of(&rights));
    let workspace = fixtures::workspace(&[], &[general]);
    stage.snapshot("workspace", 2, workspace, cx);
    // The field goes while it has the keyboard.
    stage.page(cx);
    assert_eq!(stage.focused(cx), "You can't write here.");
    stage.press("shift-tab", cx);
    assert!(stage.focused(cx).contains("Where do we meet?"));
    // Nothing that opens at the side leads into the void either.
    stage.tab_to("Members of this conversation", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Find people by name");
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "You can't write here.");
}

/// As in 1.x, whose window was only hidden.
#[gpui::test]
fn someone_goes_on_in_the_same_field_after_the_tray(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let root = Message {
        replies: Some(Replies {
            count: 1,
            last_at: 0,
            people: vec![id("theo")],
        }),
        ..message(1, "theo", "Where do we meet?")
    };
    stage.has(vec![root], 1, cx);
    let tray = System {
        tray: true,
        ..System::default()
    };
    cx.update(|cx| Settings::set_system(tray, cx));
    let again = |stage: &mut Stage, cx: &mut TestAppContext| {
        let mut view = VisualTestContext::from_window(stage.window.into(), cx);
        assert!(view.simulate_close());
        let closes = |_: &mut Shell, w: &mut Window, _: &mut Context<Shell>| w.remove_window();
        stage.window.update(cx, closes).unwrap();
        assert!(windows(&stage.desktop, cx).is_empty());
        cx.update(|cx| stage.desktop.show(cx));
        stage.window = windows(&stage.desktop, cx)[0];
        let mut view = VisualTestContext::from_window(stage.window.into(), cx);
        view.simulate_accessibility_activation();
        stage.page(cx);
        cx.run_until_parked();
    };
    stage.press("shift-tab", cx);
    stage.press("up", cx);
    stage.tab_to("1 reply", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Reply in the thread");
    again(&mut stage, cx);
    assert_eq!(stage.focused(cx), "Reply in the thread");
    stage.tab_to("Filter conversations", cx);
    again(&mut stage, cx);
    assert_eq!(stage.focused(cx), "Filter conversations");
    // Everywhere else it begins with the message, and the thread is only open.
    stage.tab_to("Members of this conversation", cx);
    again(&mut stage, cx);
    assert_eq!(stage.focused(cx), "Message");
    assert!(stage.page(cx).contains("Reply in the thread"));
}
