//! The whole app in a window, with a real engine in a room that isn't there. The test plays
//! the server, and nothing here reaches a network, a microphone or a screen.
use super::*;
use crate::{
    chat::tests::{ELSEWHERE, HOME, kept},
    desktop::{
        Desktop,
        tests::{settle, start, windows},
    },
};
use aulora_account::{Do, Event, Kept, Saved, fixtures};
use aulora_api::{Failure, Server, SessionOver, access::Permission};
use aulora_api_client::Reply;
use aulora_calls::{
    MakeHosts,
    fixtures::{Limit, Room, call, hosts},
};
use aulora_client_notices::Cue;
use aulora_client_update::Phase as Update;
use aulora_from_1x::{Past, Places};
use aulora_media::{
    audio::{
        AudioSink,
        device::{
            AudioHost, Broken, Device, DeviceError, DeviceList, InputSink, OpenStream, OutputSource,
        },
    },
    camera::{CameraHost, CameraSink, OpenCamera},
    engine::{Hosts, Problem, TileKey},
    quality::Stage as Reduction,
    settings::{BackgroundEffect, BlurStrength, CameraResolution, ShareResolution, Suppression},
    share::{
        self, Capture, ShareError, ShareEvent, ShareHost, ShareSink, ShareSource, SourceId,
        SourceKind, SystemAudio, SystemSound,
    },
    synthetic::{ColourCamera, ColourScreen, ToneAudio},
    transcriber::TranscriberState,
    video::{Layer, ShareProfile},
};
use aulora_ui_gpui::Shell;
use gpui::{
    BorrowAppContext, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, WindowHandle,
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::Instant,
};

/// The usual one, and one that another program has.
struct Cameras(ColourCamera);
impl CameraHost for Cameras {
    fn devices(&self) -> Vec<Device> {
        let taken = Device {
            id: "taken".into(),
            name: "Taken camera".into(),
        };
        self.0.devices().into_iter().chain([taken]).collect()
    }
    fn open(
        &self,
        id: Option<&str>,
        size: Layer,
        sink: CameraSink,
    ) -> Result<OpenCamera, DeviceError> {
        if id == Some("taken") {
            return Err(DeviceError::Busy);
        }
        self.0.open(id, size, sink)
    }
}

fn with_two_cameras(others: MakeHosts) -> MakeHosts {
    Box::new(move |control| Hosts {
        camera: Arc::new(Cameras(ColourCamera::new([255, 0, 0]))),
        ..others(control)
    })
}

/// For one test: what 1.x has left, and what 2.0 keeps.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("aulora-calls-{}-{next}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(folder.join("theirs/migration/v1")).unwrap();
        fs::create_dir_all(folder.join("ours")).unwrap();
        Self(folder)
    }

    /// What the app finds of 1.x when it starts.
    fn past(&self) -> Past {
        let places = Places {
            data: Some(self.0.join("theirs")),
            web: None,
            cache: None,
        };
        Past::open(&self.0.join("ours"), &places).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Stage {
    limit: Limit,
    folder: Folder,
    desktop: Rc<Desktop>,
    people: Entity<People>,
    calling: Entity<Calling>,
    window: WindowHandle<Shell>,
    socket: u64,
    /// What went to the server on the connection.
    frames: Vec<Value>,
    /// Questions that wait for an answer: ticket and path.
    asked: Vec<(u64, String)>,
    /// Connections to other servers.
    others: Vec<u64>,
    _events: async_channel::Receiver<crate::Event>,
}

impl Stage {
    /// Mira's app on the page with the calls. Theo is in the call of a voice channel. She never
    /// had 1.x.
    fn new(cx: &mut TestAppContext) -> Self {
        let this = Self::starts(cx);
        this.finds(None, cx);
        this
    }

    /// The same with other devices.
    fn with(change: impl FnOnce(MakeHosts) -> MakeHosts, cx: &mut TestAppContext) -> Self {
        let devices = change(with_two_cameras(hosts(Room::default())));
        let this = Self::made(devices, vec![], cx);
        this.finds(None, cx);
        this
    }

    /// 1.x has left this in `choices.json`, and the app has just read it.
    fn finds(&self, choices: Option<&str>, cx: &mut TestAppContext) {
        if let Some(choices) = choices {
            let file = self.folder.0.join("theirs/migration/v1/choices.json");
            fs::write(file, choices).unwrap();
        }
        let past = self.folder.past();
        cx.update(|cx| {
            self.people
                .update(cx, |people, cx| people.found_past(past, cx));
        });
        cx.run_until_parked();
    }

    /// The same, before it is known what 1.x has left.
    fn starts(cx: &mut TestAppContext) -> Self {
        Self::beside(vec![], cx)
    }

    /// The same if somebody is signed in to these servers too.
    fn beside(others: Vec<Kept>, cx: &mut TestAppContext) -> Self {
        Self::made(with_two_cameras(hosts(Room::default())), others, cx)
    }

    fn made(devices: MakeHosts, others: Vec<Kept>, cx: &mut TestAppContext) -> Self {
        let limit = Limit::new(Duration::from_secs(180));
        let (desktop, events) = start(cx);
        // The store and the engine have threads of their own.
        cx.executor().allow_parking();
        let people = cx.update(|cx| People::played_with(Some(devices), cx));
        cx.update(|cx| desktop.connect(people.clone(), cx));
        let opener = desktop.clone();
        cx.update(|cx| crate::open(opener, None, &[], crate::DEFAULT_SIZE, None, cx));
        let window = windows(&desktop, cx)[0];
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_accessibility_activation();
        let folder = Folder::new();
        let calling = desktop.calling();
        let file = folder.0.join("ours/calls.json");
        cx.update(|cx| calling.update(cx, |calling, _| calling.file = Some(file)));
        let mut this = Self {
            limit,
            folder,
            calling,
            desktop,
            people,
            window,
            socket: 0,
            frames: vec![],
            asked: vec![],
            others: vec![],
            _events: events,
        };
        let mut accounts = vec![kept(HOME, "mira")];
        accounts.extend(others);
        let saved = Saved {
            accounts,
            visit: None,
        };
        this.happens(Event::Recalled(Ok(saved)), cx);
        this.wait("a connection", cx, |this, _| this.socket != 0);
        let welcome = Server::Welcome {
            epoch: 1_800_000_000_000,
            user: fixtures::id("mira"),
            session: fixtures::id("s1"),
        };
        this.hear(welcome, cx);
        this.snapshot("user:mira", fixtures::user(true, &[], false), cx);
        let mut voice = fixtures::channel("voice", "voice", 0);
        let rights = [Permission::ViewChannel, Permission::Connect];
        let rights = rights
            .iter()
            .fold(0_u64, |all, one| all | (1 << *one as u64));
        voice["permissions"] = json!(rights.to_string());
        let workspace = fixtures::workspace(&[], &[voice]);
        this.snapshot("workspace", workspace, cx);
        let calls = json!({"available": true, "calls": [call(1, &[("theo", 1)])]});
        this.snapshot("calls", calls, cx);
        this.answer(
            "people.by_id",
            &json!([fixtures::person("theo", "Theo Park", None)]),
            cx,
        );
        let server = cx.update(|cx| id_of(&this.people.read(cx).accounts().all()[0]).unwrap());
        let link = format!("aulora://open/{server}/calls");
        cx.update(|cx| this.desktop.follow(&link, cx));
        cx.run_until_parked();
        this
    }

    fn wait(
        &mut self,
        what: &str,
        cx: &mut TestAppContext,
        done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        self.limit.waits_for(what);
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            cx.run_until_parked();
            for order in cx.update(|cx| self.people.read(cx).orders()) {
                match order {
                    Do::Open { socket, origin, .. } if origin.as_str() == HOME => {
                        self.socket = socket;
                    }
                    Do::Open { socket, .. } => self.others.push(socket),
                    Do::Frame { text, .. } => {
                        self.frames.push(serde_json::from_str(&text).unwrap());
                    }
                    Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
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

    /// The app is in front of all others, as when somebody works with it.
    fn comes_to_front(&self, cx: &mut TestAppContext) {
        let window = self.window;
        window.update(cx, |_, w, _| w.activate_window()).unwrap();
        cx.run_until_parked();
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

    fn snapshot(&self, stream: &str, data: Value, cx: &mut TestAppContext) {
        let stream = stream.to_owned();
        let frame = Server::Snapshot {
            stream: stream.clone(),
            head: 1,
            data,
        };
        self.hear(frame, cx);
        self.hear(Server::Ready { stream, cursor: 1 }, cx);
    }

    /// The newest state of a call.
    fn event(&self, seq: i64, call: &Value, cx: &mut TestAppContext) {
        let frame = Server::Event {
            stream: "calls".into(),
            seq,
            kind: "call".into(),
            data: Some(json!({"id": call["id"], "call": call})),
        };
        self.hear(frame, cx);
    }

    fn answer(&mut self, query: &str, answer: &Value, cx: &mut TestAppContext) {
        let path = format!("/{query}");
        self.wait(query, cx, |this, _| {
            this.asked.iter().any(|(_, to)| to.ends_with(&path))
        });
        for (ticket, to) in std::mem::take(&mut self.asked) {
            if !to.ends_with(&path) {
                self.asked.push((ticket, to));
                continue;
            }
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

    /// Answers whatever the calls and the notices want to know about this person, until
    /// `done`. Both ask by themselves.
    fn knows_wishes(
        &mut self,
        what: &str,
        cx: &mut TestAppContext,
        done: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        let answers = [
            (
                "people.status",
                json!({"choice": "automatic", "presence":
                    {"user": "mira", "status": "online", "text": null, "version": 1}}),
            ),
            (
                "notifications.preferences",
                json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
                    "noConnections": false, "channels": [], "next": null}),
            ),
            ("chat.unread", json!([])),
            ("connections.list", json!([])),
        ];
        for _ in 0..1_500 {
            // This takes what has been asked by now.
            self.wait("questions", cx, |_, _| true);
            for (query, answer) in &answers {
                let path = format!("/{query}");
                if self.asked.iter().any(|(_, to)| to.ends_with(&path)) {
                    self.answer(query, answer, cx);
                }
            }
            if done(self, cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{what} never came. Asked: {:?}", self.asked);
    }

    /// Waits for a command, and takes it: its ID and what it says.
    fn command(&mut self, name: &str, cx: &mut TestAppContext) -> (Id, Value) {
        self.wait(name, cx, |this, _| {
            this.frames.iter().any(|frame| frame["name"] == name)
        });
        let at = self.frames.iter().position(|frame| frame["name"] == name);
        let frame = self.frames.remove(at.unwrap());
        let op = fixtures::id(frame["op"].as_str().unwrap());
        (op, frame["args"].clone())
    }

    /// Everything that a screen reader finds in the window.
    fn page(&self, cx: &mut TestAppContext) -> String {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        view.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.debug_a11y_tree_json().unwrap()
        })
    }

    fn sees(&mut self, words: &str, cx: &mut TestAppContext) {
        self.wait(words, cx, |this, cx| this.page(cx).contains(words));
    }

    fn press(&self, key: &'static str, cx: &mut TestAppContext) {
        let mut view = VisualTestContext::from_window(self.window.into(), cx);
        view.simulate_keystrokes(key);
        // A button answers when the key comes up again.
        let keystroke = Keystroke::parse(key).unwrap();
        view.simulate_event(KeyUpEvent { keystroke });
        view.run_until_parked();
    }

    /// The name of what has the keyboard.
    fn focused(&self, cx: &mut TestAppContext) -> String {
        let page: Value = serde_json::from_str(&self.page(cx)).unwrap();
        let focus = page["gpui_focus"].as_str().unwrap_or_default();
        let label = page["nodes"][focus]["aria"]["label"].as_str();
        label.unwrap_or_default().to_owned()
    }

    /// Goes to a button with the keyboard, and presses it.
    fn choose(&self, name: &str, cx: &mut TestAppContext) {
        self.limit.waits_for(name);
        let mut passed = vec![];
        for _ in 0..80 {
            let here = self.focused(cx);
            if here == name {
                return self.press("enter", cx);
            }
            passed.push(here);
            self.press("tab", cx);
        }
        panic!("Tab never came to {name}, only to {passed:?}");
    }

    /// Lets Mira into the call that her app asked for, with a transcript if there is one.
    fn let_in(&mut self, transcript: Option<&str>, cx: &mut TestAppContext) -> Value {
        let (op, args) = self.command("calls.join", cx);
        assert_eq!(args["call"], "c1");
        let mut entered = call(2, &[("theo", 1), ("mira", 4)]);
        entered["transcript"] = json!(transcript);
        entered["participants"][1]["client"] = args["client"].clone();
        let joined = json!({"type": "joined", "call": entered, "generation": 4, "created": false});
        self.hear(Server::Done { op, output: joined }, cx);
        let grant = json!({"type": "grant", "grant": {
            "url": "wss://calls.example.org", "token": "t", "generation": 4, "room": 1,
            "expiresAt": 9_000_000, "serverNow": 1_000,
            "rights": {"speak": true, "camera": true, "share": true},
        }});
        self.answer("calls.grant", &grant, cx);
        let relay = json!({"urls": ["turn:relay.example.org"], "username": "u",
            "credential": "p", "ttlSeconds": 3_600, "expiresAt": 3_600});
        self.answer("calls.relay", &relay, cx);
        self.wait("the call", cx, |this, cx| {
            this.view(cx)
                .is_some_and(|view| view.phase == Phase::Connected)
        });
        entered
    }

    fn view(&self, cx: &mut TestAppContext) -> Option<CallView> {
        cx.update(|cx| self.calling.read(cx).view().cloned())
    }

    fn join(&mut self, transcript: Option<&str>, cx: &mut TestAppContext) -> Value {
        self.sees("Join the call in voice", cx);
        self.choose("Join the call in voice", cx);
        self.sees("Call in voice", cx);
        self.choose("Join", cx);
        self.let_in(transcript, cx)
    }
}

#[gpui::test]
fn someone_joins_with_the_keyboard_and_leaves_again(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.sees("Join the call in voice", cx);
    // The page is what screen readers find. Text without an ID isn't in it.
    assert!(stage.page(cx).contains("1 person"));
    stage.choose("Join the call in voice", cx);
    stage.sees("In the call: Theo Park", cx);
    stage.choose("Come in muted", cx);
    let muted = cx.update(|cx| stage.calling.read(cx).settings(cx).join_muted);
    assert!(muted);
    stage.choose("Join", cx);
    stage.let_in(None, cx);
    assert!(stage.view(cx).unwrap().media.muted);
    for words in [
        "The call",
        "Theo Park",
        "2 people",
        "Return to the call in voice",
    ] {
        stage.sees(words, cx);
    }
    stage.choose("Mute", cx);
    stage.wait("being heard", cx, |stage, cx| {
        !stage.view(cx).unwrap().media.muted
    });
    stage.choose("People", cx);
    stage.sees("Louder: Theo Park, now 100 percent", cx);
    let page = stage.page(cx);
    for words in ["Mute for all", "Remove Theo Park", "for everyone"] {
        assert!(!page.contains(words), "Mira is no host: {words}");
    }
    stage.choose("Louder: Theo Park, now 100 percent", cx);
    stage.sees("now 125 percent", cx);
    stage.choose("Leave call", cx);
    let (_, args) = stage.command("calls.leave", cx);
    assert_eq!(args["generation"], 4);
    stage.sees("Join the call in voice", cx);
}

#[gpui::test]
fn a_call_goes_on_while_another_account_waits_for_its_password(cx: &mut TestAppContext) {
    let mut stage = Stage::beside(vec![kept(ELSEWHERE, "mira")], cx);
    stage.finds(None, cx);
    stage.join(None, cx);
    let refusal = Event::Unauthorized {
        socket: stage.others[0],
        reason: Some(SessionOver::PasswordChanged),
    };
    stage.happens(refusal, cx);
    let other = cx.update(|cx| id_of(&stage.people.read(cx).accounts().all()[1]).unwrap());
    let window = stage.window;
    let shown = window.update(cx, |shell, w, cx| shell.show_server_of(&other, w, cx));
    shown.unwrap();
    stage.sees("Remove from this computer", cx);
    let view = stage.view(cx).expect("the call goes on");
    assert_eq!(view.phase, Phase::Connected);
    let leaves = |frame: &Value| frame["name"] == "calls.leave";
    assert!(!stage.frames.iter().any(leaves));
}

#[gpui::test]
fn the_notice_about_a_transcript_counts_once_it_is_drawn(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.comes_to_front(cx);
    stage.join(Some("t1"), cx);
    stage.sees(words::TRANSCRIBED, cx);
    stage.sees("The others can’t hear you until", cx);
    stage.wait("being heard", cx, |stage, cx| {
        let view = stage.view(cx).unwrap();
        view.transcription
            .is_some_and(|about| about.notice == TranscriptNotice::Stood && !about.holds_sound)
    });
    stage.sees(words::TRANSCRIBED, cx);
    let page = stage.page(cx);
    assert!(!page.contains("The others can’t hear you until"));
    assert!(matches!(
        stage.view(cx).unwrap().transcriber,
        TranscriberState::Stopped(_)
    ));
}

#[gpui::test]
fn a_notice_behind_another_app_does_not_count(cx: &mut TestAppContext) {
    // A system draws the next frame by itself, and the notice counts only from that one on. In a test
    // each look at the page is such a frame.
    let notice = |stage: &Stage, cx: &mut TestAppContext| {
        stage.page(cx);
        let about = stage.view(cx)?.transcription?;
        Some(about.notice)
    };
    let mut stage = Stage::new(cx);
    stage.comes_to_front(cx);
    stage.join(Some("t1"), cx);
    stage.wait("the notice", cx, |stage, cx| {
        notice(stage, cx) == Some(TranscriptNotice::Showing)
    });
    // They go to another app at once. The window stays as it is, and goes on being drawn.
    VisualTestContext::from_window(stage.window.into(), cx).deactivate_window();
    stage.wait("the end of its time", cx, |stage, cx| {
        notice(stage, cx) == Some(TranscriptNotice::Missing)
    });
    let later = Instant::now() + Duration::from_secs(4);
    stage.wait("more than three seconds", cx, |stage, cx| {
        assert_eq!(notice(stage, cx), Some(TranscriptNotice::Missing));
        Instant::now() >= later
    });
    assert_eq!(notice(&stage, cx), Some(TranscriptNotice::Missing));
    // It begins anew.
    let back = Instant::now();
    stage.comes_to_front(cx);
    stage.wait("being heard", cx, |stage, cx| {
        notice(stage, cx) == Some(TranscriptNotice::Stood)
    });
    assert!(back.elapsed() >= Duration::from_secs(3));
}

#[gpui::test]
fn whoever_may_starts_a_transcript_and_hears_why_it_did_not(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let entered = stage.join(None, cx);
    assert!(!stage.page(cx).contains("Start a transcript"));
    let mut voice = fixtures::channel("voice", "voice", 0);
    let bits = |some: &[Permission]| {
        let all = some.iter().fold(0_u64, |all, one| all | (1 << *one as u64));
        json!(all.to_string())
    };
    voice["permissions"] = bits(&[Permission::ViewChannel, Permission::Connect]);
    let mut workspace = fixtures::workspace(&[], &[voice]);
    workspace["workspace"]["addons"] = json!(["transcription"]);
    workspace["access"]["me"]["permissions"] = bits(&[Permission::StartTranscription]);
    stage.snapshot("workspace", workspace, cx);
    stage.sees("Start a transcript", cx);
    stage.choose("Start a transcript", cx);
    let (op, args) = stage.command("transcripts.start", cx);
    assert_eq!(args, json!({"call": "c1"}));
    let error = Failure {
        code: Code::Conflict,
        message: "Download a speech model first.".into(),
        retry_after_ms: None,
    };
    stage.hear(Server::Failed { op, error }, cx);
    stage.sees("Download a speech model first.", cx);

    // It begins, and she may stop it.
    let mut running = entered;
    running["version"] = json!(3);
    running["transcript"] = json!("t1");
    stage.event(2, &running, cx);
    stage.sees(words::TRANSCRIBED, cx);
    stage.choose("Stop the transcript", cx);
    let (_, args) = stage.command("transcripts.stop", cx);
    assert_eq!(args, json!({"transcript": "t1"}));
}

#[gpui::test]
fn whoever_may_read_transcripts_finds_the_one_of_their_call(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(Some("t1"), cx);
    stage.sees(words::TRANSCRIBED, cx);
    // Everyone hears of it, and only some may read it.
    assert!(!stage.page(cx).contains("Open the transcript"));
    let mut voice = fixtures::channel("voice", "voice", 0);
    let bits = |some: &[Permission]| {
        let all = some.iter().fold(0_u64, |all, one| all | (1 << *one as u64));
        json!(all.to_string())
    };
    voice["permissions"] = bits(&[Permission::ViewChannel, Permission::Connect]);
    let mut workspace = fixtures::workspace(&[], &[voice]);
    workspace["workspace"]["addons"] = json!(["transcription"]);
    workspace["access"]["me"]["permissions"] = bits(&[Permission::ViewTranscripts]);
    stage.snapshot("workspace", workspace, cx);
    stage.sees("Open the transcript", cx);
    stage.choose("Leave call", cx);
    stage.sees("Your last call was transcribed.", cx);
    stage.choose("Open the transcript", cx);
    stage.wait("the transcript", cx, |this, _| {
        let own = |frame: &Value| frame["stream"] == "transcript:t1";
        this.frames.iter().any(own)
    });
}

/// Mira may bring guests into the call of the voice channel.
fn guests_are_welcome(stage: &Stage, cx: &mut TestAppContext) {
    let mut voice = fixtures::channel("voice", "voice", 0);
    let bits = |some: &[Permission]| {
        let all = some.iter().fold(0_u64, |all, one| all | (1 << *one as u64));
        json!(all.to_string())
    };
    voice["permissions"] = bits(&[Permission::ViewChannel, Permission::Connect]);
    let mut workspace = fixtures::workspace(&[], &[voice]);
    workspace["workspace"]["addons"] = json!(["guestCalls"]);
    workspace["access"]["me"]["permissions"] = bits(&[Permission::CreateGuestLinks]);
    stage.snapshot("workspace", workspace, cx);
    let none = json!({"meetings": [], "own": [], "waiting": []});
    stage.snapshot("meetings", none, cx);
}

/// Who waits at the call, and who was let in.
fn lobby(stage: &Stage, seq: i64, pending: &[&str], admitted: &[&str], cx: &mut TestAppContext) {
    let guests = |names: &[&str]| -> Value {
        let guest = |name: &&str| {
            json!({"guest": name.to_lowercase(), "name": name, "affiliation": null,
                "linkBy": "mira", "requestedAt": 0, "expiresAt": 9_000_000_000_000_i64})
        };
        names.iter().map(guest).collect()
    };
    let lobby = json!({"pending": guests(pending), "admitted": guests(admitted)});
    let frame = Server::Event {
        stream: "meetings".into(),
        seq,
        kind: "lobby".into(),
        data: Some(json!({"call": "c1", "lobby": lobby})),
    };
    stage.hear(frame, cx);
}

#[gpui::test]
fn guests_of_a_channel_are_let_in_and_put_out_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    guests_are_welcome(&stage, cx);
    lobby(&stage, 2, &["Ada", "Ben"], &[], cx);
    stage.sees("2 guests are waiting to be let in.", cx);
    stage.choose("Show guests", cx);
    stage.sees("Let in Ada", cx);
    stage.sees("Link made by: You", cx);
    // The panel says it now, so the notice above the stage is gone.
    assert!(!stage.page(cx).contains("Show guests"));
    stage.choose("Let in Ada", cx);
    let (_, args) = stage.command("guests.admit", cx);
    assert_eq!(args, json!({"guest": "ada"}));
    stage.choose("Turn away Ben", cx);
    let (_, args) = stage.command("guests.deny", cx);
    assert_eq!(args, json!({"guest": "ben"}));
    lobby(&stage, 3, &[], &["Ada"], cx);
    stage.sees("Guests in the call", cx);
    stage.choose("Remove Ada", cx);
    let (_, args) = stage.command("guests.remove", cx);
    assert_eq!(args, json!({"guest": "ada"}));
    stage.choose("Make a link", cx);
    let (_, args) = stage.command("guests.create_link", cx);
    assert_eq!(args["channel"], "voice");
}

#[gpui::test]
fn a_link_for_one_guest_is_not_copied_for_the_next(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    guests_are_welcome(&stage, cx);
    // Somebody waits, so there is a way to the panel.
    lobby(&stage, 2, &["Ada"], &[], cx);
    stage.sees("Show guests", cx);
    stage.choose("Show guests", cx);
    stage.sees("Make a link", cx);
    stage.choose("Make a link", cx);
    let (op, args) = stage.command("guests.create_link", cx);
    let link = json!({
        "id": "l1", "createdBy": "mira", "createdAt": 0, "expiresAt": 9_000_000_000_000_i64,
        "maxUses": args["maxUses"], "uses": 0, "revoked": false, "paused": false, "label": null,
    });
    stage.hear(Server::Done { op, output: link }, cx);
    stage.sees("Copy the link", cx);
    // The next one is for more than a link can let in.
    let typed = "How many guests it lets in";
    stage.choose(typed, cx);
    stage.press("end", cx);
    for _ in 0..2 {
        stage.press("9", cx);
    }
    stage.choose("Make a link", cx);
    stage.sees("Enter a number from 1 to 25.", cx);
    let page = stage.page(cx);
    assert!(!page.contains("Copy the link") && !page.contains("The link works."));
}

#[gpui::test]
fn whoever_looks_at_something_else_hears_that_a_guest_waits(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    guests_are_welcome(&stage, cx);
    let server = cx.update(|cx| id_of(&stage.people.read(cx).accounts().all()[0]).unwrap());
    let link = format!("aulora://open/{server}/chat");
    cx.update(|cx| stage.desktop.follow(&link, cx));
    lobby(&stage, 2, &["Ada"], &[], cx);
    stage.sees("1 guest is waiting to be let in.", cx);
    stage.choose("Show the call, where guests are waiting", cx);
    stage.sees("Show guests", cx);
    lobby(&stage, 3, &[], &[], cx);
    stage.wait("quiet", cx, |stage, cx| {
        !stage.page(cx).contains("waiting to be let in")
    });
}

/// What the page of a meeting does when someone presses "Join", or when a door opens.
fn meet(stage: &Stage, cx: &mut TestAppContext) {
    let meeting = json!({
        "id": "m1", "title": "Trail plan", "description": "", "startsAt": 0,
        "durationMinutes": null, "leadMinutes": 0, "opensAt": 0, "endsAt": 1, "channel": null,
        "inviteOnly": true, "people": [], "roles": [], "createdBy": "theo", "status": "open",
        "locked": false, "call": null, "invited": true, "hosts": false, "early": false,
        "copied": false,
    });
    let meeting: Meeting = serde_json::from_value(meeting).unwrap();
    cx.update(|cx| {
        let server = id_of(&stage.people.read(cx).accounts().all()[0]).unwrap();
        cx.update_global::<aulora_ui_connections::Join, _>(|join, cx| {
            (join.0)(&server, &meeting, cx);
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn someone_joins_a_meeting_and_agrees_to_what_it_takes(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    meet(&stage, cx);
    let (op, args) = stage.command("meetings.join", cx);
    assert_eq!(args["meeting"], "m1");
    let output = json!({"type": "inUse", "claim": {"call": "c1", "seen": 7}, "count": 2,
        "people": ["theo"]});
    stage.hear(Server::Done { op, output }, cx);
    stage.sees("2 people who aren’t invited", cx);
    stage.choose("Start the meeting", cx);
    let (_, args) = stage.command("meetings.join", cx);
    assert_eq!(args["claim"], json!({"call": "c1", "seen": 7}));
}

#[gpui::test]
fn a_door_that_opens_takes_nobody_out_of_their_call(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    meet(&stage, cx);
    stage.sees("Trail plan: you can join now.", cx);
    stage.choose("Stay here", cx);
    assert!(!stage.page(cx).contains("Trail plan: you can join now."));
    meet(&stage, cx);
    // On the same server, the seat goes over once the meeting has let her in.
    stage.choose("Leave and join", cx);
    let (_, args) = stage.command("meetings.join", cx);
    assert_eq!(args["meeting"], "m1");
}

#[gpui::test]
fn without_the_page_the_window_says_why_nobody_hears_them(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = cx.update(|cx| id_of(&stage.people.read(cx).accounts().all()[0]).unwrap());
    let link = format!("aulora://open/{server}/chat");
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("Join", cx);
    // They look at something else before the server has answered.
    cx.update(|cx| stage.desktop.follow(&link, cx));
    stage.let_in(Some("t1"), cx);
    stage.sees("nobody hears you before", cx);
    let about = stage.view(cx).unwrap().transcription.unwrap();
    assert_eq!(about.notice, TranscriptNotice::Missing);
    stage.choose("Show the call", cx);
    stage.sees(words::TRANSCRIBED, cx);
    stage.wait("the notice", cx, |stage, cx| {
        let about = stage.view(cx).unwrap().transcription.unwrap();
        about.notice != TranscriptNotice::Missing
    });
    assert!(!stage.page(cx).contains("nobody hears you before"));
}

#[gpui::test]
fn a_ringing_call_takes_no_focus_and_goes_when_it_is_declined(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let before = stage.focused(cx);
    let mut ringing = call(1, &[("theo", 1)]);
    ringing["id"] = json!("c2");
    ringing["channel"] = json!("both");
    ringing["status"] = json!("ringing");
    ringing["ringing"] = json!(["mira"]);
    stage.event(2, &ringing, cx);
    stage.sees("Theo Park is calling.", cx);
    assert_eq!(stage.focused(cx), before);
    stage.choose("Decline", cx);
    let (_, args) = stage.command("calls.decline", cx);
    assert_eq!(args, json!({"call": "c2"}));
    stage.wait("silence", cx, |stage, cx| {
        !stage.page(cx).contains("Theo Park is calling.")
    });
    // The button has gone, and the keyboard is back on the page.
    stage.choose("Join the call in voice", cx);
}

/// Theo calls Mira, in no channel that anybody has to see.
fn theirs() -> Value {
    let mut ringing = call(1, &[("theo", 1)]);
    ringing["id"] = json!("c2");
    ringing["channel"] = Value::Null;
    ringing["status"] = json!("ringing");
    ringing["ringing"] = json!(["mira"]);
    ringing
}

/// The app and the notices each have a ringtone.
#[gpui::test]
fn only_one_of_the_two_rings(cx: &mut TestAppContext) {
    // Another test can have rung in this thread.
    crate::notices::PLAYED.take();
    let mut stage = Stage::new(cx);
    let give = |stage: &Stage, speakers: Option<Speakers>, cx: &mut TestAppContext| {
        cx.update(|cx| {
            stage.calling.update(cx, |calling, cx| {
                calling.speakers = speakers;
                calling.ring(cx);
            });
        });
        cx.run_until_parked();
    };
    let own = |stage: &Stage, cx: &mut TestAppContext| {
        let ringing = |cx: &mut App| Some(stage.calling.read(cx).ringing.as_ref()?.0);
        cx.update(ringing)
    };
    let notices = || {
        let is_ring = |(cue, _): &&(Cue, u8)| *cue == Cue::Ring;
        crate::notices::PLAYED.with_borrow(|all| all.iter().filter(is_ring).count())
    };
    let later = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(4));
        cx.run_until_parked();
    };
    let alerts = cx.update(|_| stage.desktop.alerts().unwrap());
    give(&stage, Some(Arc::new(ToneAudio::new(440.))), cx);
    stage.event(2, &theirs(), cx);
    stage.knows_wishes("the ringtone", cx, |stage, cx| own(stage, cx).is_some());
    assert_eq!(own(&stage, cx), Some(70));
    later(cx);
    assert_eq!(notices(), 0, "the window rings");
    // Somebody finds it too loud, while it rings.
    alerts.update(cx, |alerts, cx| {
        alerts.set(|all| all.sounds.volume = 40, cx);
    });
    cx.run_until_parked();
    assert_eq!(own(&stage, cx), Some(40));

    // Now this computer can't play it any more. The notice goes on at once.
    give(&stage, None, cx);
    assert_eq!((own(&stage, cx), notices()), (None, 1));
    later(cx);
    assert!(notices() > 1);
    // And back.
    give(&stage, Some(Arc::new(ToneAudio::new(440.))), cx);
    let before = notices();
    later(cx);
    assert_eq!((own(&stage, cx), notices()), (Some(40), before));

    // Nobody may hear it at all.
    alerts.update(cx, |alerts, cx| {
        alerts.set(|all| all.sounds.ring = false, cx);
    });
    cx.run_until_parked();
    later(cx);
    assert_eq!((own(&stage, cx), notices()), (None, before));
    assert!(stage.page(cx).contains("Theo Park is calling."));
}

#[gpui::test]
fn the_ringtone_ends_when_another_device_answers(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    cx.update(|cx| {
        let speakers = Arc::new(ToneAudio::new(440.));
        stage
            .calling
            .update(cx, |calling, _| calling.speakers = Some(speakers));
    });
    stage.event(2, &theirs(), cx);
    let rings = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.calling.read(cx).ringing.is_some())
    };
    stage.sees("Theo Park is calling.", cx);
    assert!(!rings(&stage, cx), "nobody knows yet whether it may");
    stage.knows_wishes("the ringtone", cx, rings);
    assert!(cx.update(|cx| stage.calling.read(cx).rings_itself(cx)));

    // She answers on her phone.
    let mut answered = call(2, &[("theo", 1), ("mira", 1)]);
    answered["id"] = json!("c2");
    answered["channel"] = Value::Null;
    answered["participants"][1]["client"] = json!("her-phone");
    stage.event(3, &answered, cx);
    assert!(!rings(&stage, cx));
    assert!(!stage.page(cx).contains("Theo Park is calling."));
}

/// A computer without any sound.
struct NoSound;
impl AudioHost for NoSound {
    fn devices(&self) -> DeviceList {
        DeviceList::default()
    }
    fn open_input(&self, _: Option<&str>, _: InputSink) -> Result<OpenStream, DeviceError> {
        Err(DeviceError::Missing)
    }
    fn open_output(&self, _: Option<&str>, _: OutputSource) -> Result<OpenStream, DeviceError> {
        Err(DeviceError::Missing)
    }
}

#[gpui::test]
fn a_notice_has_to_ring_where_the_app_cannot(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let itself = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.calling.read(cx).rings_itself(cx))
    };
    let give = |stage: &Stage, speakers: Option<Speakers>, cx: &mut TestAppContext| {
        cx.update(|cx| {
            stage
                .calling
                .update(cx, |calling, _| calling.speakers = speakers);
        });
    };
    // A build without the library for calls.
    give(&stage, None, cx);
    assert!(!itself(&stage, cx));
    // One that finds out only when it tries.
    give(&stage, Some(Arc::new(NoSound)), cx);
    assert!(itself(&stage, cx));
    stage.event(2, &theirs(), cx);
    stage.knows_wishes("the notice's turn", cx, move |stage, cx| {
        // It looks again every second.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        !itself(stage, cx)
    });
    assert!(cx.update(|cx| stage.calling.read(cx).ringing.is_none()));
    assert!(stage.page(cx).contains("Theo Park is calling."));
}

#[gpui::test]
fn someone_sees_themselves_before_the_call(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("Camera", cx);
    stage.sees(PREVIEW, cx);
    let own = |stage: &Stage, cx: &mut TestAppContext| {
        // The size of the picture is known once it is drawn.
        stage.page(cx);
        cx.executor().advance_clock(pictures::PAUSE);
        cx.update(|cx| {
            let pictures = stage.calling.read(cx).pictures.read(cx);
            pictures.get(&TileKey::OwnCamera).is_some()
        })
    };
    stage.wait("the camera", cx, own);
    stage.choose("Back", cx);
    stage.wait("the camera's end", cx, move |stage, cx| !own(stage, cx));
}

const PREVIEW: &str = "Your camera, which nobody else sees yet";
const GOES_ON: &str = "Your camera goes on when you join.";

/// They look at themselves, and choose a camera that another program has.
#[gpui::test]
fn a_camera_that_cannot_be_opened_is_not_called_on(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("Camera", cx);
    stage.sees(PREVIEW, cx);
    let other = |stage: &Stage, id: Option<&str>, cx: &mut TestAppContext| {
        let id = id.map(str::to_owned);
        cx.update(|cx| {
            stage.calling.update(cx, |calling, cx| {
                calling.set(|all| all.camera_device_id = id, cx);
            });
        });
    };
    other(&stage, Some("taken"), cx);
    stage.wait("the end of the picture", cx, |stage, cx| {
        !stage.page(cx).contains(PREVIEW)
    });
    let problems = stage.view(cx).unwrap().problems;
    assert!(
        matches!(&problems[..], [Problem::Camera(_)]),
        "{problems:?}"
    );
    assert!(!stage.page(cx).contains(GOES_ON));
    // The first one works, and says so again.
    other(&stage, None, cx);
    stage.choose("Camera", cx);
    stage.sees(PREVIEW, cx);
    other(&stage, Some("taken"), cx);
    stage.wait("the end of the picture", cx, |stage, cx| {
        !stage.page(cx).contains(PREVIEW)
    });
    stage.choose("Join", cx);
    stage.let_in(None, cx);
    stage.choose("Mute", cx);
    stage.wait("muting", cx, |stage, cx| {
        stage.view(cx).unwrap().media.muted
    });
    assert!(!stage.view(cx).unwrap().media.camera);
}

/// Others may see the room of whoever said so, until they choose something to be behind them.
#[gpui::test]
fn a_new_background_takes_back_that_the_room_may_be_seen(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            calling.set(|all| all.background_effect = BackgroundEffect::Blur, cx);
        });
    });
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    // The engine of these tests can't cover anything.
    stage.choose("Camera", cx);
    stage.sees("everyone would see your room", cx);
    stage.choose("Turn on the camera anyway", cx);
    stage.sees(PREVIEW, cx);
    assert!(stage.page(cx).contains("so others can see your room"));
    stage.choose("Sand", cx);
    stage.sees("everyone would see your room", cx);
    let page = stage.page(cx);
    assert!(!page.contains(PREVIEW) && !page.contains(GOES_ON), "{page}");
    assert!(!settings(&stage, cx).background_shown);
}

/// Says for every call from now on whether the camera goes on when Mira joins.
fn joins_seen(stage: &Stage, on: bool, cx: &mut TestAppContext) {
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            calling.set(|all| all.join_with_camera = on, cx);
        });
    });
}

/// Whether others see Mira once she has joined. `set` is what she has chosen for every call, and
/// `turns_off` says otherwise on the page before this one.
fn is_seen(set: bool, turns_off: bool, cx: &mut TestAppContext) -> bool {
    let mut stage = Stage::new(cx);
    assert!(!settings(&stage, cx).join_with_camera, "off at first");
    joins_seen(&stage, set, cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.sees("Call in voice", cx);
    assert_eq!(stage.page(cx).contains(GOES_ON), set);
    // The page opens no camera by itself, whatever is set.
    assert!(!stage.page(cx).contains(PREVIEW));
    if turns_off {
        stage.choose("Camera", cx);
        assert!(!stage.page(cx).contains(GOES_ON));
    }
    stage.choose("Join", cx);
    stage.let_in(None, cx);
    // The engine has done everything from before once it has done this.
    stage.choose("Mute", cx);
    stage.wait("muting", cx, |stage, cx| {
        stage.view(cx).unwrap().media.muted
    });
    stage.view(cx).unwrap().media.camera
}

#[gpui::test]
fn nobody_is_seen_who_did_not_choose_it(cx: &mut TestAppContext) {
    assert!(!is_seen(false, false, cx));
}

#[gpui::test]
fn whoever_wants_it_joins_with_their_camera_on(cx: &mut TestAppContext) {
    assert!(is_seen(true, false, cx));
}

#[gpui::test]
fn what_somebody_says_on_the_page_counts_for_that_call(cx: &mut TestAppContext) {
    assert!(!is_seen(true, true, cx));
}

#[gpui::test]
fn a_background_can_be_chosen_beside_ones_own_picture(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    joins_seen(&stage, true, cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    assert!(!stage.page(cx).contains("My room, as it is"));
    stage.choose("Show me my picture", cx);
    stage.sees(PREVIEW, cx);
    stage.choose("Sand", cx);
    assert_eq!(settings(&stage, cx).background_image, "sand");
    // It is there once, also with everything else open.
    stage.choose("More about sound and camera", cx);
    stage.sees("Camera quality", cx);
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let nodes = page["nodes"].as_object().unwrap().values();
    let named = nodes.filter(|node| node["aria"]["label"] == "Sand");
    assert_eq!(named.count(), 1);
}

#[gpui::test]
fn whoever_shows_their_room_hears_once_that_it_can_be_covered(cx: &mut TestAppContext) {
    const OFFER: &str = "you can put something behind you";
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    assert!(!stage.page(cx).contains(OFFER));
    stage.choose("Camera", cx);
    stage.sees(OFFER, cx);
    stage.choose("Dismiss", cx);
    assert!(!stage.page(cx).contains(OFFER));
    assert!(settings(&stage, cx).background_offered);
    for on in [false, true] {
        stage.choose("Camera", cx);
        stage.wait("the camera", cx, move |stage, cx| {
            stage.view(cx).unwrap().media.camera == on
        });
    }
    assert!(!stage.page(cx).contains(OFFER));
}

/// On a slow computer the next picture is there before the last one is drawn, again and again.
#[gpui::test]
fn pictures_that_never_stop_coming_leave_the_window_its_turn(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let taken = Rc::new(Cell::new(0));
    let (news, _next) = cx.update(|cx| {
        let pictures = stage.calling.read(cx).pictures.clone();
        let news = pictures.read(cx).news.clone();
        let (count, more) = (taken.clone(), news.clone());
        let next = cx.observe(&pictures, move |_, _| {
            count.set(count.get() + 1);
            assert!(count.get() < 100, "nothing else gets a turn");
            more.came(&TileKey::OwnCamera);
        });
        (news, next)
    });
    news.came(&TileKey::OwnCamera);
    cx.run_until_parked();
    assert_eq!(taken.get(), 1);
    cx.executor().advance_clock(pictures::PAUSE);
    cx.run_until_parked();
    assert_eq!(taken.get(), 2, "the next one comes too");
}

#[gpui::test]
fn someone_says_how_they_sound_and_look(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let settings = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.calling.read(cx).settings(cx).clone())
    };
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("More about sound and camera", cx);
    stage.choose("Enhanced", cx);
    stage.choose("Echo cancellation", cx);
    stage.choose("More: Noise gate, now 8 percent", cx);
    stage.sees("Noise gate, now 10 percent", cx);
    stage.choose("360p", cx);
    let now = settings(&stage, cx);
    assert_eq!(now.suppression(), Suppression::Enhanced);
    assert!(!now.echo_cancellation && now.auto_gain_control);
    assert_eq!(now.noise_gate_threshold, 0.1);
    assert_eq!(now.video_resolution, CameraResolution::P360);
}

#[gpui::test]
fn someone_chooses_what_is_behind_them(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("More about sound and camera", cx);
    let now = |stage: &Stage, cx: &mut TestAppContext| {
        let all = settings(stage, cx);
        (all.background_effect, all.background_image)
    };
    stage.choose("My room, a little blurred", cx);
    assert_eq!(now(&stage, cx).0, BackgroundEffect::Blur);
    assert_eq!(settings(&stage, cx).background_blur, BlurStrength::Light);
    stage.choose("Sand", cx);
    assert_eq!(now(&stage, cx), (BackgroundEffect::Image, "sand".into()));
    // Their own one, which isn't on this computer.
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            calling.set(|all| all.background_image = "custom".into(), cx);
        });
    });
    stage.sees("so your room is blurred", cx);
    stage.choose("My room, as it is", cx);
    assert_eq!(now(&stage, cx).0, BackgroundEffect::None);
}

#[gpui::test]
fn someone_puts_their_own_picture_behind_them(cx: &mut TestAppContext) {
    let mut stage = Stage::starts(cx);
    let left = json!({"backgroundEffect": "blur"});
    stage.finds(Some(&choices(&left)), cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("More about sound and camera", cx);
    let kept = stage.folder.0.join("ours/calls-background.jpg");
    let chosen = stage.folder.0.join("lake.png");
    let pick = |stage: &Stage, cx: &mut TestAppContext| {
        stage.choose("Use a picture of mine…", cx);
        assert!(cx.did_prompt_for_paths());
        let chosen = stage.folder.0.join("lake.png");
        cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    };
    stage.sees("it stayed there", cx);
    fs::write(&chosen, "no picture").unwrap();
    pick(&stage, cx);
    stage.sees("This picture can’t be read", cx);
    assert!(!kept.exists());

    image::RgbImage::from_pixel(1_600, 900, image::Rgb([90, 120, 30]))
        .save(&chosen)
        .unwrap();
    pick(&stage, cx);
    stage.sees("My own picture", cx);
    assert!(!stage.page(cx).contains("it stayed there"));
    let now = settings(&stage, cx);
    assert_eq!(now.background_effect, BackgroundEffect::Image);
    assert_eq!(now.background_image, "custom");
    let drawn = image::open(&kept).unwrap();
    assert_eq!((drawn.width(), drawn.height()), (1_280, 720));
    // The next run has it too.
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            calling.cover.set(None);
            calling.load_cover(cx);
        });
    });
    stage.wait("the picture", cx, |stage, cx| {
        cx.update(|cx| stage.calling.read(cx).has_cover())
    });

    // Without it the room is blurred, and never shown.
    stage.choose("Forget my picture", cx);
    assert!(!kept.exists());
    assert_eq!(
        settings(&stage, cx).background_effect,
        BackgroundEffect::Blur
    );
}

#[gpui::test]
fn whoever_hid_their_room_is_asked_before_anybody_sees_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    cx.update(|cx| {
        let left = r#"{"format": "aulora-choices-handoff", "version": 1,
            "voice": {"backgroundEffect": "image", "joinWithCamera": true}}"#;
        let left = Settings::from_1x(left);
        stage
            .calling
            .update(cx, |calling, cx| calling.set(|all| *all = left, cx));
    });
    // Also when they only look at themselves.
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("Camera", cx);
    stage.sees("everyone would see your room", cx);
    stage.choose("Leave it off", cx);
    stage.choose("Join", cx);
    stage.let_in(None, cx);
    assert!(!stage.view(cx).unwrap().media.camera);
    stage.choose("Camera", cx);
    stage.sees("everyone would see your room", cx);
    assert!(!stage.view(cx).unwrap().media.camera);
    stage.choose("Turn on the camera anyway", cx);
    stage.wait("the camera", cx, |stage, cx| {
        stage.view(cx).unwrap().media.camera
    });
    let settings = cx.update(|cx| stage.calling.read(cx).settings(cx).clone());
    assert!(settings.background_shown);
    // For the day when effects arrive.
    assert_eq!(settings.background_effect, BackgroundEffect::Image);
}

fn settings(stage: &Stage, cx: &mut TestAppContext) -> Settings {
    cx.update(|cx| stage.calling.read(cx).settings(cx).clone())
}

/// What 1.9.2 leaves, with these choices for calls.
fn choices(voice: &Value) -> String {
    json!({"format": "aulora-choices-handoff", "version": 1, "theme": null, "voice": voice,
        "sounds": null})
    .to_string()
}

#[gpui::test]
fn the_choices_of_1x_go_on(cx: &mut TestAppContext) {
    let stage = Stage::starts(cx);
    let file = stage.folder.0.join("ours/calls.json");
    // Somebody can be quicker than the disk.
    assert_eq!(
        settings(&stage, cx).background_effect,
        BackgroundEffect::Blur
    );
    let left = json!({"backgroundEffect": "image", "joinMuted": true});
    stage.finds(Some(&choices(&left)), cx);
    let now = settings(&stage, cx);
    assert!(now.join_muted);
    assert_eq!(now.background_effect, BackgroundEffect::Image);
    assert_eq!(Settings::from_json(&fs::read_to_string(file).unwrap()), now);
    assert!(stage.folder.past().voice().is_none(), "that is over");
}

#[gpui::test]
fn without_choices_in_1x_all_is_as_usual(cx: &mut TestAppContext) {
    let stage = Stage::starts(cx);
    stage.finds(Some(&choices(&Value::Null)), cx);
    assert_eq!(settings(&stage, cx), Settings::default());
    assert!(!stage.folder.0.join("ours/calls.json").exists());
}

#[gpui::test]
fn a_damaged_file_of_1x_asks_before_the_camera_goes_on(cx: &mut TestAppContext) {
    let mut stage = Stage::starts(cx);
    stage.finds(Some("{"), cx);
    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.choose("Camera", cx);
    stage.sees("everyone would see your room", cx);
}

/// Whatever 1.x has left, these stay.
fn stays(stage: &Stage, own: &Settings, cx: &mut TestAppContext) {
    let left = json!({"backgroundEffect": "blur", "joinMuted": false});
    stage.finds(Some(&choices(&left)), cx);
    assert_eq!(settings(stage, cx), *own);
    assert!(stage.folder.past().voice().is_none());
}

fn muted() -> Settings {
    Settings {
        join_muted: true,
        ..Settings::default()
    }
}

#[gpui::test]
fn what_somebody_chose_in_an_earlier_run_counts_more_than_1x(cx: &mut TestAppContext) {
    let stage = Stage::starts(cx);
    let own = muted();
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            assert!(calling.keep(&own));
            calling.load(cx);
        });
    });
    stays(&stage, &own, cx);
}

#[gpui::test]
fn what_somebody_chose_before_1x_was_read_counts_more(cx: &mut TestAppContext) {
    let stage = Stage::starts(cx);
    let own = muted();
    cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, cx| calling.set(|all| *all = own.clone(), cx));
    });
    // It is written away from the interface.
    cx.run_until_parked();
    let file = stage.folder.0.join("ours/calls.json");
    assert_eq!(Settings::from_json(&fs::read_to_string(file).unwrap()), own);
    stays(&stage, &own, cx);
}

#[gpui::test]
fn choices_of_1x_that_could_not_be_saved_are_offered_again(cx: &mut TestAppContext) {
    let stage = Stage::starts(cx);
    // Nothing can be written below a file.
    let blocked = stage.folder.0.join("blocked");
    fs::write(&blocked, "").unwrap();
    let file = blocked.join("calls.json");
    cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, _| calling.file = Some(file));
    });
    let left = json!({"backgroundEffect": "blur", "joinMuted": true});
    stage.finds(Some(&choices(&left)), cx);
    // They count in this run.
    let now = settings(&stage, cx);
    assert!(now.join_muted);
    assert_eq!(now.background_effect, BackgroundEffect::Blur);
    assert!(stage.folder.past().voice().is_some());
}

#[gpui::test]
fn someone_chooses_what_to_share(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let screens = ColourScreen {
        bgr: [255, 0, 0],
        hz: 880.,
        muted_system: Broken::default(),
    };
    cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, _| calling.screens = Some(Arc::new(screens)));
    });
    stage.join(None, cx);
    stage.choose("Share screen", cx);
    stage.sees("Share Synthetic screen", cx);
    stage.choose("Sharp text", cx);
    let settings = cx.update(|cx| stage.calling.read(cx).settings(cx).clone());
    let sharp = (ShareResolution::P1440, 15);
    let chosen = (settings.stream_resolution, settings.stream_frame_rate);
    assert_eq!(chosen, sharp);
    stage.choose("Share Synthetic screen", cx);
    stage.wait("the share", cx, |stage, cx| {
        stage.view(cx).unwrap().media.sharing
    });
    assert!(!stage.page(cx).contains("Share Synthetic screen"));
    stage.choose("Share screen", cx);
    stage.wait("its end", cx, |stage, cx| {
        !stage.view(cx).unwrap().media.sharing
    });
}

/// A system with a picker of its own, as on Wayland. It asks for as long as `chosen` isn't set.
struct Portal {
    screen: ColourScreen,
    chosen: Arc<AtomicBool>,
    asked: Arc<AtomicU32>,
    sounds: Arc<AtomicU32>,
}

impl ShareHost for Portal {
    fn permission(&self, _: bool) -> share::Permission {
        share::Permission::AskedEachTime
    }
    fn open_settings(&self) -> Result<(), ShareError> {
        Ok(())
    }
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![ShareSource {
            id: SourceId::SystemPicker,
            kind: SourceKind::Screen,
            name: "Choose a screen or window…".into(),
            preview: None,
        }])
    }
    fn asks_while_starting(&self) -> bool {
        true
    }
    fn start(
        &self,
        source: SourceId,
        profile: ShareProfile,
        mut sink: ShareSink,
    ) -> Result<Capture, ShareError> {
        assert_eq!(source, SourceId::SystemPicker);
        self.asked.fetch_add(1, Ordering::SeqCst);
        let chosen = Arc::clone(&self.chosen);
        let only = Box::new(move |event: ShareEvent<'_>| {
            if chosen.load(Ordering::SeqCst) {
                sink(event);
            }
        });
        self.screen.start(SourceId::Screen(1), profile, only)
    }
    fn system_audio(&self) -> SystemAudio {
        SystemAudio::WithCall
    }
    fn start_audio(&self, sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        self.sounds.fetch_add(1, Ordering::SeqCst);
        self.screen.start_audio(sink)
    }
}

#[gpui::test]
fn the_sound_is_chosen_before_the_system_asks_what_to_share(cx: &mut TestAppContext) {
    let (chosen, asked, sounds) = (Arc::default(), Arc::default(), Arc::default());
    let portal = Arc::new(Portal {
        screen: ColourScreen {
            bgr: [255, 0, 0],
            hz: 880.,
            muted_system: Broken::default(),
        },
        chosen: Arc::clone(&chosen),
        asked: Arc::clone(&asked),
        sounds: Arc::clone(&sounds),
    });
    let own = Arc::clone(&portal);
    let mut stage = Stage::with(
        move |others| {
            Box::new(move |control| Hosts {
                share: Arc::clone(&own) as Arc<dyn ShareHost>,
                ..others(control)
            })
        },
        cx,
    );
    cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, _| calling.screens = Some(portal));
    });
    stage.join(None, cx);
    stage.choose("Share screen", cx);
    stage.sees("The others may hear themselves faintly", cx);
    assert!(stage.page(cx).contains("Share the computer’s sound"));
    assert_eq!(asked.load(Ordering::SeqCst), 0, "before they could choose");
    stage.choose("Share the computer’s sound", cx);
    assert!(!settings(&stage, cx).stream_audio);
    stage.choose("Continue", cx);
    stage.wait("the question of the system", cx, |_, _| {
        asked.load(Ordering::SeqCst) == 1
    });
    assert!(!stage.view(cx).unwrap().media.sharing);

    chosen.store(true, Ordering::SeqCst);
    stage.wait("the share", cx, |stage, cx| {
        stage.view(cx).unwrap().media.sharing
    });
    cx.run_until_parked();
    assert_eq!(sounds.load(Ordering::SeqCst), 0, "they said no to that");
}

#[gpui::test]
fn the_window_on_top_goes_with_the_call_and_never_ends_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    let above =
        |stage: &Stage, cx: &mut TestAppContext| cx.update(|cx| stage.calling.read(cx).above);
    stage.choose("Keep on top", cx);
    stage.wait("the window", cx, move |stage, cx| {
        above(stage, cx).is_some()
    });
    let window = above(&stage, cx).unwrap();
    window.update(cx, |_, w, _| w.remove_window()).unwrap();
    stage.wait("its end", cx, move |stage, cx| above(stage, cx).is_none());
    assert!(cx.update(|cx| stage.calling.read(cx).is_busy()));
    stage.choose("Keep on top", cx);
    stage.wait("another", cx, move |stage, cx| above(stage, cx).is_some());
    let window = above(&stage, cx).unwrap();
    stage.choose("Leave call", cx);
    stage.command("calls.leave", cx);
    stage.wait("its end too", cx, move |_, cx| {
        window.update(cx, |_, _, _| ()).is_err()
    });
}

#[gpui::test]
fn a_workspace_can_turn_the_pictures_on_top_off(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut entered = stage.join(None, cx);
    stage.choose("Keep on top", cx);
    stage.wait("the window", cx, |stage, cx| {
        cx.update(|cx| stage.calling.read(cx).above.is_some())
    });
    let asks = |stage: &Stage, cx: &mut TestAppContext| {
        let window = cx.update(|cx| stage.calling.read(cx).above).unwrap();
        let asked = window.update(cx, |above, _, _| above.asked.is_some());
        asked.unwrap()
    };
    entered["version"] = json!(3);
    entered["participants"][0]["media"]["camera"] = json!(true);
    stage.event(2, &entered, cx);
    stage.wait("Theo’s camera", cx, asks);
    let voice = fixtures::channel("voice", "voice", 0);
    let mut workspace = fixtures::workspace(&[], &[voice]);
    workspace["workspace"]["pipVideoEnabled"] = json!(false);
    stage.snapshot("workspace", workspace.clone(), cx);
    stage.wait("no picture", cx, move |stage, cx| !asks(stage, cx));
    // The window stays, with their name.
    assert!(cx.update(|cx| stage.calling.read(cx).above.is_some()));
    workspace["workspace"]["pipVideoEnabled"] = json!(true);
    stage.snapshot("workspace", workspace, cx);
    stage.wait("the picture again", cx, asks);
}

#[gpui::test]
fn the_app_leaves_the_call_before_it_ends(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let left = cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, cx| calling.leave_for_good(cx))
    });
    assert!(left.is_none(), "there is nothing to leave");
    stage.join(None, cx);
    let left = cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, cx| calling.leave_for_good(cx))
    });
    assert!(left.is_some());
    stage.command("calls.leave", cx);
    stage.wait("the end", cx, |stage, cx| {
        !cx.update(|cx| stage.calling.read(cx).is_busy())
    });
}

#[gpui::test]
fn no_update_restarts_the_app_during_a_call(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    // Closing the window leaves the app running.
    let tray = aulora_ui_gpui::settings::System {
        tray: true,
        ..Default::default()
    };
    cx.update(|cx| aulora_ui_gpui::settings::Settings::set_system(tray, cx));
    let updating = cx.update(|cx| crate::update::tests::offered(&stage.desktop, cx));
    let phase = |cx: &mut TestAppContext| updating.read_with(cx, |it, _| it.phase());
    let refused = |stage: &Stage, cx: &mut TestAppContext| {
        assert!(cx.update(|cx| stage.calling.read(cx).is_busy()));
        cx.update(|cx| stage.desktop.request_restart(cx));
        settle(&stage.people, cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(phase(cx), Update::Ready);
    };

    stage.sees("Join the call in voice", cx);
    stage.choose("Join the call in voice", cx);
    stage.sees("Call in voice", cx);
    stage.choose("Join", cx);
    stage.wait("the way in", cx, |stage, cx| {
        cx.update(|cx| stage.calling.read(cx).is_busy())
    });
    // The server hasn't answered yet, so the menus know of no call.
    assert!(cx.update(|cx| stage.calling.read(cx).shown(cx).is_none()));
    refused(&stage, cx);

    stage.let_in(None, cx);
    refused(&stage, cx);

    stage.choose("Keep on top", cx);
    stage.wait("the window", cx, |stage, cx| {
        cx.update(|cx| stage.calling.read(cx).above.is_some())
    });
    let mut main = VisualTestContext::from_window(stage.window.into(), cx);
    assert!(main.simulate_close(), "the call goes on without it");
    let closed = stage.window.update(cx, |_, w, _| w.remove_window());
    closed.unwrap();
    cx.run_until_parked();
    assert!(windows(&stage.desktop, cx).is_empty());
    refused(&stage, cx);

    let left = cx.update(|cx| {
        stage
            .calling
            .update(cx, |calling, cx| calling.leave_for_good(cx))
    });
    assert!(left.is_some());
    stage.command("calls.leave", cx);
    stage.wait("the end", cx, |stage, cx| {
        !cx.update(|cx| stage.calling.read(cx).is_busy())
    });
    cx.update(|cx| stage.desktop.request_restart(cx));
    stage.wait("the new version", cx, |_, cx| {
        phase(cx) == Update::Installing
    });
}

#[gpui::test]
fn a_build_without_an_engine_says_so(cx: &mut TestAppContext) {
    let (desktop, _events) = start(cx);
    cx.executor().allow_parking();
    let people = cx.update(|cx| People::played_with(None, cx));
    cx.update(|cx| desktop.connect(people.clone(), cx));
    let saved = Saved {
        accounts: vec![kept(HOME, "mira")],
        visit: None,
    };
    cx.update(|cx| {
        people.update(cx, |people, cx| {
            people.hear_of(Event::Recalled(Ok(saved)), cx);
        });
    });
    cx.run_until_parked();
    let calling = desktop.calling();
    let number = cx.update(|cx| people.read(cx).accounts().all()[0].number);
    let join = JoinTarget::Call("c1".into());
    let sent = cx.update(|cx| calling.update(cx, |calling, cx| calling.join(number, join, cx)));
    assert_eq!(sent, Err(Unsent::NoEngine));
    assert_eq!(cx.update(|cx| calling.read(cx).shown(cx)), None);
    // Nothing to mute, and nothing breaks.
    cx.update(|cx| {
        calling.update(cx, |calling, cx| calling.asked(CallRequest::Leave, cx));
    });
}

#[gpui::test]
fn whoever_was_put_out_can_be_let_back_in(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    // Mira may end calls, and so put people out of them.
    let mut voice = fixtures::channel("voice", "voice", 0);
    let rights = [
        Permission::ViewChannel,
        Permission::Connect,
        Permission::MuteMembers,
    ];
    let rights = rights
        .iter()
        .fold(0_u64, |all, one| all | (1 << *one as u64));
    voice["permissions"] = json!(rights.to_string());
    stage.snapshot("workspace", fixtures::workspace(&[], &[voice]), cx);
    stage.join(None, cx);
    stage.choose("People", cx);
    stage.sees("Remove Theo Park from the call", cx);
    stage.answer("calls.removed", &json!(["ana"]), cx);
    stage.answer(
        "people.by_id",
        &json!([fixtures::person("ana", "Ana Holm", None)]),
        cx,
    );
    stage.sees("Removed from the call", cx);
    stage.choose("Let Ana Holm back into the call", cx);
    let (_, args) = stage.command("calls.remove", cx);
    assert_eq!(args["user"], "ana");
    assert_eq!(args["removed"], false);
}

#[gpui::test]
fn whoever_has_a_poor_connection_reads_it_until_they_put_it_away(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.join(None, cx);
    // In one go, before the engine says how it really is.
    cx.update(|cx| {
        stage.calling.update(cx, |calling, cx| {
            let is = |calling: &mut Calling, camera: bool, stage: Reduction| {
                let (_, view) = calling.now.as_mut().unwrap();
                (view.media.camera, view.reduction) = (camera, stage);
                calling.reduced()
            };
            assert_eq!(is(calling, true, Reduction::Full), None);
            let words = is(calling, true, Reduction::Reduced).unwrap();
            assert!(words.contains("a smaller picture"), "{words}");
            calling.accept_reduction(cx);
            assert_eq!(calling.reduced(), None);
            // The next step is something new.
            let words = is(calling, false, Reduction::AudioOnly).unwrap();
            assert!(words.contains("was turned off"), "{words}");
            calling.accept_reduction(cx);
            calling.moved(cx);
            assert_eq!(calling.accepted, None, "nothing is reduced any more");
        });
    });
}
