//! A real engine and real accounts. The test plays the server and the media room, and
//! nothing here ever reaches a network.

use std::{
    sync::Mutex,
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
    control::{JoinTarget, Refusal, UserId, VideoCodec},
    engine::{CallView, Command, Phase},
    session::{Notice, TranscriptNotice},
    settings::Settings,
    transcriber::TranscriberState,
};
use serde_json::{Value, json};

use crate::{
    fixtures::{Limit, Room, call, hosts},
    *,
};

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
    limit: Limit,
}

impl Stage {
    fn new() -> Self {
        let limit = Limit::new(Duration::from_secs(180));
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
            limit,
        };
        let kept = |host: &str| Kept {
            origin: Origin::parse(host).unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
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
        self.limit.waits_for(what);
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
    assert_eq!(
        (&args["generation"], &args["camera"]),
        (&json!(4), &json!(false))
    );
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

/// The engine reads what someone wants in a thread of its own. An app that looks before that
/// must not find a call that is over.
#[test]
fn whoever_asks_for_a_call_is_on_the_way_at_once() {
    let mut stage = Stage::new();
    let (first, joins) = (stage.number(0), JoinTarget::Call("c1".into()));
    // The engine is slow only sometimes.
    for _ in 0..20 {
        let sent = stage.calls.switch(first, joins.clone(), &stage.accounts);
        assert_eq!(sent, Ok(()));
        let (number, view) = stage.calls.view().unwrap();
        assert_eq!((number, view.phase), (first, Phase::Joining));
        assert_eq!(stage.join(1), Err(Unsent::Busy(first)));
        // Whoever changes their mind isn't on the way any more.
        let leaves = stage.calls.send(first, Command::Leave, &stage.accounts);
        assert_eq!(leaves, Ok(()));
        // The engine reads both later, and shows for a moment that somebody joins. Nobody may
        // see that: another call that rings would be silent, as if they were in this one.
        let is_in_none = |stage: &Stage| {
            let view = stage.calls.view();
            view.is_none_or(|(_, view)| view.phase == Phase::Idle && view.call.is_none())
        };
        let end = Instant::now() + Duration::from_millis(5);
        while Instant::now() < end {
            assert!(is_in_none(&stage));
        }
        let more = stage.calls.work(&mut stage.accounts, now());
        stage.carry_out(more);
        assert!(is_in_none(&stage));
    }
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
fn a_call_with_another_account_ends_before_the_next_one_begins() {
    let mut stage = Stage::new();
    let quiet = Settings {
        join_muted: true,
        ..Settings::default()
    };
    stage.calls.set_settings(quiet);
    stage.seated();
    let second = stage.number(1);
    let target = JoinTarget::Call("c9".into());
    let sent = stage.calls.switch(second, target, &stage.accounts);
    assert_eq!(sent, Ok(()));
    stage.command("calls.leave");
    let socket = stage.sockets[1];
    let args = stage.until("the other server", |this| {
        let joins = |(to, frame): &&(u64, Value)| *to == socket && frame["name"] == "calls.join";
        this.frames
            .iter()
            .find(joins)
            .map(|(_, frame)| frame["args"].clone())
    });
    assert_eq!(args["call"], "c9");
    assert_eq!(stage.calls.view().unwrap().0, second);
    assert!(stage.calls.settings().join_muted, "also for a new engine");
}

/// Theo calls Mira on the first server.
fn ringing(version: i64) -> Value {
    let mut call = call(version, &[("theo", 1)]);
    call["id"] = json!("c2");
    call["channel"] = json!("both");
    call["status"] = json!("ringing");
    call["ringing"] = json!(["mira"]);
    call
}

#[test]
fn a_call_rings_without_an_engine_until_someone_reacts_or_the_time_is_over() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    let ids = |stage: &Stage, ticks: u64| {
        let at = Now { ticks, ..now() };
        let all = stage.calls.ringing(&stage.accounts, at);
        let ids = all
            .iter()
            .map(|(to, call)| (*to, call.id.as_str().to_owned()));
        ids.collect::<Vec<_>>()
    };
    assert!(ids(&stage, 1_000).is_empty());
    stage.event(2, json!({"id": "c2", "call": ringing(1)}));
    let rings = [(number, "c2".to_owned())];
    assert_eq!(ids(&stage, 1_000), rings);
    assert!(stage.calls.view().is_none());
    // It began one second before the server said so.
    assert_eq!(ids(&stage, 59_999), rings);
    assert!(ids(&stage, 60_000).is_empty());

    let out = stage
        .calls
        .decline(number, &id("c2"), &mut stage.accounts, now());
    stage.carry_out(out);
    let (op, args) = stage.command("calls.decline");
    assert_eq!(args, json!({"call": "c2"}));
    assert!(ids(&stage, 1_000).is_empty(), "at once");
    assert_eq!(stage.calls.take_refused(number), None);
    let error = Failure {
        code: Code::Denied,
        message: String::new(),
        retry_after_ms: None,
    };
    let op = id(&op);
    stage.hear(stage.sockets[0], Server::Failed { op, error });
    let refused = stage.calls.take_refused(number).unwrap();
    assert_eq!(refused.code, Code::Denied);
    assert_eq!(stage.calls.take_refused(number), None, "said once");
    // Something else about it changes, and it stays quiet.
    stage.event(3, json!({"id": "c2", "call": ringing(2)}));
    assert!(ids(&stage, 1_000).is_empty());
}

#[test]
fn a_call_is_only_heard_as_the_person_wants_it() {
    let at = |ticks: u64| Now { ticks, ..now() };
    let status = |choice: &str| {
        json!({"choice": choice, "presence":
            {"user": "mira", "status": "online", "text": null, "version": 1}})
    };
    let wishes = |dnd: &str, muted: &[&str], next: Option<&str>| {
        let mute = json!({"level": null, "mute": {"type": "forever"}, "noBroadcasts": null});
        let channels = muted
            .iter()
            .map(|id| json!({"channel": id, "preference": mute}));
        json!({"workspace": {}, "dnd": dnd, "noReviews": false, "noConnections": false,
            "channels": channels.collect::<Vec<_>>(), "next": next})
    };
    for (choice, dnd, muted, loud) in [
        ("automatic", "everything", vec![], true),
        // As it is for whoever changed nothing.
        ("dnd", "broadcasts", vec![], true),
        ("dnd", "allButCalls", vec![], true),
        ("dnd", "everything", vec![], false),
        ("automatic", "broadcasts", vec!["both"], false),
        ("automatic", "broadcasts", vec!["elsewhere"], true),
    ] {
        let mut stage = Stage::new();
        let number = stage.number(0);
        // What was asked at the start stays without an answer.
        stage.asked.clear();
        stage.event(2, json!({"id": "c2", "call": ringing(1)}));
        let is_loud = |stage: &Stage, now: Now| stage.calls.is_loud(number, &id("c2"), now);
        assert!(!is_loud(&stage, at(1_000)), "nobody knows yet");
        // Without any answer it rings after a while.
        assert!(is_loud(&stage, at(4_000)));
        stage.answer("people.status", &status(choice));
        // The mute is on the second page.
        let first = wishes(dnd, &[], Some("a"));
        stage.answer("notifications.preferences", &first);
        assert!(!is_loud(&stage, at(1_000)));
        stage.answer("notifications.preferences", &wishes(dnd, &muted, None));
        assert_eq!(
            is_loud(&stage, at(1_000)),
            loud,
            "{choice}, {dnd}, {muted:?}"
        );
        // The call changes, and nobody is asked again.
        let asked = stage.asked.len();
        stage.event(3, json!({"id": "c2", "call": ringing(2)}));
        assert_eq!(stage.asked.len(), asked);
        assert_eq!(is_loud(&stage, at(1_000)), loud);
        // The next call comes while the server doesn't answer, and this app remembers.
        let mut next = ringing(1);
        next["id"] = json!("c3");
        stage.event(4, json!({"id": "c3", "call": next}));
        assert!(stage.asked.len() > asked);
        assert!(!stage.calls.is_loud(number, &id("c3"), at(1_000)));
        let is_loud = stage.calls.is_loud(number, &id("c3"), at(4_000));
        assert_eq!(is_loud, loud, "{choice}, {dnd}, {muted:?}");
    }
}

#[test]
fn a_meeting_asks_before_it_puts_anybody_out() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    let target = JoinTarget::Meeting {
        meeting: "m1".into(),
        call: None,
        claim: None,
    };
    let join = Command::Join(target);
    stage.calls.send(number, join, &stage.accounts).unwrap();
    let (op, args) = stage.command("meetings.join");
    assert_eq!(
        (&args["meeting"], &args["claim"]),
        (&json!("m1"), &json!(null))
    );
    assert_eq!(args["client"], "this-app");
    let in_use = json!({"type": "inUse", "claim": {"call": "c1", "seen": 7}, "count": 2,
        "people": ["theo"]});
    stage.done(&op, in_use);
    let view = stage.see("the question", |view| view.refusal.is_some());
    let Some(Refusal::InUse { again, count }) = view.refusal else {
        panic!("{:?}", view.refusal);
    };
    assert!(words::in_use(count).starts_with("2 people"));

    let join = Command::Join(again);
    stage.calls.send(number, join, &stage.accounts).unwrap();
    let (op, args) = stage.command("meetings.join");
    assert_eq!(args["claim"], json!({"call": "c1", "seen": 7}));
    let entered = call(2, &[("mira", 4)]);
    let entry = json!({"type": "joined", "call": entered, "generation": 4, "created": true});
    stage.done(&op, json!({"type": "entered", "entry": entry}));
    let view = stage.see("the call", |view| view.call.is_some());
    assert_eq!(view.refusal, None);
}

#[test]
fn a_closed_meeting_says_what_to_do() {
    for (answer, says) in [
        (json!({"type": "notOpen", "opensAt": 5}), "isn’t open yet"),
        (json!({"type": "mustAsk"}), "A host has to let you in"),
        (json!({"type": "occupied"}), "Another meeting"),
        (json!({"type": "ended"}), "has ended"),
    ] {
        let mut stage = Stage::new();
        let number = stage.number(0);
        let join = Command::Join(JoinTarget::Meeting {
            meeting: "m1".into(),
            call: None,
            claim: None,
        });
        stage.calls.send(number, join, &stage.accounts).unwrap();
        let (op, _) = stage.command("meetings.join");
        stage.done(&op, answer);
        let view = stage.see("the reason", |view| view.refusal.is_some());
        let words = words::refusal(&view.refusal.unwrap());
        assert!(words.contains(says), "{words}");
    }
}

#[test]
fn an_answered_call_stops_ringing_at_once() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    stage.event(2, json!({"id": "c2", "call": ringing(1)}));
    let join = Command::Join(JoinTarget::Call("c2".into()));
    stage.calls.send(number, join, &stage.accounts).unwrap();
    assert!(stage.calls.ringing(&stage.accounts, now()).is_empty());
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
fn the_engine_hears_whether_the_workspace_lets_it_reduce_video() {
    let mut stage = Stage::new();
    let mut workspace = fixtures::workspace(&[], &[]);
    let mut say = |stage: &mut Stage, on: Option<bool>| {
        workspace["workspace"]["videoReductionEnabled"] = json!(on);
        if on.is_none() {
            // As a server from before this switch.
            let about = workspace["workspace"].as_object_mut().unwrap();
            about.remove("videoReductionEnabled");
        }
        let frame = Server::Snapshot {
            stream: "workspace".into(),
            head: 1,
            data: workspace.clone(),
        };
        stage.hear(stage.sockets[0], frame);
    };
    // Only a member follows the workspace.
    let member = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: fixtures::user(true, &[], false),
    };
    stage.hear(stage.sockets[0], member);
    // Before the engine starts, and during a call.
    say(&mut stage, Some(false));
    stage.seated();
    assert_eq!(stage.calls.reduces(), Some(false));
    say(&mut stage, None);
    assert_eq!(stage.calls.reduces(), Some(true));
    say(&mut stage, Some(false));
    assert_eq!(stage.calls.reduces(), Some(false));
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

/// The device can take a while to forget them after that.
#[test]
fn nobody_who_signs_out_stays_in_a_call() {
    let mut stage = Stage::new();
    let number = stage.number(0);
    assert!(stage.calls.of(number).is_some());
    drop(stage.accounts.leave(number, now()));
    drop(stage.calls.follow_accounts(&mut stage.accounts, now()));
    assert!(stage.accounts.account(number).is_some());
    assert!(stage.calls.of(number).is_none());
    assert!(stage.calls.of(stage.number(1)).is_some());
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
