//! A real engine and real accounts. The test plays the server and the media room, and
//! nothing here ever reaches a network.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    thread::sleep,
    time::{Duration, Instant},
};

use aulora_account::{
    Accounts, Chance, Do, Event, Kept, Lists, Now, Saved,
    fixtures::{self, id},
};
use aulora_api::{Code, Failure, Server, identity::Device};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_media::{
    audio::{AudioSink, Unprocessed, device::Broken},
    camera::NoEffects,
    control::{Grant, JoinTarget, Refusal, SeatIdentity, UserId, VideoCodec},
    engine::{CallView, Command, Hosts, Phase},
    quality::LinkSample,
    session::{LinkEvent, Notice, TranscriptNotice},
    synthetic::{ColourCamera, ColourScreen, ToneAudio},
    transcriber::TranscriberState,
    transport::{Connection, RemoteMedia, Source, TrackKey, Transport, TransportError},
    video::{CameraEncoding, Picture, ShareProfile, VideoSink},
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::*;

/// The grants that someone came into the room with.
#[derive(Clone, Default)]
struct Room(Arc<Mutex<Vec<Grant>>>);

struct Nothing;
impl AudioSink for Nothing {
    fn push(&self, _: &[i16]) {}
}
impl VideoSink for Nothing {
    fn push(&self, _: Picture<'_>) {}
}

impl Transport for Room {
    fn decodes(&self) -> Vec<VideoCodec> {
        vec![VideoCodec::Vp8, VideoCodec::Vp9]
    }
    fn connect(
        &self,
        grant: Grant,
        _: Arc<dyn RemoteMedia>,
        events: UnboundedSender<LinkEvent>,
    ) -> BoxFuture<'static, Result<Arc<dyn Connection>, TransportError>> {
        self.0.lock().unwrap().push(grant);
        Box::pin(async move { Ok(Arc::new(Seated(events)) as Arc<dyn Connection>) })
    }
}

/// Keeps the way for events open, as a connection does.
struct Seated(#[allow(dead_code)] UnboundedSender<LinkEvent>);

impl Connection for Seated {
    fn publish_microphone(
        &self,
        _: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn AudioSink>) })
    }
    fn publish_camera(
        &self,
        _: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn VideoSink>) })
    }
    fn publish_share(
        &self,
        _: ShareProfile,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn VideoSink>) })
    }
    fn publish_share_audio(&self) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn AudioSink>) })
    }
    fn unpublish(&self, _: Source) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn set_muted(&self, _: bool) {}
    fn set_deafened(&self, _: bool) {}
    fn admit(&self, _: HashSet<SeatIdentity>) {}
    fn show(&self, _: &TrackKey, _: Option<(u32, u32)>) {}
    fn stats(&self) -> BoxFuture<'_, LinkSample> {
        Box::pin(async { LinkSample::default() })
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

fn hosts(room: Room) -> MakeHosts {
    Box::new(move |control| Hosts {
        control,
        transport: Arc::new(room.clone()),
        audio: Arc::new(ToneAudio::new(440.0)),
        camera: Arc::new(ColourCamera::new([255, 0, 0])),
        share: Arc::new(ColourScreen {
            bgr: [255, 0, 0],
            hz: 880.0,
            muted_system: Broken::default(),
        }),
        effects: Arc::new(NoEffects),
        processor: Arc::new(|| Box::new(Unprocessed)),
        transcriber: None,
    })
}

/// No two are the same, as with real chance.
fn bytes() -> Option<[u8; 64]> {
    static LAST: Mutex<u64> = Mutex::new(0);
    let mut last = LAST.lock().unwrap();
    *last += 1;
    let mut all = [0; 64];
    all[..8].copy_from_slice(&last.to_le_bytes());
    Some(all)
}

fn now() -> Now {
    Now {
        ticks: 1_000,
        unix: 1_800_000_000_000,
    }
}

/// A call with these people in it. Mira's own row names the client that she is on.
fn call(version: i64, people: &[(&str, i64)]) -> Value {
    let rows = people.iter().map(|(user, generation)| {
        let own = *user == "mira";
        json!({
            "user": user, "generation": generation, "identity": format!("x{user}{generation}"),
            "guest": null, "joinedAt": 0, "silenced": false,
            "media": {"muted": false, "deafened": false, "camera": false, "sharing": false},
            "client": own.then_some("this-app"),
            "rights": own.then(|| json!({"speak": true, "camera": true, "share": true})),
        })
    });
    json!({
        "id": "c1", "channel": "voice", "kind": "voice", "status": "active",
        "initiator": "theo", "version": version, "room": 1, "startedAt": 0, "ringing": [],
        "sharer": null, "participants": rows.collect::<Vec<_>>(), "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null, "putOut": null,
        "codecs": ["vp8", "vp9", "h266"], "report": false, "serverNow": 1_000,
    })
}

/// Mira's app, signed in to two servers. The first has a call with Theo in it.
struct Stage {
    accounts: Accounts,
    calls: Calls,
    room: Room,
    /// By account, in order.
    sockets: Vec<u64>,
    /// What went to the servers, with its socket.
    frames: Vec<(u64, Value)>,
    /// Questions that wait for an answer: ticket and path.
    asked: Vec<(u64, String)>,
}

impl Stage {
    fn new() -> Self {
        let room = Room::default();
        let device = Device {
            name: "Test".into(),
            platform: "linux".into(),
        };
        let chance = Chance {
            unit: || 0.5,
            bytes,
        };
        let (accounts, _) = Accounts::new(device, chance);
        let mut this = Self {
            accounts,
            calls: Calls::new(id("this-app"), Some(hosts(room.clone())), || {}),
            room,
            sockets: vec![],
            frames: vec![],
            asked: vec![],
        };
        let kept = |host: &str| Kept {
            origin: Origin::parse(host).unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
        };
        let saved = Saved {
            accounts: vec![
                kept("https://one.example.org"),
                kept("https://two.example.org"),
            ],
            visit: None,
        };
        this.happens(Event::Recalled(Ok(saved)));
        let first = this.calls.follow_accounts(&mut this.accounts, now());
        this.carry_out(first);
        assert_eq!(this.sockets.len(), 2, "both connect");
        for socket in this.sockets.clone() {
            this.welcome(socket);
        }
        let theo = call(1, &[("theo", 1)]);
        this.snapshot(json!({"available": true, "calls": [theo]}));
        this
    }

    fn number(&self, at: usize) -> u64 {
        self.accounts.all()[at].number
    }

    fn carry_out(&mut self, orders: Vec<Do>) {
        for order in orders {
            match order {
                Do::Open { socket, .. } => self.sockets.push(socket),
                Do::Frame { socket, text } => {
                    let frame = serde_json::from_str(&text).unwrap();
                    self.frames.push((socket, frame));
                }
                Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
                _ => {}
            }
        }
    }

    fn happens(&mut self, event: Event) {
        let out = self.accounts.handle(event, now());
        self.carry_out(out);
        for told in self.accounts.told() {
            let out = self.calls.told(&told, &mut self.accounts, now());
            self.carry_out(out);
        }
    }

    fn hear(&mut self, socket: u64, frame: Server) {
        self.happens(Event::Received { socket, frame });
    }

    fn welcome(&mut self, socket: u64) {
        let frame = Server::Welcome {
            epoch: 1_800_000_000_000,
            user: id("mira"),
            session: id("s1"),
        };
        self.hear(socket, frame);
    }

    /// Of the first server's calls.
    fn snapshot(&mut self, data: Value) {
        let frame = Server::Snapshot {
            stream: "calls".into(),
            head: 1,
            data,
        };
        self.hear(self.sockets[0], frame);
    }

    fn event(&mut self, seq: i64, data: Value) {
        let frame = Server::Event {
            stream: "calls".into(),
            seq,
            kind: "call".into(),
            data: Some(data),
        };
        self.hear(self.sockets[0], frame);
    }

    /// Goes on until `find` has something. The engine has threads of its own.
    fn until<T>(&mut self, what: &str, mut find: impl FnMut(&mut Self) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            let out = self.calls.work(&mut self.accounts, now());
            self.carry_out(out);
            if let Some(found) = find(self) {
                return found;
            }
            sleep(Duration::from_millis(5));
        }
        panic!("{what} never came. The servers got {:?}", self.frames);
    }

    /// Waits for a command to the first server, and takes it: its ID and what it says.
    fn command(&mut self, name: &str) -> (String, Value) {
        let socket = self.sockets[0];
        self.until(name, |this| {
            let mut frames = this.frames.iter();
            let at = frames.position(|(to, frame)| {
                *to == socket && frame["type"] == "command" && frame["name"] == name
            })?;
            let (_, frame) = this.frames.remove(at);
            Some((frame["op"].as_str()?.to_owned(), frame["args"].clone()))
        })
    }

    fn done(&mut self, op: &str, output: Value) {
        let op = id(op);
        self.hear(self.sockets[0], Server::Done { op, output });
    }

    /// Waits for a question, and answers it.
    fn answer(&mut self, query: &str, answer: &Value) {
        let path = format!("/{query}");
        let ticket = self.until(query, |this| {
            let at = this.asked.iter().position(|(_, to)| to.ends_with(&path))?;
            Some(this.asked.remove(at).0)
        });
        let reply = Reply {
            status: 200,
            body: answer.to_string(),
        };
        self.happens(Event::Replied {
            ticket,
            reply: Some(reply),
            refused: None,
        });
    }

    fn join(&mut self, account: usize) -> Result<(), Unsent> {
        let command = Command::Join(JoinTarget::Call("c1".into()));
        let number = self.number(account);
        self.calls.send(number, command, &self.accounts)
    }

    fn see(&mut self, what: &str, wanted: impl Fn(&CallView) -> bool) -> CallView {
        self.until(what, |this| {
            let (_, view) = this.calls.view()?;
            wanted(&view).then_some(view)
        })
    }

    /// Mira is in the call, and connected.
    fn seated(&mut self) {
        self.join(0).unwrap();
        let (op, args) = self.command("calls.join");
        assert_eq!(args["call"], "c1");
        assert_eq!(args["client"], "this-app");
        assert_eq!(args["takeover"], false);
        assert_eq!(args["decodes"], json!(["vp8", "vp9"]));
        let entered = call(2, &[("theo", 1), ("mira", 4)]);
        self.done(
            &op,
            json!({"type": "joined", "call": entered, "generation": 4, "created": false}),
        );
        self.answer(
            "calls.grant",
            &json!({"type": "grant", "grant": {
                "url": "wss://calls.example.org", "token": "t", "generation": 4, "room": 1,
                "expiresAt": 9_000_000, "serverNow": 1_000,
                "rights": {"speak": true, "camera": true, "share": false},
            }}),
        );
        self.answer(
            "calls.relay",
            &json!({"urls": ["turn:relay.example.org"], "username": "u", "credential": "p",
                "ttlSeconds": 3_600, "expiresAt": 3_600}),
        );
        self.see("the call", |view| view.phase == Phase::Connected);
    }
}

#[test]
fn a_call_goes_through_the_account_from_joining_to_leaving() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    assert_eq!(stage.calls.of(number).unwrap().available(), Some(true));
    assert_eq!(stage.calls.of(number).unwrap().live().count(), 1);
    assert!(
        stage.calls.view().is_none(),
        "no engine before it is needed"
    );

    stage.seated();
    let grant = stage.room.0.lock().unwrap()[0].clone();
    assert_eq!(grant.url, "wss://calls.example.org");
    assert_eq!(grant.relays[0].urls, ["turn:relay.example.org"]);
    assert!(grant.rights.camera && !grant.rights.share);
    let view = stage.see("everyone", |view| view.participants.len() == 2);
    let codecs = view.call.unwrap().codecs;
    let known = [VideoCodec::Vp8, VideoCodec::Vp9];
    assert_eq!(codecs, known, "without the one that nobody knows");
    let (op, args) = stage.command("calls.set_media");
    assert_eq!(args["generation"], 4);
    stage.done(&op, json!("held"));

    let number = stage.number(0);
    stage
        .calls
        .send(number, Command::Leave, &stage.accounts)
        .unwrap();
    let (_, args) = stage.command("calls.leave");
    assert_eq!(
        (&args["call"], &args["generation"]),
        (&json!("c1"), &json!(4))
    );
    stage.until("the engine's end", |this| {
        this.calls.view().is_none().then_some(())
    });
}

#[test]
fn a_call_on_one_server_is_left_before_one_on_another() {
    let mut stage = Stage::new();
    stage.seated();
    let first = stage.number(0);
    assert_eq!(stage.join(1), Err(Unsent::Busy(first)));
    let (number, view) = stage.calls.view().unwrap();
    assert_eq!((number, view.phase), (first, Phase::Connected));
}

#[test]
fn the_engine_hears_what_the_stream_says() {
    let mut stage = Stage::new();
    stage.seated();
    let mut entered = call(3, &[("theo", 1), ("mira", 4), ("ana", 2)]);
    stage.event(2, json!({"id": "c1", "call": entered.clone()}));
    stage.see("Ana", |view| view.participants.len() == 3);

    // An older one changes nothing.
    entered["version"] = json!(2);
    entered["participants"] = json!([]);
    stage.event(3, json!({"id": "c1", "call": entered}));

    let mut out = call(4, &[("theo", 1), ("ana", 2)]);
    out["putOut"] = json!({"because": "meeting", "ask": ["theo"]});
    stage.event(4, json!({"id": "c1", "call": out}));
    let view = stage.see("the reason", |view| view.put_out.is_some());
    assert_eq!(view.notice, Some(Notice::Removed));
    assert_eq!(view.put_out.unwrap().ask, [UserId::from("theo")]);
}

#[test]
fn a_server_without_calls_says_why() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    let mut lists = Lists::new(id("mira"));
    let mut workspace = fixtures::workspace(&[], &[]);
    lists.snapshot("workspace", &workspace);
    let service = |stage: &Stage, lists: &Lists| stage.calls.of(number).unwrap().service(lists);
    assert_eq!(service(&stage, &lists), Service::On);

    stage.snapshot(json!({"available": false, "calls": []}));
    assert_eq!(service(&stage, &lists), Service::Off(Off::NotSetUp));
    workspace["workspace"]["voiceEnabled"] = json!(false);
    lists.snapshot("workspace", &workspace);
    assert_eq!(service(&stage, &lists), Service::Off(Off::SwitchedOff));
    let unknown = Lists::new(id("mira"));
    assert_eq!(service(&stage, &unknown), Service::Unknown);
}

#[test]
fn the_notice_about_a_transcript_says_what_becomes_of_the_own_voice() {
    let mut stage = Stage::new();
    stage.seated();
    let view = stage.calls.view().unwrap().1;
    assert_eq!(
        (words::own_voice(&view), words::unheard(&view)),
        (None, None)
    );

    let mut entered = call(3, &[("theo", 1), ("mira", 4)]);
    entered["transcript"] = json!("t1");
    stage.event(2, json!({"id": "c1", "call": entered}));
    let mut view = stage.see("the transcript", |view| view.transcription.is_some());
    let says = |view: &CallView, part: &str| words::own_voice(view).unwrap().contains(part);
    // This engine has no way to the transcriber, like the one on phones.
    assert!(says(&view, "on this device isn’t written down"));
    // It began while they were heard already.
    assert_eq!(words::unheard(&view), None);

    view.transcriber = TranscriberState::Off;
    assert!(says(&view, "in a moment"));
    let about = view.transcription.as_mut().unwrap();
    about.notice = TranscriptNotice::Stood;
    assert!(says(&view, "while your microphone is on"));
    view.transcriber = TranscriberState::KeptOut;
    assert!(says(&view, "You opted out"));
    view.transcription.as_mut().unwrap().holds_sound = true;
    assert!(words::unheard(&view).is_some());
}

#[test]
fn a_call_that_a_new_snapshot_leaves_out_is_over() {
    let mut stage = Stage::new();
    stage.seated();
    // It is in the stream's list, so its absence later means something.
    let entered = call(3, &[("theo", 1), ("mira", 4)]);
    stage.event(2, json!({"id": "c1", "call": entered}));
    stage.snapshot(json!({"available": false, "calls": []}));
    let view = stage.see("the end", |view| view.notice.is_some());
    assert_eq!(view.phase, Phase::Idle);
    let number = stage.number(0);
    let calls = stage.calls.of(number).unwrap();
    assert_eq!(calls.available(), Some(false));
    assert_eq!(calls.live().count(), 0);
}

#[test]
fn a_refusal_comes_back_as_the_engine_knows_it() {
    for (answer, refusal) in [
        (Ok(json!({"type": "full"})), Refusal::Full),
        (Ok(json!({"type": "off"})), Refusal::Unavailable),
        (Err(Code::Denied), Refusal::Forbidden),
        (Err(Code::NotFound), Refusal::Ended),
    ] {
        let mut stage = Stage::new();
        stage.join(0).unwrap();
        let (op, _) = stage.command("calls.join");
        match answer {
            Ok(output) => stage.done(&op, output),
            Err(code) => {
                let error = Failure {
                    code,
                    message: "No.".into(),
                    retry_after_ms: None,
                };
                let op = id(&op);
                stage.hear(stage.sockets[0], Server::Failed { op, error });
            }
        }
        let view = stage.see("the refusal", |view| view.refusal.is_some());
        assert_eq!(view.refusal, Some(refusal));
    }
}

#[test]
fn a_new_connection_asks_for_a_fresh_list() {
    let mut stage = Stage::new();
    stage.frames.clear();
    let socket = stage.sockets[0];
    stage.happens(Event::Closed {
        socket,
        refused: None,
    });
    // The pause before the next attempt is over.
    let timers = stage.accounts.network(true, now());
    stage.carry_out(timers);
    let next = *stage.sockets.last().unwrap();
    assert_ne!(next, socket, "it connects again");
    stage.sockets[0] = next;
    stage.welcome(next);
    let fresh = stage.frames.iter().any(|(to, frame)| {
        *to == next
            && frame["type"] == "subscribe"
            && frame["stream"] == "calls"
            && frame["cursor"].is_null()
    });
    assert!(fresh, "{:?}", stage.frames);
}

#[test]
fn calls_go_on_while_no_window_is_shown() {
    let mut stage = Stage::new();
    stage.frames.clear();
    let out = stage.accounts.shown(false, now());
    stage.carry_out(out);
    let rests =
        |(_, frame): &(u64, Value)| frame["type"] == "unsubscribe" && frame["stream"] == "calls";
    assert!(!stage.frames.iter().any(rests), "{:?}", stage.frames);
}

#[test]
fn without_an_engine_nothing_starts_and_calls_are_still_known() {
    let mut stage = Stage::new();
    stage.calls = Calls::new(id("this-app"), None, || {});
    let first = stage.calls.follow_accounts(&mut stage.accounts, now());
    stage.carry_out(first);
    assert_eq!(stage.join(0), Err(Unsent::NoEngine));
    let theo = call(1, &[("theo", 1)]);
    stage.snapshot(json!({"available": true, "calls": [theo]}));
    let number = stage.number(0);
    assert_eq!(stage.calls.of(number).unwrap().live().count(), 1);
}
