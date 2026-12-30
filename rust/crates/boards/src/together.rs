//! Boards over real accounts: from a click to the frames of the connection, and back.

use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use aulora_account::{
    Accounts, Chance, Do, Event, Kept as SignedIn, Now as Clock, Saved, fixtures,
};
use aulora_api::{Code, Server, access::Permission, access::Permissions, identity::Device};
use aulora_api_client::{Origin, Secret};
use aulora_client_board::{Filter, Step as Moves};
use aulora_storage::Store;
use serde_json::{Value, json};

use crate::{
    tests::{START, Time, device, failure, id, listed, snapshot},
    *,
};

fn chance() -> Chance {
    static LAST: AtomicU64 = AtomicU64::new(0);
    Chance {
        unit: || 1.,
        bytes: || {
            let mut bytes = [0; 64];
            bytes[..8].copy_from_slice(&LAST.fetch_add(1, Relaxed).to_be_bytes());
            Some(bytes)
        },
    }
}

struct App {
    accounts: Accounts,
    socket: u64,
    carrier: Carrier,
    cabinet: Cabinet,
    store: Store,
    says: Vec<Say>,
    frames: Vec<Value>,
}

fn now() -> Clock {
    Clock {
        ticks: 0,
        unix: START,
    }
}

impl App {
    fn new() -> Self {
        let (mut accounts, _) = Accounts::new(Device::default(), chance());
        accounts.shown(true, now());
        let mira = SignedIn {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: id("mira"),
            session: id("s1"),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        let saved = Saved {
            accounts: vec![mira],
            visit: None,
        };
        let first = accounts.handle(Event::Recalled(Ok(saved)), now());
        let number = accounts.all()[0].number;
        let (carrier, step) = Carrier::new(&mut accounts, number, now()).unwrap();
        let mut this = Self {
            accounts,
            socket: 0,
            carrier,
            cabinet: Cabinet::default(),
            store: device(&Time::default()),
            says: vec![],
            frames: vec![],
        };
        this.carry(first);
        this.take(step);
        this.hear(Server::Welcome {
            epoch: START,
            user: id("mira"),
            session: id("s1"),
        });
        this.arrives("user:mira", 1, fixtures::user(true, &[], false));
        let rights = Permissions::of(&[Permission::ViewKanban, Permission::EditKanban]);
        let mut workspace = fixtures::workspace(&[], &[]);
        workspace["access"]["me"]["permissions"] = json!(rights);
        this.arrives("workspace", 1, workspace);
        this.arrives("boards", 1, json!([listed("b")]));
        this
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => self.frames.push(serde_json::from_str(&text).unwrap()),
                _ => {}
            }
        }
    }

    fn take(&mut self, step: Step) {
        let mut steps = VecDeque::from([step]);
        loop {
            while let Some(step) = steps.pop_front() {
                self.carry(step.dos);
                self.says.extend(step.says);
                for job in step.jobs {
                    if let Some(back) = self.cabinet.run(&mut self.store, job) {
                        steps.push_back(self.carrier.back(&mut self.accounts, back, now()));
                    }
                }
            }
            for told in self.accounts.told() {
                steps.push_back(self.carrier.told(&mut self.accounts, &told, now()));
            }
            if steps.is_empty() {
                return;
            }
        }
    }

    fn call(&mut self, call: impl FnOnce(&mut Boards, Now) -> Out) {
        let step = self.carrier.with(&mut self.accounts, now(), call);
        self.take(step);
    }

    fn hear(&mut self, frame: Server) {
        let socket = self.socket;
        let dos = self
            .accounts
            .handle(Event::Received { socket, frame }, now());
        self.carry(dos);
        self.take(Step::default());
    }

    fn arrives(&mut self, stream: &str, head: i64, data: Value) {
        let stream = stream.to_owned();
        self.hear(Server::Snapshot { stream, head, data });
    }

    fn todo(&self) -> usize {
        let open = self.carrier.boards().board(&id("b")).unwrap();
        open.rows("todo", &Filter::default()).len()
    }
}

#[test]
fn a_move_goes_to_the_server_and_its_refusal_comes_back() {
    let mut app = App::new();
    assert_eq!(app.carrier.boards().list().len(), 1);
    app.call(|boards, now| boards.open(&id("b"), now));
    let followed = |frame: &Value| frame["stream"] == "board:b";
    assert!(app.frames.iter().any(followed), "{:?}", app.frames);
    app.arrives("board:b", 1, json!(snapshot()));
    assert_eq!(app.todo(), 2);

    app.call(|boards, now| boards.step(&id("c1"), Moves::Right, now));
    assert_eq!(app.todo(), 1);
    let mut sent = app.frames.iter();
    let sent = sent.find(|frame| frame["name"] == "board.move_card");
    let sent = sent.unwrap();
    assert_eq!(sent["args"]["column"], "doing");
    let op = id(sent["op"].as_str().unwrap());
    app.says.clear();
    let error = failure(Code::Conflict, "That column is full.");
    app.hear(Server::Failed { op, error });
    assert_eq!(app.todo(), 2);
    let told = Say::Tell("That column is full.".into());
    assert!(app.says.contains(&told), "{:?}", app.says);
}

/// Over a real connection, which forgets a stream that has ended.
#[test]
fn a_board_and_its_card_are_back_when_the_add_on_is() {
    let mut app = App::new();
    app.call(|boards, now| boards.open(&id("b"), now));
    app.arrives("board:b", 1, json!(snapshot()));
    app.call(|boards, now| boards.open_card(&id("c1"), None, now));
    let card = crate::tests::whole(crate::tests::card());
    app.arrives("card:c1", 1, json!(card));
    let access = |state: &str| {
        let rights = Permissions::of(&[Permission::ViewKanban, Permission::EditKanban]);
        let mut access = fixtures::access(&[], false);
        access["me"]["permissions"] = json!(rights);
        access["me"]["sections"] = json!([["board", state]]);
        access
    };
    let changes = |app: &mut App, seq, state| {
        app.hear(Server::Event {
            stream: "workspace".into(),
            seq,
            kind: "access".into(),
            data: Some(access(state)),
        });
    };
    for stream in ["boards", "board:b", "card:c1"] {
        app.hear(Server::Closed {
            stream: stream.into(),
            error: failure(Code::Denied, "Not here."),
        });
    }
    changes(&mut app, 2, "disabled");
    assert_eq!(app.todo(), 0);
    app.frames.clear();
    changes(&mut app, 3, "available");
    // Each of them is asked for as a whole, once the one before it is there.
    for (stream, data) in [
        ("boards", json!([listed("b")])),
        ("board:b", json!(snapshot())),
        ("card:c1", json!(card)),
    ] {
        let asks = |frame: &&Value| frame["type"] == "subscribe" && frame["stream"] == stream;
        let frame = app.frames.iter().find(asks);
        let frame = frame.unwrap_or_else(|| panic!("{stream}: {:?}", app.frames));
        assert_eq!(frame["cursor"], Value::Null, "{stream}");
        app.arrives(stream, 9, data);
    }
    assert_eq!(app.todo(), 2);
    assert!(
        app.carrier
            .boards()
            .card(&id("c1"))
            .unwrap()
            .card()
            .is_some()
    );
}

#[test]
fn whoever_loses_the_workspace_loses_its_boards() {
    let mut app = App::new();
    app.call(|boards, now| boards.open(&id("b"), now));
    app.arrives("board:b", 1, json!(snapshot()));
    app.hear(Server::Closed {
        stream: "workspace".into(),
        error: failure(Code::Denied, "Not here."),
    });
    assert_eq!(app.todo(), 0);
    let boards = app.carrier.boards();
    assert!(boards.list().is_empty() && boards.fresh().is_gone());
}

#[test]
fn boards_that_are_opened_late_know_what_was_said_before() {
    let mut app = App::new();
    // The first view opens long after the connection, and nobody says any of it again.
    let number = app.accounts.all()[0].number;
    let (carrier, step) = Carrier::new(&mut app.accounts, number, now()).unwrap();
    app.carrier = carrier;
    app.take(step);
    assert!(app.carrier.boards().is_online());
    app.call(|boards, now| boards.open(&id("b"), now));
    app.arrives("board:b", 1, json!(snapshot()));
    app.call(|boards, now| boards.step(&id("c1"), Moves::Right, now));
    let moves = |frame: &Value| frame["name"] == "board.move_card";
    assert!(app.frames.iter().any(moves), "{:?}", app.says);
}
