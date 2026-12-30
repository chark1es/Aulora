//! Whole conversations, from the field to the server and back: with a real store in memory,
//! real accounts, and a server that says what the test wants it to.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use aulora_account::{
    Accounts, Bytes, Chance, Do, Event, Kept as SignedIn, Lists, Now as Clock, Saved, Timer,
    fixtures,
};
use aulora_api::{
    Code, Failure, Server,
    access::{Permission, Permissions},
    attachments::{PART, Variant},
    chat::{self, ChannelSnapshot},
    identity::Device,
};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_client_chat::{Names, outbox::Posting};
use aulora_storage::{
    Account, Error, MemoryBackend, Options, Store, VaultKeys,
    backend::{Address, Backend, Cell, CommitError, Range as Cells, Table, Tag, Write},
};
use serde_json::{Value, json};

use crate::{
    stored::{Time, Vault},
    tests::{id, message, window},
    *,
};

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

/// A disk that can be full. Then it takes nothing, and everything on it can still be read.
#[derive(Default)]
struct Disk {
    cells: MemoryBackend,
    is_full: Arc<AtomicBool>,
    is_unreadable: Arc<AtomicBool>,
    /// The drafts that were written before this was set are damaged.
    is_rotten: Arc<AtomicBool>,
}

/// Where the store has drafts.
const DRAFTS: Table = Table(4);

impl Disk {
    fn check(&self) -> Result<(), Error> {
        if self.is_unreadable.load(Relaxed) {
            return Err(Error::Storage("the disk doesn’t answer".into()));
        }
        Ok(())
    }

    fn rot(&self, table: Table, cell: &mut Cell) {
        if table == DRAFTS && self.is_rotten.load(Relaxed) {
            cell.value.fill(0);
        }
    }
}

impl Backend for Disk {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        self.check()?;
        let mut found = self.cells.get(at)?;
        if let Some(cell) = &mut found {
            self.rot(at.table, cell);
        }
        Ok(found)
    }

    fn list(&self, table: Table, scope: &Tag, range: Cells) -> Result<Vec<Cell>, Error> {
        self.check()?;
        let mut found = self.cells.list(table, scope, range)?;
        for cell in &mut found {
            self.rot(table, cell);
        }
        Ok(found)
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        if self.is_full.load(Relaxed) {
            let error = Error::Storage("the disk is full".into());
            return Err(CommitError::Rejected(error));
        }
        let is_draft = |write: &Write| matches!(write, Write::Put { at, .. } if at.table == DRAFTS);
        if writes.iter().any(is_draft) {
            self.is_rotten.store(false, Relaxed);
        }
        self.cells.commit(writes)
    }

    fn scrub(&mut self) -> Result<(), Error> {
        self.cells.scrub()
    }

    fn durable(&self) -> bool {
        self.cells.durable()
    }

    fn blocked(&self) -> bool {
        self.cells.blocked()
    }

    fn block(&mut self) -> Result<(), Error> {
        self.cells.block()
    }

    fn erase(&mut self) -> Result<(), Error> {
        self.cells.erase()
    }

    fn release(&mut self) -> Result<(), Error> {
        self.cells.release()
    }

    fn remove(&mut self) -> Result<(), Error> {
        self.cells.remove()
    }
}

/// The same messages in another channel.
fn of(channel: &str, mut window: chat::Window) -> chat::Window {
    for message in &mut window.messages {
        message.channel = id(channel);
    }
    window
}

/// Mira's app, with one account.
struct App {
    accounts: Accounts,
    number: u64,
    socket: u64,
    talks: Talks,
    drawer: Drawer,
    store: Store,
    time: Time,
    wake: Option<u64>,
    /// When its connection wants to try again.
    retry: Option<Timer>,
    /// The disk is slow, and does nothing until it isn't.
    slow: bool,
    is_full: Arc<AtomicBool>,
    is_unreadable: Arc<AtomicBool>,
    is_rotten: Arc<AtomicBool>,
    jobs: VecDeque<Job>,
    says: Vec<Say>,
    /// What went over the connection about conversations.
    frames: Vec<Value>,
    /// Requests, with their tickets.
    asked: Vec<(u64, String)>,
    /// Parts of files that went to the server: ticket, path and length.
    puts: Vec<(u64, String, usize)>,
    /// Parts that were asked for: ticket, address and which.
    fetches: Vec<(u64, String, Option<Range<u64>>)>,
    reads: Vec<Read>,
    parts: Vec<Part>,
    frees: Vec<String>,
}

impl App {
    /// Not connected yet.
    fn new() -> Self {
        let (mut accounts, _) = Accounts::new(Device::default(), chance());
        let now = Clock {
            ticks: 0,
            unix: START,
        };
        accounts.shown(true, now);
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
        let first = accounts.handle(Event::Recalled(Ok(saved)), now);
        let number = accounts.all()[0].number;
        let time = Time::default();
        let disk = Disk::default();
        let is_full = disk.is_full.clone();
        let (is_unreadable, is_rotten) = (disk.is_unreadable.clone(), disk.is_rotten.clone());
        let mut store = Store::open_with_clock(
            disk,
            VaultKeys(Vault::default()),
            Account::new("https://chat.example.org", "mira").unwrap(),
            Options::default(),
            time.clone(),
        )
        .unwrap();
        store.authorize().unwrap();
        let (talks, step) = Talks::new(number, id("mira"));
        let mut this = Self {
            accounts,
            number,
            socket: 0,
            talks,
            drawer: Drawer::default(),
            store,
            time,
            wake: None,
            retry: None,
            slow: false,
            is_full,
            is_unreadable,
            is_rotten,
            jobs: VecDeque::new(),
            says: vec![],
            frames: vec![],
            asked: vec![],
            puts: vec![],
            fetches: vec![],
            reads: vec![],
            parts: vec![],
            frees: vec![],
        };
        this.carry(first);
        this.take(step);
        this.settle();
        this
    }

    fn online() -> Self {
        let mut this = Self::new();
        this.welcome(START);
        this
    }

    /// The app ends and starts again, on the same device.
    fn restart(&mut self) {
        let (talks, step) = Talks::new(self.number, id("mira"));
        self.talks = talks;
        self.drawer = Drawer::default();
        self.jobs.clear();
        self.says.clear();
        self.frames.clear();
        self.take(step);
        self.settle();
    }

    fn now(&self) -> Clock {
        let ticks = self.time.0.load(Relaxed);
        Clock {
            ticks,
            unix: START + ticks as i64,
        }
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { socket, text } => {
                    assert_eq!(socket, self.socket);
                    let frame: Value = serde_json::from_str(&text).unwrap();
                    let about_chat = |key: &str| {
                        let text = frame[key].as_str().unwrap_or_default();
                        let ours = ["chat:", "chat.", "attachments.", "boards."];
                        ours.iter().any(|start| text.starts_with(start))
                    };
                    if about_chat("stream") || about_chat("name") {
                        self.frames.push(frame);
                    }
                }
                Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
                Do::Put {
                    ticket,
                    path,
                    bytes,
                    ..
                } => self.puts.push((ticket, path, bytes.0.len())),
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

    fn take(&mut self, step: Step) {
        self.carry(step.dos);
        self.says.extend(step.says);
        self.reads.extend(step.reads);
        self.parts.extend(step.parts);
        self.frees.extend(step.frees);
        self.wake = step.wake.map(|after| self.now().ticks + after);
        self.jobs.extend(step.jobs);
    }

    /// Until nobody has anything left to do.
    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            let nothing = told.is_empty();
            for told in told {
                let now = self.now();
                let step = self.talks.told(&mut self.accounts, &told, now);
                self.take(step);
            }
            if !nothing {
                continue;
            }
            let job = if self.slow {
                None
            } else {
                self.jobs.pop_front()
            };
            let Some(job) = job else { return };
            let backs = self.drawer.run(&mut self.store, job);
            let now = self.now();
            let step = self.talks.back(&mut self.accounts, backs, now);
            self.take(step);
        }
    }

    fn call(&mut self, call: impl FnOnce(&mut Talks, &mut Accounts, Clock) -> Step) {
        let now = self.now();
        let step = call(&mut self.talks, &mut self.accounts, now);
        self.take(step);
        self.settle();
    }

    fn open(&mut self, channel: &str) {
        self.call(|talks, accounts, now| talks.open(accounts, &id(channel), now));
    }

    fn with(&mut self, channel: &str, use_it: impl FnOnce(&mut Conversation, Now) -> Out) {
        self.call(|talks, accounts, now| talks.with(accounts, &id(channel), now, use_it));
    }

    fn write(&mut self, channel: &str, text: &str) {
        self.with(channel, |talk, now| {
            talk.typed(Slot::Channel, text.into(), now)
        });
    }

    fn send(&mut self, channel: &str, own: &str, text: &str) {
        self.write(channel, text);
        self.with(channel, |talk, now| {
            talk.send(&Slot::Channel, id(own), None, &Names::default(), now)
                .unwrap()
        });
    }

    fn happens(&mut self, event: Event) {
        let now = self.now();
        let dos = self.accounts.handle(event, now);
        self.carry(dos);
        self.settle();
    }

    fn hear(&mut self, frame: Server) {
        let socket = self.socket;
        self.happens(Event::Received { socket, frame });
    }

    fn welcome(&mut self, epoch: i64) {
        self.hear(Server::Welcome {
            epoch,
            user: id("mira"),
            session: id("s1"),
        });
    }

    fn cut(&mut self) {
        let socket = self.socket;
        self.happens(Event::Closed {
            socket,
            refused: None,
        });
    }

    /// Another connection, which the server gives another epoch.
    fn reconnect(&mut self, epoch: i64) {
        let old = self.socket;
        self.time.0.fetch_add(60_000, Relaxed);
        let timer = self.retry.take().unwrap();
        self.happens(Event::Woke(timer));
        assert_ne!(old, self.socket);
        self.welcome(epoch);
    }

    /// Mira is in this workspace.
    fn belongs(&mut self, workspace: Value) {
        for (stream, data) in [
            ("user:mira", fixtures::user(true, &[], false)),
            ("workspace", workspace),
        ] {
            let stream = stream.into();
            self.hear(Server::Snapshot {
                stream,
                head: 1,
                data,
            });
        }
    }

    fn close(&mut self, channel: &str) {
        self.call(|talks, accounts, now| talks.close(accounts, &id(channel), now));
    }

    /// The server takes a stream away.
    fn denies(&mut self, stream: &str) {
        self.hear(Server::Closed {
            stream: stream.into(),
            error: refusal(Code::Denied),
        });
    }

    /// The words that came back, in order of the alphabet.
    fn rescued(&self) -> Vec<&str> {
        let words = self.says.iter().filter_map(|say| match say {
            Say::Rescue { words, .. } => Some(words),
            _ => None,
        });
        let mut words: Vec<&str> = words.flatten().map(|one| one.text.as_str()).collect();
        words.sort_unstable();
        words
    }

    fn draft(&mut self, channel: &str) -> String {
        self.open(channel);
        self.talk(channel).draft(&Slot::Channel).to_owned()
    }

    fn lists(&self) -> &Lists {
        &self.accounts.account(self.number).unwrap().lists
    }

    /// The server has these messages in a channel, and nothing else happens in it.
    fn has(&mut self, channel: &str, head: i64, window: chat::Window) {
        let window = of(channel, window);
        let stream = format!("chat:{channel}");
        let data = serde_json::to_value(ChannelSnapshot { window, read: 0 }).unwrap();
        self.hear(Server::Snapshot {
            stream: stream.clone(),
            head,
            data,
        });
        let cursor = head;
        self.hear(Server::Ready { stream, cursor });
    }

    fn done(&mut self, op: &str, output: Value) {
        let op = id(op);
        self.hear(Server::Done { op, output });
    }

    fn arrived(&mut self, op: &str) {
        self.done(op, json!({"id": "m900", "seq": 900, "at": 0}));
    }

    /// Answers the last request of this kind.
    fn answer(&mut self, query: &str, body: &Value) {
        let path = format!("/v2/query/{query}");
        let at = self.asked.iter().rposition(|(_, to)| *to == path);
        let (ticket, _) = self.asked.remove(at.unwrap());
        self.happens(Event::Replied {
            ticket,
            reply: Some(Reply {
                status: 200,
                body: body.to_string(),
            }),
            refused: None,
        });
    }

    fn is_asked(&self, query: &str) -> bool {
        self.asked.iter().any(|(_, to)| to.ends_with(query))
    }

    /// Lets time pass, a wake at a time.
    fn pass(&mut self, time: u64) {
        let end = self.now().ticks + time;
        while let Some(at) = self.wake.filter(|at| *at <= end) {
            self.time.0.fetch_max(at, Relaxed);
            self.call(Talks::tick);
        }
        self.time.0.store(end, Relaxed);
    }

    /// The operations with this name that left, in order.
    fn left(&self, name: &str) -> Vec<&str> {
        let own = self.frames.iter().filter(|frame| frame["name"] == name);
        own.map(|frame| frame["op"].as_str().unwrap()).collect()
    }

    fn waits(&self) -> Vec<&str> {
        let unsent = self.talks.unsent().iter();
        unsent.map(|unsent| unsent.id.as_str()).collect()
    }

    fn talk(&self, channel: &str) -> &Conversation {
        self.talks.get(&id(channel)).unwrap()
    }
}

#[test]
fn a_message_goes_from_the_field_to_the_server() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    assert_eq!(app.talk("c").messages().len(), 3);
    app.send("c", "o1", "hello");
    assert_eq!(app.left("chat.send"), ["o1"]);
    assert_eq!(app.waits(), ["o1"]);
    assert_eq!(app.talk("c").draft(&Slot::Channel), "");
    // The next one waits for the answer.
    app.send("c", "o2", "again");
    assert_eq!(app.left("chat.send"), ["o1"]);
    app.arrived("o1");
    assert_eq!(app.waits(), ["o2"]);
    assert_eq!(app.left("chat.send"), ["o1", "o2"]);
    app.arrived("o2");
    assert!(app.waits().is_empty());
}

#[test]
fn what_is_written_offline_leaves_with_the_connection() {
    let mut app = App::new();
    app.open("c");
    app.send("c", "o1", "hello");
    assert_eq!(app.waits(), ["o1"]);
    assert!(app.left("chat.send").is_empty());
    app.welcome(START);
    assert_eq!(app.left("chat.send"), ["o1"]);
}

/// The store has found what has to leave, and the connection is another one by the time it
/// says so.
#[test]
fn a_slow_disk_never_sends_with_an_earlier_connection() {
    let mut app = App::online();
    app.open("c");
    app.slow = true;
    app.send("c", "o1", "hello");
    app.cut();
    app.reconnect(START + 1);
    assert!(app.left("chat.send").is_empty());
    app.slow = false;
    app.settle();
    assert_eq!(app.left("chat.send"), ["o1"]);
    let sent = app.frames.iter().find(|frame| frame["name"] == "chat.send");
    assert_eq!(sent.unwrap()["epoch"], START + 1);
}

/// The store was asked over the old connection, and its answer comes during the new one.
#[test]
fn an_answer_for_an_earlier_connection_goes_back() {
    let mut app = App::online();
    app.open("c");
    app.send("c", "o1", "hello");
    app.arrived("o1");
    app.frames.clear();
    app.slow = true;
    app.send("c", "o2", "again");
    // Everything but the last job, which looks for what has to leave.
    while app.waits().is_empty() {
        let job = app.jobs.pop_front().unwrap();
        let backs = app.drawer.run(&mut app.store, job);
        let now = app.now();
        let step = app.talks.back(&mut app.accounts, backs, now);
        app.take(step);
    }
    let backs: Vec<Back> = app
        .jobs
        .drain(..)
        .flat_map(|job| app.drawer.run(&mut app.store, job))
        .collect();
    app.cut();
    app.reconnect(START + 1);
    app.call(|talks, accounts, now| talks.back(accounts, backs, now));
    assert!(app.left("chat.send").is_empty());
    app.slow = false;
    app.settle();
    // Once, and only after the store was asked again. It keeps the epoch that the store bound
    // it to before, because every copy of an operation has to be the same. The server takes
    // that for two weeks.
    assert_eq!(app.left("chat.send"), ["o2"]);
    let sent = app.frames.iter().find(|frame| frame["name"] == "chat.send");
    let sent = sent.unwrap();
    assert_eq!(
        (&sent["type"], &sent["epoch"]),
        (&json!("command"), &json!(START))
    );
}

#[test]
fn each_conversation_gets_its_own_answers() {
    let mut app = App::online();
    for channel in ["c", "d"] {
        app.open(channel);
        app.has(channel, 100, window(50..=60, true, false));
    }
    app.says.clear();
    let near = |talk: &mut Conversation, now: Now| talk.near_start(&Place::Channel, now);
    app.with("d", near);
    app.answer(
        "chat.history",
        &json!(of("d", window(40..=49, false, false))),
    );
    assert_eq!(app.talk("d").messages().len(), 21);
    assert_eq!(app.talk("c").messages().len(), 11);
    let own = |say: &Say| matches!(say, Say::Rows { channel, .. } if *channel == id("d"));
    assert!(!app.says.is_empty() && app.says.iter().all(own));

    let react = |talk: &mut Conversation, now: Now| talk.react(id("m55"), "🌲".into(), true, now);
    app.with("c", react);
    let op = id(app.left("chat.react")[0]);
    app.says.clear();
    let error = Failure {
        code: Code::Denied,
        message: "Not here.".into(),
        retry_after_ms: None,
    };
    app.hear(Server::Failed { op, error });
    assert_eq!(app.says, [Say::Tell("Not here.".into())]);
}

#[test]
fn a_jump_into_the_past_leaves_no_hole_in_what_is_kept() {
    let near = |talk: &mut Conversation, now: Now| talk.near_start(&Place::Channel, now);
    let seqs = |app: &App| -> Vec<i64> {
        let keys = app.talk("c").messages().keys();
        keys.map(|key| key.seq).collect()
    };
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(50..=60, true, false));
    app.with("c", |talk, now| talk.go_to(id("m12"), now));
    app.answer(
        "chat.locate",
        &json!({"message": message(12, "theo"), "root": null, "window": window(10..=15, true, true)}),
    );
    app.with("c", near);
    app.answer("chat.history", &json!(window(1..=9, false, false)));
    assert_eq!(seqs(&app), (1..=15).collect::<Vec<i64>>());

    app.restart();
    app.open("c");
    assert_eq!(seqs(&app), (50..=60).collect::<Vec<i64>>());
    // What comes before isn't here, though something older is.
    app.with("c", near);
    app.answer("chat.history", &json!(window(40..=49, true, false)));
    assert_eq!(seqs(&app), (40..=60).collect::<Vec<i64>>());
    assert!(app.talk("c").messages().has_older());
    // That page touches what is here.
    app.restart();
    app.open("c");
    assert_eq!(seqs(&app), (40..=60).collect::<Vec<i64>>());
}

#[test]
fn a_closed_conversation_hears_nothing_more() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(50..=60, true, false));
    app.write("c", "a thought");
    app.with("c", |talk, now| talk.near_start(&Place::Channel, now));
    app.call(|talks, accounts, now| talks.close(accounts, &id("c"), now));
    app.says.clear();
    app.answer("chat.history", &json!(window(40..=49, false, false)));
    assert!(app.says.is_empty() && app.wake.is_none());
    // What was written is there the next time.
    app.open("c");
    assert_eq!(app.talk("c").draft(&Slot::Channel), "a thought");
}

#[test]
fn the_next_start_goes_on_where_the_last_one_ended() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.write("c", "a thought");
    app.restart();
    app.open("c");
    let talk = app.talk("c");
    assert_eq!(talk.messages().len(), 3);
    assert_eq!(talk.draft(&Slot::Channel), "a thought");
}

#[test]
fn shared_text_is_kept_when_its_view_goes_before_the_draft_comes() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.write("c", "a thought");
    app.call(|talks, accounts, now| talks.close(accounts, &id("c"), now));
    // Twice without an answer in between. The second time, someone opens it again at once.
    for (text, opens) in [("one", false), ("two", true)] {
        app.call(|talks, accounts, now| {
            let channel = id("c");
            let mut all = talks.open(accounts, &channel, now);
            let add = |talk: &mut Conversation, now| talk.add_text(Slot::Channel, text.into(), now);
            let mut more = vec![talks.with(accounts, &channel, now, add)];
            more.push(talks.close(accounts, &channel, now));
            if opens {
                more.push(talks.open(accounts, &channel, now));
            }
            for step in more {
                all.jobs.extend(step.jobs);
                all.dos.extend(step.dos);
                all.says.extend(step.says);
            }
            all
        });
    }
    assert_eq!(app.talk("c").draft(&Slot::Channel), "a thought\none\ntwo");
    app.restart();
    app.open("c");
    assert_eq!(app.talk("c").draft(&Slot::Channel), "a thought\none\ntwo");
}

#[test]
fn lost_access_hands_the_words_back_and_leaves_nothing() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.write("c", "a thought");
    app.says.clear();
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "chat:c".into();
    app.hear(Server::Closed { stream, error });
    let rescued = app.says.iter().find_map(|say| match say {
        Say::Rescue { words, .. } => Some(words),
        _ => None,
    });
    assert_eq!(rescued.unwrap()[0].text, "a thought");
    assert!(app.talk("c").is_closed());
    app.restart();
    app.open("c");
    assert!(app.talk("c").messages().is_empty());
    assert_eq!(app.talk("c").draft(&Slot::Channel), "");
}

#[test]
fn the_index_takes_its_time_until_someone_searches() {
    let mut app = App::online();
    let channels = || vec![(id("c"), Some(60))];
    app.call(|talks, accounts, now| talks.read_ahead(accounts, channels(), true, now));
    app.answer("chat.heads", &json!([{"channel": "c", "head": 100}]));
    app.has("c", 100, window(50..=60, true, false));
    app.pass(2_900);
    assert!(!app.is_asked("chat.archive"));
    app.call(|talks, accounts, now| talks.read_ahead(accounts, channels(), true, now));
    app.pass(100);
    assert!(app.is_asked("chat.archive"));
    app.answer("chat.archive", &json!({"messages": [], "before": 50}));
    app.pass(1_000);
    assert!(!app.is_asked("chat.archive"));
    app.call(|talks, accounts, now| talks.read_ahead(accounts, channels(), false, now));
    app.pass(1_000);
    assert!(app.is_asked("chat.archive"));
}

#[test]
fn the_search_finds_what_nobody_has_opened() {
    let mut app = App::online();
    app.call(|talks, accounts, now| {
        talks.read_ahead(accounts, vec![(id("c"), Some(60))], false, now)
    });
    app.answer("chat.heads", &json!([{"channel": "c", "head": 100}]));
    let follows = |app: &App| {
        let mut frames = app.frames.iter();
        frames.any(|frame| frame["type"] == "subscribe" && frame["stream"] == "chat:c")
    };
    assert!(follows(&app));
    app.has("c", 100, window(50..=60, true, false));
    app.pass(5_000);
    assert!(app.is_asked("chat.archive"));
    let old = chat::Message {
        body: Some("The lighthouse is open".into()),
        ..message(7, "nina")
    };
    app.answer("chat.archive", &json!({"messages": [old], "before": null}));
    app.pass(5_000);
    assert_eq!(app.talks.searched(), (1, 1));

    app.call(|talks, _, now| talks.look_for("lighthouse", vec![id("c")], now));
    assert!(app.talks.search().is_busy);
    // Someone may have changed it since, so only the server's word counts.
    app.answer("chat.messages", &json!([old]));
    let search = app.talks.search();
    assert_eq!(search.messages, std::slice::from_ref(&old));
    assert!(search.is_done && !search.is_busy);

    // It is deleted while the results are on screen, and somebody has the channel open.
    app.open("c");
    app.has("c", 100, window(50..=60, true, false));
    app.says.clear();
    let gone = chat::Message {
        body: None,
        deleted_at: Some(1),
        ..old
    };
    app.hear(Server::Event {
        stream: "chat:c".into(),
        seq: 101,
        kind: "message".into(),
        data: Some(serde_json::to_value(gone).unwrap()),
    });
    assert!(app.talks.search().messages.is_empty());
    assert!(app.says.iter().any(|say| matches!(say, Say::Found)));

    // Someone who isn't in the workspace any more keeps none of it.
    app.belongs(fixtures::workspace(&[], &[]));
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "workspace".into();
    app.hear(Server::Closed { stream, error });
    let search = app.talks.search();
    assert!(search.messages.is_empty() && !search.is_done);
}

/// Nobody touches the search meanwhile, and nobody has the channel open.
#[test]
fn an_open_search_shows_by_itself_what_comes_into_the_index() {
    let mut app = App::online();
    app.call(|talks, accounts, now| {
        talks.read_ahead(accounts, vec![(id("c"), Some(60))], false, now)
    });
    app.answer("chat.heads", &json!([{"channel": "c", "head": 100}]));
    app.has("c", 100, window(50..=60, true, false));
    app.call(|talks, _, now| talks.look_for("lighthouse", vec![id("c")], now));
    let search = app.talks.search();
    assert!(search.is_done && search.messages.is_empty());

    // From the past.
    app.pass(5_000);
    let old = chat::Message {
        body: Some("The lighthouse is open".into()),
        ..message(7, "nina")
    };
    app.says.clear();
    app.answer("chat.archive", &json!({"messages": [old], "before": null}));
    assert_eq!(app.talks.search().messages, std::slice::from_ref(&old));
    assert!(app.says.iter().any(|say| matches!(say, Say::Found)));

    // Someone edits another one, on another device. That is seen within a minute.
    app.pass(56_000);
    app.answer("chat.heads", &json!([{"channel": "c", "head": 101}]));
    let edited = chat::Message {
        body: Some("Meet at the lighthouse".into()),
        edited_at: Some(START),
        ..message(55, "theo")
    };
    app.hear(Server::Event {
        stream: "chat:c".into(),
        seq: 101,
        kind: "message".into(),
        data: Some(serde_json::to_value(&edited).unwrap()),
    });
    assert_eq!(app.talks.search().messages, [edited, old]);
    // All of that is the server's word already.
    assert!(!app.is_asked("chat.messages"));
}

#[test]
fn a_message_can_name_what_the_workspace_has() {
    let mut app = App::online();
    let role = |name: &str, mentionable: bool| {
        json!({"id": name, "name": name, "color": null, "position": 1, "permissions": "0",
            "hoisted": false, "mentionable": mentionable})
    };
    let mut workspace = fixtures::workspace(
        &[json!({"id": "teams", "name": "Teams", "position": 0})],
        &[fixtures::channel("general", "text", 0)],
    );
    let everyone = aulora_api::access::EVERYONE;
    workspace["roles"] = json!([
        role(everyone, true),
        role("design", true),
        role("quiet", false)
    ]);
    app.belongs(workspace);
    let readers = ["mira", "nina"].map(id);
    let asks = app.accounts.ask_names(app.number, readers.to_vec());
    app.carry(asks);
    let people = json!([
        fixtures::person("mira", "Mira Solen", None),
        fixtures::person("nina", "Nina Solberg", Some("Nina")),
    ]);
    app.answer("people.by_id", &people);

    let words = |list: &[(Id, String)]| -> Vec<String> {
        list.iter().map(|(_, name)| name.clone()).collect()
    };
    let names = nameable(app.lists(), Some(&readers), false);
    // Also oneself. The role that everyone has goes by another way.
    assert_eq!(words(&names.people), ["Mira Solen", "Nina"]);
    assert_eq!(words(&names.roles), ["design"]);
    assert_eq!(words(&names.channels), ["general"]);
    assert_eq!(words(&names.categories), ["Teams"]);
    assert!(!names.everyone && !names.here);
    assert!(
        nameable(app.lists(), Some(&[]), true).people.is_empty(),
        "nobody can read this"
    );
    assert_eq!(nameable(app.lists(), None, true).people.len(), 2);

    let mentions = chat::Mentions {
        users: vec![id("nina"), id("gone")],
        roles: vec![id("quiet")],
        channels: vec![id("general"), id("secret")],
        here: true,
        ..chat::Mentions::default()
    };
    let names = named(app.lists(), &mentions);
    assert_eq!(words(&names.people), ["Nina"]);
    assert_eq!(words(&names.roles), ["quiet"]);
    assert_eq!(words(&names.channels), ["general"]);
    assert!(names.categories.is_empty() && names.here && !names.everyone);
}

#[test]
fn lost_access_also_clears_what_isnt_open() {
    let mut app = App::online();
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.write("c", "a thought");
    app.call(|talks, accounts, now| talks.close(accounts, &id("c"), now));
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "chat:c".into();
    app.hear(Server::Closed { stream, error });
    app.restart();
    app.open("c");
    assert!(app.talk("c").messages().is_empty());
    assert_eq!(app.talk("c").draft(&Slot::Channel), "");
}

fn refusal(code: Code) -> Failure {
    Failure {
        code,
        message: "No.".into(),
        retry_after_ms: None,
    }
}

/// Channels that Mira may read.
fn readable(names: &[&str]) -> Vec<Value> {
    let may = Permissions::of(&[Permission::ViewChannel, Permission::ReadHistory]);
    let channel = |name: &&str| {
        let mut channel = fixtures::channel(name, "text", 0);
        channel["permissions"] = json!(may.bits().to_string());
        channel
    };
    names.iter().map(channel).collect()
}

#[test]
fn whoever_is_removed_from_a_closed_channel_gets_their_words_back() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
    let counts = ["c", "d"].map(|channel| {
        json!({"channel": channel, "read": 0, "unread": 0, "mentions": 0, "massMentions": 0,
            "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": 1})
    });
    app.answer("chat.unread", &json!(counts));
    for channel in ["d", "c"] {
        app.open(channel);
        app.has(channel, 100, window(1..=3, false, false));
    }
    app.write("d", "stays");
    app.close("d");
    app.send("c", "o1", "on its way");
    app.write("c", "a thought");
    app.with("c", |talk, now| {
        talk.typed(Slot::Thread(id("m1")), "me too".into(), now)
    });
    app.with("c", |talk, now| talk.start_edit(&id("m2"), now));
    app.with("c", |talk, now| {
        talk.typed(Slot::Edit(id("m2")), "better".into(), now)
    });
    app.close("c");
    app.says.clear();
    // Nobody follows the channel itself, so only this says it.
    app.denies("activity:c");
    assert_eq!(
        app.rescued(),
        ["a thought", "better", "me too", "on its way"]
    );
    assert!(app.talks.unsent().is_empty());
    app.says.clear();
    app.denies("activity:c");
    assert!(app.rescued().is_empty(), "only once");

    app.restart();
    assert_eq!(app.draft("c"), "");
    assert!(app.talk("c").messages().is_empty());
    assert_eq!(app.draft("d"), "stays");
    assert_eq!(app.talk("d").messages().len(), 3);
}

#[test]
fn a_channel_that_was_lost_while_the_app_was_closed_goes_with_the_list() {
    let mut app = App::online();
    for channel in ["c", "d", "e"] {
        app.open(channel);
        app.has(channel, 100, window(1..=3, false, false));
        app.write(channel, &format!("a thought about {channel}"));
    }
    app.starts_again();
    app.open("e");
    // The list comes in pages. Before the last one, a channel can only seem to be missing.
    let mut workspace = fixtures::workspace(&[], &readable(&["a"]));
    workspace["access"]["more"] = true.into();
    app.belongs(workspace);
    app.pass(5_000);
    assert!(app.rescued().is_empty());
    let last = fixtures::access(&readable(&["d"]), false);
    app.answer("access.channels", &last);
    app.pass(5_000);
    // One that is open hears it on its own stream.
    assert_eq!(app.rescued(), ["a thought about c"]);
    assert_eq!(app.draft("c"), "");
    assert!(app.talk("c").messages().is_empty());
    assert_eq!(app.draft("d"), "a thought about d");
    assert_eq!(app.draft("e"), "a thought about e");
}

#[test]
fn whoever_was_removed_while_the_app_was_closed_keeps_nothing_of_it() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c"])));
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.write("c", "a thought");
    app.starts_again();
    // Nobody follows the workspace now, so no stream of it ends.
    app.hear(Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: fixtures::user(false, &[], false),
    });
    assert_eq!(app.rescued(), ["a thought"]);
    app.restart();
    assert_eq!(app.draft("c"), "");
    assert!(app.talk("c").messages().is_empty());
}

/// The list of channels after a change of rights.
fn rights(seq: i64, channels: &[&str]) -> Server {
    Server::Event {
        stream: "workspace".into(),
        seq,
        kind: "access".into(),
        data: Some(fixtures::access(&readable(channels), false)),
    }
}

impl App {
    /// How often conversation `c` was asked for.
    fn asks_for_c(&self) -> usize {
        let asks = |frame: &&Value| frame["type"] == "subscribe" && frame["stream"] == "chat:c";
        self.frames.iter().filter(asks).count()
    }
}

#[test]
fn a_conversation_on_screen_is_back_with_its_channel() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.with("c", |talk, now| talk.look(1, Place::Channel, Some(3), now));
    app.with("c", |talk, now| talk.open_thread(id("m1"), now));
    app.denies("chat:c");
    app.hear(rights(2, &["d"]));
    app.pass(60_000);
    assert!(app.talk("c").is_closed());
    let before = app.asks_for_c();
    app.asked.clear();
    app.hear(rights(3, &["c", "d"]));
    assert_eq!(app.asks_for_c(), before + 1);
    // Not before the server says so.
    assert!(app.talk("c").is_closed());
    app.has("c", 200, window(1..=5, false, false));
    assert!(!app.talk("c").is_closed());
    assert_eq!(app.talk("c").messages().len(), 5);
    assert!(app.talk("c").thread(&id("m1")).is_some() && app.is_asked("chat.thread"));
    // The view still looks at it, and has said so only once.
    app.says.clear();
    app.hear(Server::Event {
        stream: "chat:c".into(),
        seq: 201,
        kind: "message".into(),
        data: Some(serde_json::to_value(message(6, "theo")).unwrap()),
    });
    assert!(app.says.iter().any(|say| matches!(say, Say::Speak(_))));
}

#[test]
fn a_stream_that_ends_after_the_channel_is_back_is_asked_for_again() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.hear(rights(2, &["d"]));
    app.hear(rights(3, &["c", "d"]));
    app.denies("chat:c");
    let before = app.asks_for_c();
    app.pass(4_000);
    assert_eq!(app.asks_for_c(), before);
    app.pass(1_000);
    assert_eq!(app.asks_for_c(), before + 1);
    // Refused again, it waits for longer.
    app.denies("chat:c");
    app.pass(9_000);
    assert_eq!(app.asks_for_c(), before + 1);
    app.pass(1_000);
    assert_eq!(app.asks_for_c(), before + 2);
    app.has("c", 200, window(1..=5, false, false));
    assert_eq!(app.talk("c").messages().len(), 5);
    app.pass(600_000);
    assert!(!app.talk("c").is_closed());
}

#[test]
fn a_group_that_someone_has_left_goes_from_the_device() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &[]));
    let mut group = readable(&["g"]).remove(0);
    group["kind"] = json!("group_dm");
    let rights = group["permissions"].clone();
    let event = |seq, kind: &str, data| Server::Event {
        stream: "user:mira".into(),
        seq,
        kind: kind.into(),
        data: Some(data),
    };
    app.hear(event(2, "direct", group));
    app.open("g");
    app.has("g", 100, window(1..=3, false, false));
    app.write("g", "a thought");
    app.close("g");
    app.says.clear();
    // The rights come first, and say nothing of conversations.
    let mut access = fixtures::access(&[], false);
    access["me"]["permissions"] = rights;
    app.hear(event(3, "access", access));
    app.pass(5_000);
    assert!(app.rescued().is_empty());
    app.hear(event(4, "own", fixtures::user(true, &[], false)));
    assert_eq!(app.rescued(), ["a thought"]);
    app.restart();
    assert_eq!(app.draft("g"), "");
    assert!(app.talk("g").messages().is_empty());
}

#[test]
fn whoever_loses_the_workspace_gets_the_words_of_closed_channels_too() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
    for channel in ["c", "d"] {
        app.open(channel);
        app.has(channel, 100, window(1..=3, false, false));
        app.write(channel, &format!("a thought about {channel}"));
    }
    app.close("c");
    app.says.clear();
    app.denies("workspace");
    assert_eq!(app.rescued(), ["a thought about c"]);
    app.says.clear();
    app.denies("chat:d");
    assert_eq!(app.rescued(), ["a thought about d"]);
    app.restart();
    assert_eq!((app.draft("c"), app.draft("d")), Default::default());
}

#[test]
fn what_couldnt_be_written_is_said_and_tried_again() {
    let mut app = App::online();
    app.open("c");
    app.write("c", "a thought");
    app.says.clear();
    app.is_full.store(true, Relaxed);
    app.write("c", "a thought that");
    app.write("c", "a thought that goes on");
    let tells = |app: &App| {
        let tells = app.says.iter().filter(|say| matches!(say, Say::Tell(_)));
        tells.count()
    };
    assert_eq!(tells(&app), 1, "not with every key");
    assert!(app.talks.trouble().is_some_and(|why| why.contains("full")));
    assert!(app.talks.is_busy(), "the app asks before it ends");
    // It is there for the next view, although the store has an older one.
    app.close("c");
    assert_eq!(app.draft("c"), "a thought that goes on");
    app.pass(20_000);
    assert_eq!(tells(&app), 1);

    app.is_full.store(false, Relaxed);
    app.pass(5_000);
    assert_eq!((tells(&app), app.talks.trouble()), (2, None));
    assert!(!app.talks.is_busy());
    app.restart();
    assert_eq!(app.draft("c"), "a thought that goes on");

    // Whoever leaves the app doesn't wait for the next try. The system can end it before that.
    app.is_full.store(true, Relaxed);
    app.write("c", "the last word");
    app.is_full.store(false, Relaxed);
    app.call(|talks, _, now| talks.write_again(now));
    app.restart();
    assert_eq!(app.draft("c"), "the last word");

    // What was sent meanwhile doesn't come back as a draft.
    app.is_full.store(true, Relaxed);
    app.write("c", "and so it goes");
    app.is_full.store(false, Relaxed);
    app.send("c", "o1", "and so it goes");
    app.pass(20_000);
    app.restart();
    assert_eq!((app.draft("c").as_str(), app.waits()), ("", vec!["o1"]));
}

const DAY: u64 = 24 * 60 * 60 * 1000;

#[test]
fn a_draft_that_couldnt_be_read_isnt_lost_for_a_new_one() {
    let mut app = App::online();
    app.open("c");
    app.write("c", "the old one");
    app.cut();
    app.time.0.fetch_add(15 * DAY, Relaxed);
    app.restart();
    // The device was offline so long that nothing in the store can be read.
    assert_eq!(app.draft("c"), "");
    app.write("c", "the new one");
    assert!(
        app.talks
            .trouble()
            .is_some_and(|why| why.contains("offline"))
    );
    app.reconnect(START + 1);
    // Both are in the field, and so nobody has to be told of it.
    assert_eq!(app.draft("c"), "the old one the new one");
    assert!(app.rescued().is_empty());
    assert_eq!(app.talks.trouble(), None);
    app.restart();
    assert_eq!(app.draft("c"), "the old one the new one");

    // The same if its view is closed before the server says yes.
    app.cut();
    app.time.0.fetch_add(15 * DAY, Relaxed);
    app.restart();
    app.write_after(" and more");
    app.close("c");
    app.reconnect(START + 2);
    app.restart();
    assert_eq!(app.draft("c"), "the old one the new one  and more");
}

/// The disk answers again before anybody has asked it once more for what it couldn't read.
#[test]
fn whoever_leaves_right_after_the_disk_is_back_keeps_older_and_newer_words() {
    let mut app = App::online();
    app.open("c");
    app.write("c", "the old one");
    app.restart();
    app.is_unreadable.store(true, Relaxed);
    app.open("c");
    app.is_unreadable.store(false, Relaxed);
    app.write("c", "the new one");
    let there = |app: &App| app.store.draft("chat:c", "").unwrap().text;
    assert_eq!(there(&app), "the old one", "nothing is written over it");
    // The store was given nothing, so it can't know. Whoever ends the app has to ask here.
    assert!(app.talks.unwritten_mark().is_some());
    assert_eq!(app.talks.unwritten_words(), ["the new one"]);
    app.call(|talks, _, now| talks.write_again(now));
    assert_eq!(there(&app), "the old one the new one");
    assert_eq!(app.talks.unwritten_mark(), None);
}

impl App {
    /// Somebody types in conversation `c` without seeing what is there.
    fn write_after(&mut self, text: &str) {
        assert_eq!(self.draft("c"), "");
        self.write("c", text);
    }

    fn tells(&self, what: &str) -> usize {
        let says = |say: &&Say| matches!(say, Say::Tell(words) if words.contains(what));
        self.says.iter().filter(says).count()
    }

    /// Conversation `c` with this draft, and then its channel is gone while the disk doesn't answer.
    fn loses_c_unread() -> Self {
        let mut app = Self::online();
        app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
        app.open("c");
        app.has("c", 100, window(1..=3, false, false));
        app.write("c", "a thought");
        app.close("c");
        app.says.clear();
        app.is_unreadable.store(true, Relaxed);
        app.denies("chat:c");
        app.hear(rights(2, &["d"]));
        app
    }
}

#[test]
fn words_that_cant_be_read_at_first_are_looked_for_again_before_they_go() {
    let mut app = App::loses_c_unread();
    assert!(app.rescued().is_empty());
    app.is_unreadable.store(false, Relaxed);
    // What others wrote has gone already.
    assert_eq!(Shelf::default().open(&app.store, &id("c")), None);
    app.pass(5_000);
    assert_eq!(app.rescued(), ["a thought"]);
    assert_eq!(app.tells("couldn’t read"), 0);
    app.pass(60_000);
    app.restart();
    assert_eq!(app.draft("c"), "");
    assert!(app.talk("c").messages().is_empty());
}

#[test]
fn words_that_nobody_can_read_go_in_the_end_and_that_is_said() {
    let mut app = App::loses_c_unread();
    app.pass(14_000);
    assert_eq!(app.tells("couldn’t read"), 0, "it is tried again");
    app.pass(60_000);
    assert_eq!(app.tells("couldn’t read"), 1);
    app.is_unreadable.store(false, Relaxed);
    app.restart();
    assert_eq!(app.draft("c"), "");
    assert!(app.talk("c").messages().is_empty());
}

#[test]
fn whoever_has_a_channel_back_meanwhile_finds_their_words_where_they_were() {
    let mut app = App::loses_c_unread();
    app.hear(rights(3, &["c", "d"]));
    app.is_unreadable.store(false, Relaxed);
    app.pass(60_000);
    assert!(app.rescued().is_empty());
    assert_eq!(app.draft("c"), "a thought");
}

#[test]
fn an_open_conversation_hands_back_the_draft_of_a_closed_thread_too() {
    let mut app = App::online();
    app.belongs(fixtures::workspace(&[], &readable(&["c", "d"])));
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.with("c", |talk, now| talk.open_thread(id("m1"), now));
    app.with("c", |talk, now| {
        talk.typed(Slot::Thread(id("m1")), "me too".into(), now)
    });
    app.close("c");
    app.open("c");
    app.write("c", "a thought");
    app.says.clear();
    app.denies("chat:c");
    // Each once.
    assert_eq!(app.rescued(), ["a thought", "me too"]);
}

#[test]
fn a_damaged_draft_is_said_once_and_a_new_one_can_be_saved() {
    let mut app = App::online();
    app.open("c");
    app.write("c", "a thought");
    app.restart();
    app.is_rotten.store(true, Relaxed);
    app.open("c");
    assert_eq!(app.tells("is damaged"), 1);
    assert_eq!(app.talk("c").draft(&Slot::Channel), "");
    app.write("c", "another one");
    assert_eq!(app.talks.trouble(), None);
    app.restart();
    assert_eq!(app.draft("c"), "another one");
    assert_eq!(app.tells("is damaged"), 0);
}

/// The connection is replaced every half day, although it works, and only a welcome renews the
/// lease of the store. That is shorter than its two weeks.
#[test]
fn whoever_stays_online_for_weeks_can_read_and_save_all_the_time() {
    let mut app = App::online();
    app.open("c");
    for half_day in 1..=30 {
        app.time.0.fetch_add(DAY / 2, Relaxed);
        // The server answers all the time.
        app.hear(Server::Pong);
        let old = app.socket;
        let timer = app.retry.take().unwrap();
        app.happens(Event::Woke(timer));
        assert_ne!(app.socket, old);
        app.welcome(START + half_day);
    }
    app.write("c", "a thought");
    assert_eq!(app.talks.trouble(), None);

    // The computer sleeps for longer than that. When it wakes up, the old connection is still
    // there, as far as anybody here knows, and that alone opens nothing.
    app.time.0.fetch_add(15 * DAY, Relaxed);
    app.restart();
    assert_eq!(app.draft("c"), "");
    let timer = app.retry.take().unwrap();
    app.happens(Event::Woke(timer));
    assert_eq!(app.draft("c"), "");
    app.reconnect(START + 31);
    assert_eq!(app.draft("c"), "a thought");
}

#[test]
fn a_change_of_another_feature_survives_a_restart_too() {
    let mut app = App::new();
    let posting = |op: &str| Posting {
        id: id(op),
        stream: "board:b1".into(),
        name: "boards.rename".into(),
        args: json!({"name": "Launch"}),
        draft: None,
        words: None,
        keeps: None,
    };
    app.call(|talks, _, now| talks.post(posting("p1"), now));
    let result = Ok(());
    assert!(app.says.contains(&Say::Written {
        id: id("p1"),
        result
    }));
    app.restart();
    assert_eq!(app.talks.posted()[0].id, id("p1"));
    assert!(app.talks.unsent().is_empty(), "it is no message");
    app.welcome(START);
    assert_eq!(app.left("boards.rename"), ["p1"]);
    // Messages don't wait for it, and the next one of its stream does.
    app.open("c");
    app.has("c", 100, window(1..=3, false, false));
    app.send("c", "o1", "hello");
    app.call(|talks, _, now| talks.post(posting("p2"), now));
    assert_eq!(app.left("chat.send"), ["o1"]);
    assert_eq!(app.left("boards.rename"), ["p1"]);
    let op = id("p1");
    let error = Failure {
        code: Code::Denied,
        message: "Not yours.".into(),
        retry_after_ms: None,
    };
    app.hear(Server::Failed { op, error });
    let posted = app.talks.posted();
    assert_eq!(posted[0].failed.as_deref(), Some("Not yours."));
    assert_eq!(app.left("boards.rename"), ["p1", "p2"]);
    app.done("p2", Value::Null);
    app.call(|talks, accounts, now| talks.discard(accounts, id("p1"), now));
    assert!(app.talks.posted().is_empty());
}

#[test]
fn the_last_emojis_stay_on_this_device() {
    let mut app = App::online();
    let tone = aulora_client_emoji::Tone::ALL[0];
    app.call(|talks, _, now| talks.used("🎉", "party popper", now));
    app.call(|talks, _, now| talks.set_tone(Some(tone), now));
    assert!(app.says.contains(&Say::Recent));
    // The next start is slow, and someone chooses one before the store has answered.
    app.slow = true;
    app.restart();
    assert!(app.talks.recent().emojis().is_empty());
    app.call(|talks, _, now| talks.used("👀", "eyes", now));
    assert_eq!(app.talks.recent().emojis(), ["👀"], "it counts at once");
    app.slow = false;
    app.settle();
    assert_eq!(app.talks.recent().emojis(), ["👀", "🎉"]);
    assert_eq!(app.talks.recent().tone, Some(tone));
    assert_eq!(app.talks.recent().quick(2)[1], ("🎉", "party popper"));
    app.restart();
    assert_eq!(app.talks.recent().emojis(), ["👀", "🎉"]);
}

impl App {
    /// Mira answers in the thread of `m1`, and wants it in the channel too.
    fn reply(&mut self, own: &str, copy: &str) {
        let slot = Slot::Thread(id("m1"));
        self.with("c", |talk, now| talk.open_thread(id("m1"), now));
        self.with("c", |talk, now| {
            talk.typed(slot.clone(), "both".into(), now)
        });
        self.with("c", |talk, now| {
            let copy = Some(id(copy));
            talk.send(&slot, id(own), copy, &Names::default(), now)
                .unwrap()
        });
    }
}

#[test]
fn a_reply_goes_to_the_channel_once_the_server_has_it() {
    let mut app = App::in_c();
    app.reply("o1", "o2");
    assert_eq!(
        (app.left("chat.send"), app.waits()),
        (vec!["o1"], vec!["o1"])
    );
    // The thread is gone meanwhile.
    let refuse = |app: &mut App, op: &str| {
        let error = Failure {
            code: Code::NotFound,
            message: "Not here.".into(),
            retry_after_ms: None,
        };
        app.hear(Server::Failed { op: id(op), error });
    };
    refuse(&mut app, "o1");
    assert_eq!(
        (app.left("chat.send"), app.waits()),
        (vec!["o1"], vec!["o1"])
    );
    app.call(|talks, accounts, now| talks.retry(accounts, id("o1"), id("o3"), now));
    app.arrived("o3");
    assert_eq!(app.waits(), ["o2"]);
    let sent = app.calls("chat.send");
    assert_eq!(sent.last().unwrap()["op"], "o2");
    let args = &sent.last().unwrap()["args"];
    assert_eq!(
        (&args["body"], &args["thread"]),
        (&json!("both"), &Value::Null)
    );
    // That one can fail by itself.
    refuse(&mut app, "o2");
    assert!(app.talks.unsent()[0].failed.is_some());
}

/// Both messages have the file, and the second one has no upload of its own.
#[test]
fn a_reply_with_a_file_takes_it_to_the_channel_too() {
    let mut app = App::in_c();
    let slot = Slot::Thread(id("m1"));
    let mut file = None;
    app.call(|talks, accounts, now| {
        let name = "tiles.png".into();
        let (added, step) = talks.add(accounts, &id("c"), &slot, name, now);
        file = added;
        step
    });
    app.reply("o1", "o2");
    assert!(app.calls("chat.send").is_empty());
    app.pick(file.unwrap(), "copy-1");
    app.arrives("a1");
    app.arrived("o1");
    let sent = app.calls("chat.send");
    let files = |at: usize| &sent[at]["args"]["attachments"];
    assert_eq!((files(0), files(1)), (&json!(["a1"]), &json!(["a1"])));
    assert_eq!(sent[1]["op"], "o2");
    assert_eq!(app.frees, ["copy-1"]);
}

// Files.

/// One full part and a small one.
const SIZE: u64 = PART + 5;

fn picture(source: &str) -> Picked {
    Picked {
        source: source.into(),
        name: "tiles.png".into(),
        mime: "image/png".into(),
        size: SIZE,
        modified: Some(1),
        dimensions: None,
        thumbnail_size: None,
    }
}

fn about(url: &str) -> Value {
    json!([{"id": "a1", "uploader": "theo", "size": SIZE, "name": "tiles.png",
        "mime": "image/png", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": url, "thumbnailUrl": null}])
}

impl App {
    /// Conversation `c`, with nothing in it.
    fn in_c() -> Self {
        let mut this = Self::online();
        this.open("c");
        this.has("c", 100, window(1..=1, false, false));
        this
    }

    fn add(&mut self, name: &str) -> u64 {
        let mut file = None;
        self.call(|talks, accounts, now| {
            let (added, step) = talks.add(accounts, &id("c"), &Slot::Channel, name.into(), now);
            file = added;
            step
        });
        file.unwrap()
    }

    fn pick(&mut self, file: u64, source: &str) {
        self.call(|talks, accounts, now| talks.picked(accounts, file, picture(source), now));
    }

    fn added(&self) -> Vec<Added> {
        self.talks.added(&id("c"), &Slot::Channel)
    }

    /// The whole frames of the operations with this name.
    fn calls(&self, name: &str) -> Vec<&Value> {
        let own = self.frames.iter().filter(|frame| frame["name"] == name);
        own.collect()
    }

    /// The server takes the last operation with this name.
    fn takes(&mut self, name: &str, output: Value) {
        let last = self.calls(name).last().map(|frame| frame["op"].clone());
        let op = last.unwrap_or_else(|| panic!("no {name} in {:?}", self.frames));
        self.done(op.as_str().unwrap(), output);
    }

    fn starts(&mut self, upload: &str) {
        let started = json!({"id": upload, "partSize": PART, "parts": 2});
        self.takes("attachments.start", started);
    }

    /// Reads whatever is wanted, and hands it in.
    fn read_all(&mut self) {
        for read in std::mem::take(&mut self.reads) {
            let length = usize::try_from(read.bytes.end - read.bytes.start).unwrap();
            let bytes = Some(Bytes(vec![7; length]));
            self.call(|talks, accounts, now| talks.read(accounts, &read, bytes, now));
        }
    }

    /// The server answers every part that is on its way.
    fn answer_parts(&mut self, status: u16) {
        for (ticket, ..) in std::mem::take(&mut self.puts) {
            let body = String::new();
            self.happens(Event::Replied {
                ticket,
                reply: Some(Reply { status, body }),
                refused: None,
            });
        }
    }

    /// Everything about the file that is on its way.
    fn arrives(&mut self, upload: &str) {
        self.starts(upload);
        self.read_all();
        self.answer_parts(204);
        self.takes("attachments.finish", json!(upload));
    }

    /// The app ends and starts again, with another connection.
    fn starts_again(&mut self) {
        self.cut();
        self.restart();
        self.reads.clear();
        self.puts.clear();
        self.reconnect(START + 1);
    }

    fn fetched(&mut self, status: u16, bytes: Vec<u8>) {
        let (ticket, ..) = self.fetches.pop().unwrap();
        let bytes = Some(Bytes(bytes));
        self.happens(Event::Fetched {
            ticket,
            status,
            bytes,
        });
    }
}

#[test]
fn a_message_waits_for_its_files_and_later_ones_go_ahead() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    assert_eq!(app.added()[0].going, Going::Preparing);
    // The app is still copying it, and the person has sent the message already.
    app.send("c", "o1", "Look");
    assert_eq!(app.talk("c").draft(&Slot::Channel), "");
    assert!(app.added().is_empty() && app.calls("chat.send").is_empty());
    let waits = &app.talks.unsent()[0];
    assert_eq!(
        (waits.message.body.as_str(), &waits.failed),
        ("Look", &None)
    );
    assert_eq!(app.talks.waits_for(&id("o1"))[0].file, file);
    assert!(app.talks.is_busy());

    app.send("c", "o2", "Meanwhile");
    assert_eq!(app.calls("chat.send")[0]["op"], "o2");
    assert_eq!(app.waits(), ["o2", "o1"], "it stays at the end");
    app.arrived("o2");

    app.pick(file, "copy-1");
    let start = &app.calls("attachments.start")[0]["args"];
    assert_eq!(start["place"], json!({"kind": "channel", "id": "c"}));
    assert_eq!(start["size"], SIZE);
    app.starts("a1");
    let parts: Vec<_> = app.reads.iter().map(|read| read.bytes.clone()).collect();
    assert_eq!(parts, [0..PART, PART..SIZE]);
    assert!(app.reads.iter().all(|read| read.source == "copy-1"));
    app.read_all();
    assert_eq!(app.puts[1].1, "/v2/attachments/a1/original/1");
    assert_eq!(app.puts[1].2, 5);
    app.answer_parts(204);
    let sent = Going::Sending {
        done: SIZE,
        all: SIZE,
        waits: false,
    };
    assert_eq!(app.talks.waits_for(&id("o1"))[0].going, sent);
    assert_eq!(app.calls("chat.send").len(), 1);
    app.takes("attachments.finish", json!("a1"));
    let message = app.calls("chat.send")[1].clone();
    assert_eq!(message["op"], "o1");
    assert_eq!(message["args"]["attachments"], json!(["a1"]));
    // The server can still give the file up before it has the message.
    assert!(app.frees.is_empty() && app.talks.waits_for(&id("o1")).is_empty());
    assert_eq!(app.waits(), ["o1"]);
    app.arrived("o1");
    assert_eq!(app.frees, ["copy-1"]);
    assert!(app.talks.unsent().is_empty() && !app.talks.is_busy());
}

#[test]
fn an_upload_and_its_message_go_on_after_a_restart() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.starts("a1");
    app.read_all();
    // Only the first part arrives.
    app.puts.truncate(1);
    app.answer_parts(204);
    // Files need no words.
    app.send("c", "o1", "");
    app.starts_again();
    assert_eq!(app.talks.sources().collect::<Vec<_>>(), ["copy-1"]);
    assert!(app.says.contains(&Say::Sources));
    app.open("c");
    assert_eq!(app.talks.unsent()[0].id, id("o1"));
    // What the server has counts, whatever was written down here.
    let progress = json!({"finished": false, "original": [0], "thumbnail": []});
    app.answer("attachments.progress", &progress);
    assert_eq!(app.reads.len(), 1);
    assert_eq!(app.reads[0].bytes, PART..SIZE);
    app.read_all();
    app.answer_parts(204);
    app.takes("attachments.finish", json!("a1"));
    let message = &app.calls("chat.send")[0];
    assert_eq!(message["op"], "o1");
    assert_eq!(message["args"]["attachments"], json!(["a1"]));
}

#[test]
fn a_file_that_was_being_prepared_when_the_app_ended_is_lost() {
    let mut app = App::in_c();
    for (message, name) in [("o1", "tiles.png"), ("o2", "map.pdf"), ("o3", "plan.txt")] {
        app.add(name);
        app.send("c", message, "Look");
    }
    app.starts_again();
    let failed = |app: &App, at: usize| app.talks.unsent()[at].failed.clone();
    let why = failed(&app, 0).unwrap();
    assert!(why.starts_with("tiles.png: "), "{why}");
    assert!(app.calls("chat.send").is_empty());
    let lost = |app: &App, message: &str| app.talks.waits_for(&id(message))[0].file;

    // Without it.
    let file = lost(&app, "o1");
    app.call(|talks, accounts, now| talks.remove(accounts, file, now));
    let message = &app.calls("chat.send")[0];
    assert_eq!(message["op"], "o1");
    assert_eq!(message["args"]["attachments"], json!([]));
    app.arrived("o1");
    // Chosen again.
    let file = lost(&app, "o2");
    app.pick(file, "copy-2");
    app.arrives("a2");
    let message = &app.calls("chat.send")[1];
    assert_eq!(message["args"]["attachments"], json!(["a2"]));
    app.arrived("o2");
    // Or not at all.
    app.call(|talks, accounts, now| talks.discard(accounts, id("o3"), now));
    assert!(app.talks.unsent().is_empty());
    app.restart();
    assert!(app.talks.unsent().is_empty());
}

#[test]
fn a_file_that_cant_be_read_says_so_and_can_be_tried_again() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.starts("a1");
    let read = app.reads.remove(0);
    app.call(|talks, accounts, now| talks.read(accounts, &read, None, now));
    assert!(matches!(app.added()[0].going, Going::Failed(_)));
    assert_eq!(app.calls("attachments.discard")[0]["args"]["id"], "a1");
    // What was read for the old one is too late.
    let late = app.reads.remove(0);
    let bytes = || Some(Bytes(vec![7; 5]));
    app.call(|talks, accounts, now| talks.read(accounts, &late, bytes(), now));
    assert!(app.puts.is_empty());
    app.call(|talks, accounts, now| talks.send_again(accounts, file, now));
    app.arrives("a2");
    assert_eq!(app.added()[0].going, Going::There);

    // It is only attached so far, and somebody changes their mind.
    app.call(|talks, accounts, now| talks.remove(accounts, file, now));
    assert_eq!(app.calls("attachments.discard")[1]["args"]["id"], "a2");
    assert_eq!(app.frees, ["copy-1"]);
    let sent = app.talk("c").draft(&Slot::Channel).is_empty();
    assert!(sent && app.added().is_empty() && !app.talks.is_busy());
}

impl App {
    /// A photo that may say where it was taken.
    fn asks(&mut self) -> u64 {
        let file = self.add("lake.dng");
        self.call(|talks, accounts, now| talks.ask_about(accounts, file, picture("copy-1"), now));
        assert_eq!(self.added()[0].going, Going::Asks);
        file
    }

    /// Someone presses Send.
    fn press_send(&mut self) -> Pressed {
        let mut pressed = None;
        self.call(|talks, accounts, now| {
            let (means, step) = talks.press_send(accounts, &id("c"), &Slot::Channel, now);
            pressed = Some(means);
            step
        });
        pressed.unwrap()
    }

    fn is_wanted(&self) -> bool {
        self.talks.is_wanted(&id("c"), &Slot::Channel)
    }

    /// Whether the app has to send it now.
    fn has_to_send(&mut self) -> bool {
        let sends = |say: &Say| {
            matches!(
                say,
                Say::Send {
                    slot: Slot::Channel,
                    ..
                }
            )
        };
        std::mem::take(&mut self.says).iter().any(sends)
    }
}

#[test]
fn a_message_waits_for_the_answer_about_its_photo_also_after_a_restart() {
    let mut app = App::in_c();
    app.write("c", "the lake");
    assert_eq!(app.press_send(), Pressed::Send, "nothing is in the way");
    let file = app.asks();
    assert_eq!(app.press_send(), Pressed::Asks(file));
    assert!(app.is_wanted() && !app.has_to_send());
    assert_eq!(app.talk("c").draft(&Slot::Channel), "the lake");
    assert!(!app.talks.is_busy(), "it waits for the person");
    app.starts_again();
    app.open("c");
    assert!(app.is_wanted() && !app.has_to_send());
    assert!(app.calls("attachments.start").is_empty());
    let file = app.added()[0].file;
    app.call(|talks, accounts, now| talks.send_anyway(accounts, file, now));
    assert!(app.has_to_send() && !app.is_wanted());
    app.send("c", "o1", "the lake");
    app.arrives("a1");
    let message = &app.calls("chat.send")[0]["args"];
    assert_eq!(message["body"], "the lake");
    assert_eq!(message["attachments"], json!(["a1"]));
}

#[test]
fn an_answer_can_come_before_the_conversation_is_open_again() {
    let mut app = App::in_c();
    app.write("c", "the lake");
    app.asks();
    app.press_send();
    app.starts_again();
    let file = app.added()[0].file;
    app.call(|talks, accounts, now| talks.send_anyway(accounts, file, now));
    assert!(!app.has_to_send(), "nobody could send it");
    // It opens, and its draft is still on the way.
    app.slow = true;
    app.open("c");
    assert!(!app.has_to_send());
    app.slow = false;
    app.settle();
    assert_eq!(app.talk("c").draft(&Slot::Channel), "the lake");
    assert!(app.has_to_send());
    app.call(|talks, accounts, now| talks.pause(accounts, now));
    assert!(!app.has_to_send(), "only once");
}

#[test]
fn a_message_stays_if_someone_goes_on_writing_or_takes_it_back() {
    // They change the text, press Send again, or press Escape on the question.
    for how in ["writes", "presses", "escapes"] {
        let mut app = App::in_c();
        let file = app.asks();
        app.write("c", "the lake");
        assert_eq!(app.press_send(), Pressed::Asks(file));
        assert!(app.is_wanted());
        match how {
            "writes" => app.write("c", "the lake at"),
            "presses" => assert_eq!(app.press_send(), Pressed::TakenBack),
            _ => app.call(|talks, accounts, now| {
                talks.take_back(accounts, &id("c"), &Slot::Channel, now)
            }),
        }
        assert!(!app.is_wanted(), "{how}");
        assert_eq!(
            app.added()[0].going,
            Going::Asks,
            "the question is still there"
        );
        // The next press is a first one again, with the text as it is now.
        assert_eq!(app.press_send(), Pressed::Asks(file));
        assert!(app.is_wanted());
        app.write("c", "the lake at noon");
        app.call(|talks, accounts, now| talks.send_anyway(accounts, file, now));
        assert!(!app.has_to_send(), "{how}");
        assert_eq!(app.talk("c").draft(&Slot::Channel), "the lake at noon");
        assert_eq!(app.press_send(), Pressed::Send);
    }
}

#[test]
fn without_the_photo_a_message_goes_only_if_something_is_left() {
    for (text, goes) in [("the lake", true), ("", false)] {
        let mut app = App::in_c();
        app.write("c", text);
        let file = app.asks();
        app.press_send();
        app.call(|talks, accounts, now| talks.remove(accounts, file, now));
        assert_eq!(app.has_to_send(), goes, "{text:?}");
        assert_eq!(app.frees, ["copy-1"]);
        assert!(app.calls("attachments.start").is_empty());
    }
}

#[test]
fn a_question_can_come_after_its_message_was_sent() {
    let mut app = App::in_c();
    let file = app.add("lake.dng");
    app.send("c", "o1", "the lake");
    app.call(|talks, accounts, now| talks.ask_about(accounts, file, picture("copy-1"), now));
    assert_eq!(app.talks.waits_for(&id("o1"))[0].going, Going::Asks);
    assert!(app.talks.unsent()[0].failed.is_none() && !app.talks.is_busy());
    // The next message has nothing to do with it.
    app.write("c", "and");
    assert_eq!(app.press_send(), Pressed::Send);
    app.call(|talks, accounts, now| talks.send_anyway(accounts, file, now));
    app.arrives("a1");
    let message = &app.calls("chat.send")[0];
    assert_eq!(message["op"], "o1");
}

#[test]
fn a_rest_is_no_failure() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.starts("a1");
    app.read_all();
    app.says.clear();
    app.call(|talks, accounts, now| talks.pause(accounts, now));
    assert!(app.says.contains(&Say::Rested));
    // The system cuts what is on its way.
    app.answer_parts(503);
    app.pass(120_000);
    assert!(app.reads.is_empty() && app.puts.is_empty());
    let sending = |app: &App| match app.added()[0].going {
        Going::Sending { waits, .. } => waits,
        _ => panic!("it failed"),
    };
    assert!(sending(&app));
    app.call(|talks, accounts, now| talks.go_on(accounts, now));
    assert_eq!(app.reads.len(), 2, "both again, and at once");
    assert!(!sending(&app));
}

#[test]
fn an_upload_that_the_server_gave_up_begins_again_by_itself() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.arrives("a1");
    // Finished, and then nobody was online for more than a day.
    app.cut();
    app.send("c", "o1", "Look");
    app.pass(25 * 60 * 60 * 1000);
    app.frames.clear();
    app.reconnect(START + 1);
    assert!(app.calls("chat.send").is_empty(), "its file is gone there");
    app.arrives("a2");
    let message = &app.calls("chat.send")[0];
    assert_eq!(message["args"]["attachments"], json!(["a2"]));
}

#[test]
fn an_answer_from_before_a_loss_says_nothing_of_a_file() {
    let url = "/v2/attachments/content/t1";
    // Without access the server leaves it out, and with access it is there.
    for old in [json!([]), about(url)] {
        let mut app = App::in_c();
        let asks = |app: &mut App| {
            let ids = vec![id("a1")];
            app.call(|talks, accounts, now| talks.describe(accounts, &id("c"), ids, now));
        };
        asks(&mut app);
        let (late, path) = app.asked.pop().unwrap();
        assert!(path.ends_with("attachments.get"));
        app.denies("chat:c");
        // They have the channel back by now.
        asks(&mut app);
        app.happens(Event::Replied {
            ticket: late,
            reply: Some(Reply {
                status: 200,
                body: old.to_string(),
            }),
            refused: None,
        });
        assert_eq!(app.talks.file(&id("a1")), About::Unknown);
        app.answer("attachments.get", &about(url));
        assert!(matches!(app.talks.file(&id("a1")), About::Here(_)));
    }
}

#[test]
fn a_download_comes_in_parts_and_asks_for_a_new_address() {
    let mut app = App::in_c();
    let ids = || vec![id("a1"), id("a9")];
    app.call(|talks, accounts, now| talks.describe(accounts, &id("c"), ids(), now));
    assert_eq!(app.talks.file(&id("a1")), About::Unknown);
    app.answer("attachments.get", &about("/v2/attachments/content/t1"));
    assert!(matches!(app.talks.file(&id("a1")), About::Here(it) if it.size == SIZE));
    assert_eq!(app.talks.file(&id("a9")), About::Gone);
    assert!(app.says.contains(&Say::Files(ids())));

    let mut load = 0;
    app.call(|talks, accounts, now| {
        let (number, step) = talks.load(accounts, &id("a1"), Variant::Original, now);
        load = number;
        step
    });
    assert_eq!(app.fetches[0].2, Some(0..PART));
    app.fetched(206, vec![7; usize::try_from(PART).unwrap()]);
    let first = app.parts.remove(0);
    assert_eq!((first.load, first.from, first.is_last), (load, 0, false));
    // A large file must not pile up while the last part is written.
    assert!(app.fetches.is_empty());
    app.call(|talks, accounts, now| talks.wrote(accounts, load, now));
    assert_eq!(app.fetches[0].2, Some(PART..SIZE));
    // The address has ended meanwhile.
    let gone = json!({"code": "not_found", "message": "Not there."}).to_string();
    app.fetched(404, gone.into_bytes());
    assert!(app.parts.is_empty());
    app.answer("attachments.get", &about("/v2/attachments/content/t2"));
    assert_eq!(app.fetches[0].1, "/v2/attachments/content/t2");
    app.fetched(206, vec![7; 5]);
    let last = app.parts.remove(0);
    assert_eq!((last.from, last.is_last), (PART, true));
    assert!(!app.talks.is_busy());

    // A player wants the end first. Then only the app knows when it has everything.
    app.call(|talks, accounts, now| {
        let (number, step) = talks.load(accounts, &id("a1"), Variant::Original, now);
        load = number;
        step
    });
    app.fetched(206, vec![7; usize::try_from(PART).unwrap()]);
    assert!(!app.parts.remove(0).is_last);
    app.call(|talks, accounts, now| talks.wrote_and_wants(accounts, load, PART, now));
    assert_eq!(app.fetches[0].2, Some(PART..SIZE));
    app.fetched(206, vec![7; 5]);
    let end = app.parts.remove(0);
    assert_eq!((end.from, end.is_last), (PART, false));
    app.call(|talks, accounts, now| talks.wrote_and_wants(accounts, load, 0, now));
    assert_eq!(app.fetches[0].2, Some(0..PART));
    app.fetched(206, vec![7; usize::try_from(PART).unwrap()]);
    let first = app.parts.remove(0);
    assert_eq!((first.from, first.is_last), (0, false));
    app.talks.stop(load);
    assert!(app.fetches.is_empty() && !app.talks.is_busy());

    // It isn't there any more.
    app.call(|talks, accounts, now| talks.load(accounts, &id("a1"), Variant::Original, now).1);
    let gone = json!({"code": "not_found", "message": "Not there."}).to_string();
    app.fetched(404, gone.into_bytes());
    app.answer("attachments.get", &json!([]));
    let end = app.parts.remove(0);
    assert!(end.bytes.is_err() && end.is_last);
    assert_eq!(app.talks.file(&id("a1")), About::Gone);
}

#[test]
fn a_picture_waits_for_a_busy_server_and_not_forever_for_a_broken_one() {
    let mut app = App::in_c();
    app.call(|talks, accounts, now| talks.describe(accounts, &id("c"), vec![id("a1")], now));
    app.answer("attachments.get", &about("/v2/attachments/content/t1"));
    let load = |app: &mut App| {
        app.call(|talks, accounts, now| talks.load(accounts, &id("a1"), Variant::Original, now).1);
    };
    // Its answer when nobody had a place in time.
    let busy = json!({"code": "unavailable", "message": "Busy.", "retryAfterMs": 2_000});
    load(&mut app);
    for _ in 0..12 {
        app.fetched(503, busy.to_string().into_bytes());
        assert!(app.fetches.is_empty(), "not at once");
        app.pass(8_000);
        assert_eq!(app.fetches.len(), 1);
    }
    app.fetched(206, vec![7; usize::try_from(PART).unwrap()]);
    assert!(app.parts.remove(0).bytes.is_ok());

    let broken = json!({"code": "unavailable", "message": "Broken."});
    load(&mut app);
    for _ in 0..4 {
        app.fetched(503, broken.to_string().into_bytes());
        app.pass(8_000);
    }
    assert!(app.parts.is_empty());
    app.fetched(503, broken.to_string().into_bytes());
    assert!(app.parts.remove(0).bytes.is_err());
}

#[test]
fn lost_access_takes_the_files_too_and_hands_the_words_back() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.send("c", "o1", "Look at this");
    app.call(|talks, accounts, now| talks.describe(accounts, &id("c"), vec![id("a1")], now));
    app.answer("attachments.get", &about("/v2/attachments/content/t1"));
    app.says.clear();
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "chat:c".into();
    app.hear(Server::Closed { stream, error });
    let words = app.says.iter().find_map(|say| match say {
        Say::Rescue { words, .. } => Some(words),
        _ => None,
    });
    assert_eq!(words.unwrap()[0].text, "Look at this");
    assert_eq!(app.frees, ["copy-1"]);
    assert_eq!(app.talks.file(&id("a1")), About::Unknown);
    assert!(app.talks.unsent().is_empty() && !app.talks.is_busy());
    app.restart();
    assert!(app.talks.sources().next().is_none());
}

#[test]
fn a_message_takes_only_so_many_files() {
    let mut app = App::in_c();
    for _ in 0..chat::MAX_ATTACHMENTS {
        app.add("tiles.png");
    }
    app.says.clear();
    app.call(|talks, accounts, now| {
        let name = "one more".into();
        let (file, step) = talks.add(accounts, &id("c"), &Slot::Channel, name, now);
        assert_eq!(file, None);
        step
    });
    assert!(matches!(&app.says[0], Say::Tell(why) if why.contains("10")));
    // The server said meanwhile how large one can be.
    let limits = json!({"maxBytes": 1024 * 1024, "partSize": PART, "maxThumbnail": 1});
    // It was asked once, for all of them.
    app.answer("attachments.limits", &limits);
    assert!(!app.is_asked("attachments.limits"));
    let file = app.added()[0].file;
    app.pick(file, "copy-1");
    assert!(matches!(&app.added()[0].going, Going::Failed(why) if why.contains("1 MB")));
    // An owner allows more, which counts from the answer on.
    app.call(|talks, accounts, now| talks.ask_largest(accounts, now));
    assert_eq!(app.talks.largest(), Some(1024 * 1024));
    let limits = json!({"maxBytes": 1024_u64.pow(3), "partSize": PART, "maxThumbnail": 1});
    app.answer("attachments.limits", &limits);
    assert_eq!(app.talks.largest(), Some(1024_u64.pow(3)));
    app.pick(file, "copy-2");
    assert!(!matches!(&app.added()[0].going, Going::Failed(_)));
}

#[test]
fn what_is_late_of_an_old_upload_doesnt_count_for_the_new_one() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.starts("a1");
    app.read_all();
    let late = app.puts.pop().unwrap();
    // The server has given it up, and says so to the first part.
    let gone = json!({"code": "not_found", "message": "Not there."}).to_string();
    let says = |ticket: u64| Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 404,
            body: gone.clone(),
        }),
        refused: None,
    };
    let (first, ..) = app.puts.pop().unwrap();
    app.happens(says(first));
    app.pass(2_000);
    app.starts("a2");
    app.happens(says(late.0));
    assert_eq!(app.calls("attachments.start").len(), 2, "not a third time");
    app.read_all();
    app.answer_parts(204);
    app.takes("attachments.finish", json!("a2"));
    assert_eq!(app.added()[0].going, Going::There);
}

#[test]
fn a_late_answer_about_files_leaves_the_next_draft_alone() {
    // Also if it has the same words again.
    for (next, kept) in [("another", "another"), ("Look", "Look"), ("", "")] {
        let mut app = App::in_c();
        app.add("tiles.png");
        app.slow = true;
        app.send("c", "o1", "Look");
        app.write("c", next);
        app.close("c");
        app.slow = false;
        app.settle();
        assert_eq!(app.waits(), ["o1"]);
        assert_eq!(app.draft("c"), kept);
        app.restart();
        assert_eq!(app.draft("c"), kept);
    }
}

#[test]
fn files_that_couldnt_be_stored_give_the_words_back_also_without_a_view() {
    for closes in [false, true] {
        let mut app = App::in_c();
        app.add("tiles.png");
        app.slow = true;
        app.send("c", "o1", "Look");
        app.write("c", "another");
        if closes {
            app.close("c");
        }
        app.says.clear();
        app.is_full.store(true, Relaxed);
        app.slow = false;
        app.settle();
        assert!(app.waits().is_empty());
        if closes {
            assert_eq!(app.rescued(), ["Look"]);
        } else {
            assert!(app.rescued().is_empty());
        }
        let draft = app.draft("c");
        assert_eq!(draft.contains("Look"), !closes, "{draft}");
        assert!(draft.contains("another"), "{draft}");
    }
}

#[test]
fn files_that_wait_are_there_after_a_long_time_offline() {
    let mut app = App::in_c();
    let file = app.add("tiles.png");
    app.pick(file, "copy-1");
    app.send("c", "o1", "Look");
    app.cut();
    app.time.0.fetch_add(15 * DAY, Relaxed);
    app.restart();
    // Nobody can read what is there. It must not look as if there was nothing.
    assert!(app.waits().is_empty() && app.talks.sources().next().is_none());
    app.open("c");
    app.add("map.pdf");
    app.says.clear();
    // A message with it can't be stored now, so it is none yet.
    app.send("c", "o2", "And this");
    assert!(app.waits().is_empty());
    assert_eq!(app.talk("c").draft(&Slot::Channel), "And this");
    assert_eq!(app.added().len(), 1);
    // The system stops the app, and doesn't wait for a store that takes nothing.
    app.call(|talks, accounts, now| talks.pause(accounts, now));
    assert!(app.says.contains(&Say::Rested));
    app.call(|talks, accounts, now| talks.go_on(accounts, now));

    app.reconnect(START + 1);
    assert_eq!(app.waits(), ["o1"]);
    assert_eq!(app.talks.sources().collect::<Vec<_>>(), ["copy-1"]);
    assert_eq!(app.added()[0].name, "map.pdf");
    app.starts_again();
    assert_eq!(app.waits(), ["o1"]);
    assert_eq!(app.talks.sources().collect::<Vec<_>>(), ["copy-1"]);
    assert_eq!(app.added()[0].name, "map.pdf");
    assert_eq!(app.draft("c"), "And this");
}

impl App {
    /// A message whose file is on the server, and nobody knows whether the message is.
    fn with_a_file_there() -> Self {
        let mut app = Self::in_c();
        let file = app.add("tiles.png");
        app.pick(file, "copy-1");
        app.send("c", "o1", "Look");
        app.arrives("a1");
        assert_eq!(app.left("chat.send"), ["o1"]);
        app
    }

    fn fails(&mut self, op: &str, code: Code) {
        let (op, error) = (id(op), refusal(code));
        self.hear(Server::Failed { op, error });
    }

    fn last_message(&self) -> &Value {
        self.calls("chat.send").pop().unwrap()
    }
}

#[test]
fn a_file_that_the_server_gave_up_goes_up_again_with_its_message() {
    for restarts in [false, true] {
        let mut app = App::with_a_file_there();
        app.cut();
        app.time.0.fetch_add(2 * DAY, Relaxed);
        if restarts {
            app.restart();
        }
        app.reconnect(START + 1);
        // It may have arrived, so nothing goes up before the server has said that it didn't.
        assert_eq!(
            app.calls("attachments.start").len(),
            1 - usize::from(restarts)
        );
        app.fails("o1", Code::NotFound);
        let new = app.waits()[0].to_owned();
        assert!(app.waits().len() == 1 && new != "o1");
        assert_eq!(app.talks.unsent()[0].failed, None);
        assert_eq!(app.talks.sources().collect::<Vec<_>>(), ["copy-1"]);
        app.arrives("a2");
        let message = app.last_message();
        assert_eq!(
            (&message["op"], &message["args"]["body"]),
            (&json!(new), &json!("Look"))
        );
        assert_eq!(message["args"]["attachments"], json!(["a2"]));
        app.arrived(&new);
        assert_eq!(app.frees, ["copy-1"]);
        assert!(app.talks.unsent().is_empty() && !app.talks.is_busy());
    }
}

#[test]
fn a_message_that_the_server_refused_for_another_reason_waits_for_the_person() {
    // Something else is gone, such as what it replies to.
    let mut app = App::with_a_file_there();
    app.fails("o1", Code::NotFound);
    assert_eq!(app.waits(), ["o1"]);
    assert!(app.talks.unsent()[0].failed.is_some());
    assert_eq!(app.calls("attachments.start").len(), 1);
    // They try it again. Nobody knows what was gone, so the file goes up again.
    app.call(|talks, accounts, now| talks.retry(accounts, id("o1"), id("o2"), now));
    assert_eq!(app.waits(), ["o2"]);
    app.arrives("a2");
    assert_eq!(app.last_message()["args"]["attachments"], json!(["a2"]));

    // The server has the file, and only didn't take the message.
    let mut app = App::with_a_file_there();
    app.cut();
    app.time.0.fetch_add(2 * DAY, Relaxed);
    app.reconnect(START + 1);
    app.fails("o1", Code::Denied);
    assert_eq!(app.waits(), ["o1"]);
    // Whoever gives it up needs its file no more.
    app.call(|talks, accounts, now| talks.discard(accounts, id("o1"), now));
    assert!(app.waits().is_empty());
    assert_eq!(app.frees, ["copy-1"]);
}

#[test]
fn a_conversation_that_isnt_on_this_device_says_so_and_comes_with_the_connection() {
    let mut app = App::new();
    // Until the disk has answered, nobody knows.
    app.slow = true;
    app.open("c");
    assert!(!app.talk("c").is_missing());
    app.slow = false;
    app.settle();
    assert!(app.talk("c").is_missing() && !app.talk("c").messages().is_loaded());

    app.welcome(START);
    let asks = app.frames.iter().any(|frame| frame["stream"] == "chat:c");
    assert!(asks, "{:?}", app.frames);
    app.has("c", 1, window(1..=2, false, false));
    assert!(!app.talk("c").is_missing());
    assert_eq!(app.talk("c").messages().len(), 2);

    // The next start finds it on the disk, also without a connection.
    app.cut();
    app.restart();
    app.open("c");
    assert!(!app.talk("c").is_missing() && app.talk("c").messages().is_loaded());
}
