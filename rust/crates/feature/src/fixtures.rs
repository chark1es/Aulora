//! One account whose server is the test. No network, no disk and no window: for the models of
//! features. Whole screens are tested in `apps/desktop`.
//!
//! ```ignore
//! let server = cx.update(Played::start);
//! let access = cx.update(|cx| account(SERVER, cx).unwrap());
//! // … the model follows `board:b1` …
//! server.update(cx, |server, cx| server.snapshot("board:b1", 7, data, cx));
//! cx.run_until_parked();
//! ```

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

pub use aulora_account::fixtures::*;
use aulora_account::{Accounts, Bytes, Chance, Do, Event, Kept, Now, Saved, Timer, Told};
use aulora_api::{
    Code, Failure, Id, Server, SessionOver,
    identity::{Device, Me},
};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_client_chat::outbox::Posted;
use aulora_conversation::{Drawer, Say, Step, Talks};
use aulora_storage::{
    Account as Owner, DataKey, KeyError, KeyProvider, MemoryBackend, Options, Store,
    fixtures::{Lease, on_disk, with_lease},
};
use gpui::{App, AppContext as _, Context, Entity, SharedString, WeakEntity};
use serde_json::Value;

use crate::{Backend, Decide, Order, Work, install, tell, touch, written};

/// The ID of the server in the shell, for [`crate::account`].
pub const SERVER: &str = "ridgeline";
const ORIGIN: &str = "https://chat.example.org";
const START: i64 = 1_800_000_000_000;

/// Never the same twice, so that every operation has an ID of its own.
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

/// Keeps nothing, so the store is only in memory.
struct NoKeys;

impl KeyProvider for NoKeys {
    fn wrap(&self, _: &Owner, _: &DataKey) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable("a test has none".into()))
    }
    fn unwrap(&self, _: &Owner, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Owner) -> Result<(), KeyError> {
        Ok(())
    }
}

/// Mira, signed in to a workspace, and the server that the test plays.
pub struct Played {
    accounts: Accounts,
    number: u64,
    /// Who it is, for [`crate::Access::me`].
    pub me: Option<Me>,
    talks: Talks,
    drawer: Drawer,
    store: Store,
    ticks: u64,
    socket: u64,
    epoch: i64,
    retry: Option<Timer>,
    /// What went over the connection.
    pub frames: Vec<Value>,
    /// Requests that wait for an answer: ticket and path.
    pub asked: Vec<(u64, String)>,
    /// Parts of files that wait for an answer: ticket, path and bytes.
    pub puts: Vec<(u64, String, Vec<u8>)>,
    /// The same for those that were asked for.
    pub fetches: Vec<(u64, String, Option<Range<u64>>)>,
}

struct Stand(WeakEntity<Played>);

impl Stand {
    fn read<'a>(&self, cx: &'a App) -> Option<&'a Played> {
        Some(self.0.upgrade()?.read(cx))
    }

    fn update(&self, cx: &mut App, f: impl FnOnce(&mut Played, &mut Context<Played>)) {
        // The test may have let it go.
        let _ = self.0.update(cx, f);
    }
}

impl Backend for Stand {
    fn number(&self, server: &str, cx: &App) -> Option<u64> {
        let played = self.read(cx)?;
        let here = played.accounts.account(played.number).is_some();
        (server == SERVER && here).then_some(played.number)
    }
    fn server(&self, number: u64, cx: &App) -> Option<SharedString> {
        self.read(cx)?.accounts.account(number)?;
        Some(SERVER.into())
    }
    fn accounts<'a>(&self, cx: &'a App) -> Option<&'a Accounts> {
        Some(&self.read(cx)?.accounts)
    }
    fn me<'a>(&self, _: u64, cx: &'a App) -> Option<&'a Me> {
        self.read(cx)?.me.as_ref()
    }
    fn now(&self, cx: &App) -> Now {
        self.read(cx).map_or(at(0), Played::now)
    }
    fn decide(&self, decide: Decide<'_>, cx: &mut App) {
        self.update(cx, |played, cx| played.run(decide, cx));
    }
    fn store(&self, _: u64, work: Work, cx: &mut App) {
        self.update(cx, |played, _| work(&mut played.store));
    }
    fn posted<'a>(&self, _: u64, cx: &'a App) -> &'a [Posted] {
        let played = self.read(cx);
        played
            .map(|played| played.talks.posted())
            .unwrap_or_default()
    }
    fn order(&self, _: u64, order: Order, cx: &mut App) {
        self.update(cx, |played, cx| {
            let now = played.now();
            let (talks, accounts) = (&mut played.talks, &mut played.accounts);
            let step = match order {
                Order::Post(posting) => talks.post(posting, now),
                Order::Again { failed, id } => talks.retry(accounts, failed, id, now),
                Order::GiveUp(id) => talks.discard(accounts, id, now),
            };
            played.follow(step, cx);
            played.settle(cx);
        });
    }
}

fn at(ticks: u64) -> Now {
    Now {
        ticks,
        unix: START + ticks as i64,
    }
}

impl Played {
    /// Mira is signed in, online and a member. Hold on to it for as long as the test needs it.
    pub fn start(cx: &mut App) -> Entity<Self> {
        let (mut accounts, _) = Accounts::new(Device::default(), chance());
        accounts.shown(true, at(0));
        let mira = Kept {
            origin: Origin::parse(ORIGIN).unwrap(),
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
        let first = accounts.handle(Event::Recalled(Ok(saved)), at(0));
        let number = accounts.all()[0].number;
        let owner = Owner::new(ORIGIN, "mira").unwrap();
        let store = Store::open(MemoryBackend::default(), NoKeys, owner, Options::default());
        let (talks, step) = Talks::new(number, id("mira"));
        let played = cx.new(|_| Self {
            accounts,
            number,
            me: None,
            talks,
            drawer: Drawer::default(),
            store: store.unwrap(),
            ticks: 0,
            socket: 0,
            epoch: START,
            retry: None,
            frames: vec![],
            asked: vec![],
            puts: vec![],
            fetches: vec![],
        });
        install(Stand(played.downgrade()), cx);
        played.update(cx, |this, cx| {
            this.carry(first);
            this.follow(step, cx);
            this.settle(cx);
            this.welcome(cx);
            this.snapshot("user:mira", 1, user(true, &[], false), cx);
            this.snapshot("workspace", 1, workspace(&[], &[]), cx);
            this.frames.clear();
            this.asked.clear();
        });
        played
    }

    pub fn now(&self) -> Now {
        at(self.ticks)
    }

    /// From now on the account has a store whose disk can be full. Whatever was in the other one is
    /// gone.
    pub fn gets_a_disk(&mut self) -> Arc<AtomicBool> {
        let owner = Owner::new(ORIGIN, "mira").unwrap();
        let (store, is_full) = on_disk(owner);
        self.store = store;
        is_full
    }

    /// The same for a store whose lease can run out.
    pub fn gets_a_lease(&mut self) -> Lease {
        let owner = Owner::new(ORIGIN, "mira").unwrap();
        let (store, lease) = with_lease(owner);
        self.store = store;
        lease
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => self.frames.push(serde_json::from_str(&text).unwrap()),
                Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
                Do::Put {
                    ticket,
                    path,
                    bytes,
                    ..
                } => self.puts.push((ticket, path, bytes.0)),
                Do::Fetch {
                    ticket,
                    path,
                    range,
                    ..
                } => self.fetches.push((ticket, path, range)),
                Do::Wake {
                    timer: timer @ Timer::Live(_),
                    ..
                } => self.retry = Some(timer),
                _ => {}
            }
        }
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        let mut steps = VecDeque::from([step]);
        while let Some(step) = steps.pop_front() {
            self.carry(step.dos);
            for say in step.says {
                match say {
                    Say::Written { id, result } => written(id, result, cx),
                    Say::Posted => touch(cx),
                    _ => {}
                }
            }
            let now = self.now();
            for job in step.jobs {
                let backs = self.drawer.run(&mut self.store, job);
                steps.push_back(self.talks.back(&mut self.accounts, backs, now));
            }
        }
    }

    /// Until nobody has anything to say any more.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let mut all: Vec<Told> = vec![];
        loop {
            let told = self.accounts.told();
            if told.is_empty() {
                break;
            }
            for told in told {
                let now = self.now();
                let step = self.talks.told(&mut self.accounts, &told, now);
                self.follow(step, cx);
                all.push(told);
            }
        }
        tell(all.into(), cx);
    }

    fn run(&mut self, decide: impl FnOnce(&mut Accounts, Now) -> Vec<Do>, cx: &mut Context<Self>) {
        let now = self.now();
        let dos = decide(&mut self.accounts, now);
        self.carry(dos);
        self.settle(cx);
    }

    // What the server does.

    fn happens(&mut self, event: Event, cx: &mut Context<Self>) {
        self.run(|accounts, now| accounts.handle(event, now), cx);
    }

    pub fn hear(&mut self, frame: Server, cx: &mut Context<Self>) {
        let socket = self.socket;
        self.happens(Event::Received { socket, frame }, cx);
    }

    fn welcome(&mut self, cx: &mut Context<Self>) {
        let welcome = Server::Welcome {
            epoch: self.epoch,
            user: id("mira"),
            session: id("s1"),
        };
        self.hear(welcome, cx);
    }

    /// All that a stream has, up to its event `head`.
    pub fn snapshot(&mut self, stream: &str, head: i64, data: Value, cx: &mut Context<Self>) {
        let snapshot = Server::Snapshot {
            stream: stream.into(),
            head,
            data,
        };
        self.hear(snapshot, cx);
        let ready = Server::Ready {
            stream: stream.into(),
            cursor: head,
        };
        self.hear(ready, cx);
    }

    /// `data` is missing if this person may not see it.
    pub fn event(
        &mut self,
        stream: &str,
        seq: i64,
        kind: &str,
        data: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let event = Server::Event {
            stream: stream.into(),
            seq,
            kind: kind.into(),
            data,
        };
        self.hear(event, cx);
    }

    /// Access to a stream has ended.
    pub fn close(&mut self, stream: &str, cx: &mut Context<Self>) {
        let closed = Server::Closed {
            stream: stream.into(),
            error: refusal(Code::Denied, "Not here."),
        };
        self.hear(closed, cx);
    }

    /// Whether somebody asks this now, by the end of its path.
    pub fn is_asked(&self, query: &str) -> bool {
        self.asked.iter().any(|(_, path)| path.ends_with(query))
    }

    /// Answers the last request whose path ends like this, such as `boards.list`.
    pub fn answer(&mut self, query: &str, answer: &Value, cx: &mut Context<Self>) {
        self.reply(query, 200, answer.to_string(), cx);
    }

    pub fn refuse(&mut self, query: &str, failure: &Failure, cx: &mut Context<Self>) {
        self.reply(query, 400, serde_json::to_string(failure).unwrap(), cx);
    }

    fn reply(&mut self, query: &str, status: u16, body: String, cx: &mut Context<Self>) {
        let at = self.asked.iter().rposition(|(_, to)| to.ends_with(query));
        let at = at.unwrap_or_else(|| panic!("nobody asks {query}: {:?}", self.asked));
        let (ticket, _) = self.asked.remove(at);
        let reply = Some(Reply { status, body });
        let refused = None;
        let replied = Event::Replied {
            ticket,
            reply,
            refused,
        };
        self.happens(replied, cx);
    }

    /// Everything that was sent under this name, in order, as whole frames.
    pub fn left(&self, command: &str) -> Vec<&Value> {
        let own = self.frames.iter().filter(|frame| frame["name"] == command);
        own.collect()
    }

    fn last(&self, command: &str) -> Id {
        let last = self.left(command).last().map(|frame| frame["op"].clone());
        let op = last.unwrap_or_else(|| panic!("no {command} in {:?}", self.frames));
        id(op.as_str().unwrap())
    }

    /// The server has done the last command with this name.
    pub fn done(&mut self, command: &str, output: Value, cx: &mut Context<Self>) {
        let op = self.last(command);
        self.hear(Server::Done { op, output }, cx);
    }

    /// Or it refuses it.
    pub fn failed(&mut self, command: &str, error: Failure, cx: &mut Context<Self>) {
        let op = self.last(command);
        self.hear(Server::Failed { op, error }, cx);
    }

    /// Takes the first part of a file that waits, and returns its bytes.
    pub fn take_part(&mut self, cx: &mut Context<Self>) -> Vec<u8> {
        let (ticket, _, bytes) = self.puts.remove(0);
        let reply = Some(Reply {
            status: 204,
            body: String::new(),
        });
        let refused = None;
        let replied = Event::Replied {
            ticket,
            reply,
            refused,
        };
        self.happens(replied, cx);
        bytes
    }

    /// Hands out the first part of a file that somebody waits for.
    pub fn give_part(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let (ticket, ..) = self.fetches.remove(0);
        let fetched = Event::Fetched {
            ticket,
            status: 206,
            bytes: Some(Bytes(bytes.to_vec())),
        };
        self.happens(fetched, cx);
    }

    /// Refuses it, as an address does that has ended.
    pub fn refuse_part(&mut self, cx: &mut Context<Self>) {
        let (ticket, ..) = self.fetches.remove(0);
        let refused = Event::Fetched {
            ticket,
            status: 403,
            bytes: None,
        };
        self.happens(refused, cx);
    }

    /// The network goes.
    pub fn cut(&mut self, cx: &mut Context<Self>) {
        let socket = self.socket;
        let refused = None;
        self.happens(Event::Closed { socket, refused }, cx);
    }

    /// It is back, and the server gives the connection another epoch.
    pub fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.ticks += 60_000;
        self.epoch += 1;
        let timer = self.retry.take().expect("it was cut");
        self.happens(Event::Woke(timer), cx);
        self.welcome(cx);
    }

    /// Time goes by for the accounts, in milliseconds. The window's timers have a clock of their
    /// own, so call `advance_clock` too, and after this.
    pub fn pass(&mut self, time: u64) {
        self.ticks += time;
    }

    /// Somebody signs out here.
    /// Mira has another password now, so she has to sign in again.
    pub fn lapse(&mut self, cx: &mut Context<Self>) {
        let reason = Some(SessionOver::PasswordChanged);
        self.hear(Server::SignInRequired { reason }, cx);
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let number = self.number;
        self.run(|accounts, now| accounts.sign_out(number, now), cx);
    }
}

/// Why the server doesn't do something.
pub fn refusal(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}
