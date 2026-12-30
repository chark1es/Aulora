//! Notes from the field to the server and back, with a real store in memory, real accounts,
//! and a server that says what the test wants it to.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use aulora_account::{Accounts, Chance, Do, Event, Kept, Now as Clock, Saved, Timer, fixtures};
use aulora_api::{
    Code, Failure, Server,
    access::Permissions,
    identity::Device,
    notes::{CreateNote, Library, Note, NoteChange, NotePage, NoteSummary},
};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_client_notes::{Kind, Order, Which};
use aulora_storage::{Account, KeyError, MemoryBackend, Options, SecretVault, Store, VaultKeys};
use serde::Serialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{
    tests::{ALL, START, failure, id, library, note, summary},
    *,
};

#[derive(Clone, Default)]
struct Time(Arc<AtomicU64>);

impl aulora_storage::Clock for Time {
    fn unix_ms(&self) -> u64 {
        START as u64 + self.0.load(Relaxed)
    }

    fn monotonic(&self) -> Duration {
        Duration::from_millis(self.0.load(Relaxed))
    }
}

#[derive(Default)]
struct Vault(Mutex<BTreeMap<String, Vec<u8>>>);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        let found = self.0.lock().unwrap().get(name).cloned();
        Ok(found.map(Zeroizing::new))
    }

    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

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

/// Mira's app, with one account.
struct App {
    accounts: Accounts,
    number: u64,
    socket: u64,
    runner: Runner,
    keeper: Keeper,
    store: Store,
    time: Time,
    wake: Option<u64>,
    /// When its connection wants to try again.
    retry: Option<Timer>,
    jobs: VecDeque<Job>,
    says: Vec<Say>,
    /// What went over the connection about notes.
    frames: Vec<Value>,
    /// Requests, with their tickets.
    asked: Vec<(u64, String)>,
    /// The disk takes nothing now.
    broken: bool,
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
        let mira = Kept {
            origin: Origin::parse("https://notes.example.org").unwrap(),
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
        let mut store = Store::open_with_clock(
            MemoryBackend::default(),
            VaultKeys(Vault::default()),
            Account::new("https://notes.example.org", "mira").unwrap(),
            Options::default(),
            time.clone(),
        )
        .unwrap();
        store.authorize().unwrap();
        let (runner, step) = Runner::new(&mut accounts, number, id("mira"), now);
        let mut this = Self {
            accounts,
            number,
            socket: 0,
            runner,
            keeper: Keeper::default(),
            store,
            time,
            wake: None,
            retry: None,
            jobs: VecDeque::new(),
            says: vec![],
            frames: vec![],
            asked: vec![],
            broken: false,
        };
        this.carry(first);
        this.take(step);
        this.settle();
        this
    }

    /// Connected, with this library and all rights.
    fn with(library: &Library) -> Self {
        let mut this = Self::new();
        this.call(Notebook::open_library);
        this.welcome(START);
        this.belongs(true);
        this.has(10, library);
        this
    }

    /// The app ends and starts again, on the same device. It isn't connected then.
    fn restart(&mut self) {
        if self.accounts.all()[0].is_online() {
            self.cut();
        }
        // A command without an answer is only in memory, so it ends with the app. The old
        // connection would send it again.
        let Self {
            accounts,
            number,
            socket,
            ..
        } = Self::new();
        (self.accounts, self.number, self.socket) = (accounts, number, socket);
        self.retry = None;
        self.jobs.clear();
        self.says.clear();
        self.frames.clear();
        self.asked.clear();
        self.keeper = Keeper::default();
        let now = self.now();
        let (runner, step) = Runner::new(&mut self.accounts, self.number, id("mira"), now);
        self.runner = runner;
        self.take(step);
        // It has begun to connect, and doesn't get there yet.
        self.cut();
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
                Do::Frame { text, .. } => {
                    let frame: Value = serde_json::from_str(&text).unwrap();
                    let name = frame["name"].as_str().unwrap_or_default();
                    if frame["stream"] == STREAM || name.starts_with("notes.") {
                        self.frames.push(frame);
                    }
                }
                Do::Send { ticket, ask, .. } => self.asked.push((ticket, ask.path)),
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
        self.wake = step.wake.map(|after| self.now().ticks + after);
        self.jobs.extend(step.jobs);
    }

    /// Until nobody has anything left to do.
    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            let now = self.now();
            if !told.is_empty() {
                for told in told {
                    let step = self.runner.told(&mut self.accounts, &told, now);
                    self.take(step);
                }
                continue;
            }
            let Some(job) = self.jobs.pop_front() else {
                return;
            };
            let backs = if self.broken {
                job.without_store().into_iter().collect()
            } else {
                self.keeper.run(&mut self.store, job)
            };
            let step = self.runner.back(&mut self.accounts, backs, now);
            self.take(step);
        }
    }

    fn call(&mut self, call: impl FnOnce(&mut Notebook, Now) -> Out) {
        let now = self.now();
        let call = |book: &mut Notebook, now| ((), call(book, now));
        let ((), step) = self.runner.with(&mut self.accounts, now, call);
        self.take(step);
        self.settle();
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

    fn reconnect(&mut self, epoch: i64) {
        self.time.0.fetch_add(60_000, Relaxed);
        let timer = self.retry.take().unwrap();
        self.happens(Event::Woke(timer));
        self.welcome(epoch);
    }

    /// Mira is in this workspace, with all rights to its notes or none.
    fn belongs(&mut self, sees: bool) {
        let mut workspace = fixtures::workspace(&[], &[]);
        workspace["workspace"]["addons"] = json!(["notes"]);
        let rights = if sees {
            Permissions::of(&ALL)
        } else {
            Permissions::NONE
        };
        workspace["access"]["me"]["permissions"] = json!(rights);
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

    fn has(&mut self, head: i64, library: &Library) {
        self.hear(Server::Snapshot {
            stream: STREAM.into(),
            head,
            data: json!(library),
        });
        self.ready(head);
    }

    fn ready(&mut self, cursor: i64) {
        let stream = STREAM.into();
        self.hear(Server::Ready { stream, cursor });
    }

    /// A note is another one now, or gone.
    fn changed(&mut self, seq: i64, name: &str, note: Option<NoteSummary>) {
        let change = NoteChange { id: id(name), note };
        self.hear(Server::Event {
            stream: STREAM.into(),
            seq,
            kind: "note".into(),
            data: Some(json!(change)),
        });
    }

    /// Answers the last request of this kind.
    fn answer(&mut self, query: &str, body: &impl Serialize) {
        let path = format!("/v2/query/notes.{query}");
        let at = self.asked.iter().rposition(|(_, to)| *to == path);
        let (ticket, _) = self.asked.remove(at.unwrap());
        self.happens(Event::Replied {
            ticket,
            reply: Some(Reply {
                status: 200,
                body: serde_json::to_string(body).unwrap(),
            }),
            refused: None,
        });
    }

    /// The last command with this name, and forgets it.
    fn command(&mut self, name: &str) -> Option<(String, Value)> {
        let at = self
            .frames
            .iter()
            .rposition(|frame| frame["name"] == name)?;
        let frame = self.frames.remove(at);
        Some((frame["op"].as_str()?.to_owned(), frame["args"].clone()))
    }

    fn done(&mut self, op: &str, output: Value) {
        let op = id(op);
        self.hear(Server::Done { op, output });
    }

    fn failed(&mut self, op: &str, error: Failure) {
        let op = id(op);
        self.hear(Server::Failed { op, error });
    }

    /// Lets time pass, a wake at a time.
    fn pass(&mut self, time: u64) {
        let end = self.now().ticks + time;
        while let Some(at) = self.wake.filter(|at| *at <= end) {
            self.time.0.fetch_max(at, Relaxed);
            self.call(Notebook::tick);
        }
        self.time.0.store(end, Relaxed);
    }

    fn open(&mut self, name: &str) {
        self.call(|book, now| book.open(&id(name), now));
    }

    fn write(&mut self, name: &str, body: &str) {
        self.call(|book, now| book.typed_body(&id(name), body.into(), now));
    }

    fn book(&self) -> &Notebook {
        self.runner.book()
    }

    fn page(&self, name: &str) -> &Page {
        self.book().page(&id(name)).unwrap()
    }

    fn saving(&self, name: &str) -> Saving {
        let now = self.runner.clock(&self.accounts, self.now());
        self.book().saving(&id(name), now)
    }

    fn rescued(&self) -> Vec<&str> {
        let says = self.says.iter();
        let words = says.filter_map(|say| match say {
            Say::Rescue(words) => Some(words),
            _ => None,
        });
        words.flatten().map(|own| own.text.as_str()).collect()
    }
}

/// With `a`, which Mira has open and which says `one`.
fn opened() -> App {
    let mut app = App::with(&library(vec![summary("a", 1), summary("b", 2)]));
    app.open("a");
    app.answer("note", &note("a", 1, "one"));
    app
}

#[test]
fn a_note_goes_from_the_field_to_the_server() {
    let mut app = opened();
    app.call(|book, now| book.begin_writing(&id("a"), now));
    app.write("a", "one two");
    app.pass(1500);
    let (op, args) = app.command("notes.update").unwrap();
    assert_eq!(args["body"], "one two");
    assert_eq!(args["revision"], 1);
    assert_eq!(app.saving("a"), Saving::Sending);
    app.done(&op, json!(2));
    assert_eq!(app.saving("a"), Saving::Saved);
    assert_eq!(app.page("a").body(), "one two");
    // Nothing is left to find after a restart.
    app.restart();
    assert_eq!(app.book().unsaved().count(), 0);
    assert_eq!(app.book().unsaved_mark(), None);
    assert!(!has_unsaved(&app.store).unwrap());
}

#[test]
fn what_was_typed_survives_a_restart_and_leaves_with_the_connection() {
    let mut app = opened();
    app.cut();
    app.write("a", "one two");
    assert_eq!(app.saving("a"), Saving::Offline);
    app.pass(1000);
    assert!(app.page("a").is_kept());
    let before = app.book().unsaved_mark();
    app.write("a", "one three");
    assert_ne!(app.book().unsaved_mark(), before);
    app.write("a", "one two");
    app.pass(1000);
    app.restart();
    // Nobody has opened it, and it is known all the same.
    assert!(app.book().unsaved_mark().is_some() && has_unsaved(&app.store).unwrap());
    let unsaved: Vec<&str> = app
        .book()
        .unsaved()
        .map(|(note, _)| note.as_str())
        .collect();
    assert_eq!(unsaved, ["a"]);
    app.open("a");
    assert_eq!(app.page("a").body(), "one two");
    assert!(app.page("a").note().is_some());
    // The list is there too, and says that it is old.
    assert_eq!(app.book().list(&Which::All).len(), 2);
    assert!(matches!(app.book().age(), Age::Since(_)));
    app.reconnect(START + 1);
    let from = app.frames.iter().find(|frame| frame["type"] == "subscribe");
    assert_eq!(from.unwrap()["cursor"], 10);
    app.belongs(true);
    app.ready(10);
    assert_eq!(app.book().age(), Age::Now);
    let (op, args) = app.command("notes.update").unwrap();
    assert_eq!(args["body"], "one two");
    app.done(&op, json!(2));
    assert_eq!(app.saving("a"), Saving::Saved);
}

/// The draft is on the disk already when somebody undoes it, and then the app ends at once.
#[test]
fn what_someone_took_back_never_leaves_after_a_restart() {
    for closes in [true, false] {
        let mut app = opened();
        app.write("a", "one two");
        app.pass(1000);
        assert!(has_unsaved(&app.store).unwrap());
        app.write("a", "one");
        if closes {
            app.call(|book, now| book.close(&id("a"), now));
        } else {
            app.call(Notebook::pause);
            assert!(app.says.contains(&Say::Rested));
        }
        assert!(!has_unsaved(&app.store).unwrap());
        app.restart();
        assert_eq!(app.book().unsaved().count(), 0);
        app.reconnect(START + 1);
        app.belongs(true);
        app.pass(5000);
        assert!(app.command("notes.update").is_none());
    }
}

#[test]
fn what_the_device_has_not_confirmed_is_only_in_memory() {
    let mut app = opened();
    app.write("a", "one two");
    app.pass(1000);
    app.call(Notebook::pause);
    assert_eq!(app.book().unwritten_mark(), None);
    app.broken = true;
    app.write("a", "one two three");
    app.call(Notebook::pause);
    assert!(app.book().unwritten_mark().is_some());
    let words = app.book().unwritten_words().join("\n");
    assert!(words.contains("three"), "{words}");
    app.broken = false;
    app.call(Notebook::pause);
    assert_eq!(app.book().unwritten_mark(), None);
    assert!(app.book().unwritten_words().is_empty());
}

/// The disk is full in the moment in which the draft has to go. The next start would save it.
#[test]
fn a_change_that_could_not_be_thrown_away_says_so_before_the_app_ends() {
    for closes in [true, false] {
        let mut app = opened();
        app.write("a", "one two");
        app.pass(1000);
        app.broken = true;
        app.write("a", "one");
        if closes {
            app.call(|book, now| book.close(&id("a"), now));
            let tells = |say: &Say| matches!(say, Say::Tell { why, .. } if why == words::UNDELETED);
            assert_eq!(app.says.iter().filter(|say| tells(say)).count(), 1);
        }
        app.call(Notebook::pause);
        assert!(app.says.contains(&Say::Rested), "nobody waits for ever");
        assert!(app.book().has_undeleted() && has_unsaved(&app.store).unwrap());
        assert_eq!(app.saving("a"), Saving::Undeleted);
        // The next time that the app wants to end, it tries once more.
        app.broken = false;
        app.call(Notebook::pause);
        assert!(!app.book().has_undeleted() && !has_unsaved(&app.store).unwrap());
        app.restart();
        assert_eq!(app.book().unsaved().count(), 0);
    }
}

/// After a long time without a connection the store hides everything until the server has
/// accepted the account again. The app starts before that, and somebody writes.
#[test]
fn an_older_draft_that_could_not_be_read_is_not_written_over() {
    let mut app = opened();
    app.open("b");
    app.answer("note", &note("b", 2, "two"));
    app.cut();
    app.write("a", "one two");
    app.write("b", "two and more");
    app.pass(1000);
    app.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    app.restart();
    assert!(has_unsaved(&app.store).is_err() && !app.book().knows_unsaved());
    assert_eq!(app.book().unsaved().count(), 0);
    app.open("a");
    app.reconnect(START + 1);
    app.belongs(true);
    app.has(20, &library(vec![summary("a", 1), summary("b", 2)]));
    app.answer("note", &note("a", 1, "one"));
    app.cut();
    app.write("a", "one three");
    app.pass(5_000);
    assert_eq!(app.saving("a"), Saving::Unkept);
    assert_eq!(app.book().trouble(), Some(words::UNREAD));

    // It is read again by itself, and nothing of either is lost.
    app.store.authorize().unwrap();
    app.pass(330_000);
    assert!(app.book().knows_unsaved() && app.book().trouble().is_none());
    assert_eq!(app.page("a").body(), "one three");
    let rows = app.page("a").conflict().unwrap().rows;
    let line = |kind, text: &str| Row::Line {
        kind,
        text: text.into(),
    };
    let wanted = [
        line(Kind::Removed, "one three"),
        line(Kind::Added, "one two"),
    ];
    assert_eq!(rows, wanted);
    assert_eq!(app.page("b").body(), "two and more");
    app.restart();
    assert_eq!(app.book().unsaved().count(), 2);
    assert_eq!(app.page("a").conflict().unwrap().rows, wanted);
}

/// The note `a` says `before`. An earlier start left `earlier` there, which couldn't be read at
/// first, and Mira has written `now` meanwhile. Both are here, and there is no connection.
fn after_an_unread_draft(before: &str, earlier: &str, now: &str) -> App {
    let mut app = App::with(&library(vec![summary("a", 1)]));
    app.open("a");
    app.answer("note", &note("a", 1, before));
    app.cut();
    app.write("a", earlier);
    app.pass(1000);
    app.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    app.restart();
    app.open("a");
    app.reconnect(START + 1);
    app.belongs(true);
    app.has(20, &library(vec![summary("a", 1)]));
    app.answer("note", &note("a", 1, before));
    app.cut();
    app.write("a", now);
    app.pass(5_000);
    app.store.authorize().unwrap();
    app.pass(330_000);
    assert!(app.book().knows_unsaved());
    app
}

/// The app starts again, somebody opens `a`, and there is a connection.
fn goes_online_after_a_restart(app: &mut App, body: &str) {
    app.restart();
    app.open("a");
    app.reconnect(START + 2);
    app.belongs(true);
    app.has(30, &library(vec![summary("a", 1)]));
    // This device can have the note already.
    if app.asked.iter().any(|(_, to)| to.ends_with("notes.note")) {
        app.answer("note", &note("a", 1, body));
    }
    app.pass(60_000);
}

#[test]
fn two_drafts_that_exclude_each_other_never_become_a_third_one() {
    for (before, earlier, now) in [
        // Another word for the same one, and more at the same place.
        ("Room 10", "Room 12", "Room 13"),
        ("Room 1", "Room 12", "Room 13"),
        ("", "Bring nails", "Bring tar"),
        // One took a line out that the other one changed.
        ("one\ntwo", "one", "one\ntwo and more"),
    ] {
        for keeps in [true, false] {
            let mut app = after_an_unread_draft(before, earlier, now);
            assert_eq!(app.saving("a"), Saving::Earlier);
            goes_online_after_a_restart(&mut app, before);
            // Nobody has chosen yet, so nothing leaves.
            assert_eq!(app.saving("a"), Saving::Earlier);
            assert_eq!(app.page("a").body(), now);
            assert!(app.command("notes.update").is_none());
            let seen = app.page("a").seen();
            let choose = |app: &mut App| {
                if keeps {
                    app.call(|book, now| book.keep_this(&id("a"), seen, now));
                } else {
                    app.call(|book, now| book.take_earlier(&id("a"), seen, now));
                }
            };
            choose(&mut app);
            let chosen = if keeps { now } else { earlier };
            assert_eq!(app.page("a").body(), chosen);
            let (op, args) = app.command("notes.update").unwrap();
            assert_eq!(args["body"], chosen);
            app.done(&op, json!(2));
            // Another window answers the same question later, and nothing happens.
            choose(&mut app);
            app.call(|book, now| book.take_theirs(&id("a"), seen, now));
            app.pass(5_000);
            assert_eq!(app.page("a").body(), chosen);
            assert!(app.command("notes.update").is_none());
            assert_eq!(app.book().unsaved().count(), 0);
            assert!(!has_unsaved(&app.store).unwrap());
        }
    }
}

/// Somebody else has ticked the box that Mira had ticked in a draft that couldn't be read at first.
/// Mira has seen theirs, and cleared it again.
#[test]
fn a_change_back_to_an_older_text_is_still_a_change() {
    let (open, done) = ("- [ ] Tent", "- [x] Tent");
    let mut app = App::with(&library(vec![summary("a", 1)]));
    app.open("a");
    app.answer("note", &note("a", 1, open));
    app.cut();
    app.write("a", done);
    app.pass(1000);
    app.time.0.fetch_add(15 * 24 * 60 * 60 * 1000, Relaxed);
    app.restart();
    app.open("a");
    app.reconnect(START + 1);
    app.belongs(true);
    app.has(20, &library(vec![summary("a", 2)]));
    app.answer("note", &note("a", 2, done));
    app.cut();
    app.write("a", open);
    app.pass(5_000);
    app.store.authorize().unwrap();
    app.pass(330_000);
    assert!(app.book().knows_unsaved());
    assert_eq!(app.page("a").body(), open);
    assert_eq!(app.saving("a"), Saving::Offline);
    app.restart();
    assert_eq!(app.page("a").body(), open);
    app.open("a");
    app.reconnect(START + 2);
    app.belongs(true);
    app.has(30, &library(vec![summary("a", 2)]));
    // What this device had of the note can be the first one.
    if app.asked.iter().any(|(_, to)| to.ends_with("notes.note")) {
        app.answer("note", &note("a", 2, done));
    }
    app.pass(60_000);
    let (_, args) = app.command("notes.update").unwrap();
    assert_eq!(
        (&args["body"], &args["revision"]),
        (&json!(open), &json!(2))
    );
}

#[test]
fn two_drafts_that_go_together_are_saved_as_one() {
    let mut app = after_an_unread_draft("one\ntwo", "one\ntwo and more", "one!\ntwo");
    assert_eq!(app.page("a").body(), "one!\ntwo and more");
    assert!(!app.page("a").is_contested());
    goes_online_after_a_restart(&mut app, "one\ntwo");
    let (_, args) = app.command("notes.update").unwrap();
    assert_eq!(args["body"], "one!\ntwo and more");
}

/// Both words are somebody's own, so neither goes with the access.
#[test]
fn access_that_ends_during_a_choice_gives_both_back() {
    let mut app = after_an_unread_draft("Room 10", "Room 12", "Room 13");
    goes_online_after_a_restart(&mut app, "Room 10");
    app.belongs(false);
    assert_eq!(app.rescued(), ["Room 13\nRoom 12"]);
}

#[test]
fn the_device_remembers_the_order_of_the_lists() {
    let mut app = opened();
    let names = |app: &App| -> Vec<String> {
        let list = app.book().list(&Which::All).into_iter();
        list.map(|note| note.id.to_string()).collect()
    };
    let before = names(&app);
    app.call(|book, now| book.sort_by(Order::Title, now));
    let after = names(&app);
    assert_eq!(app.book().order(), Order::Title);
    // It isn't something that nobody has saved.
    assert!(app.book().unsaved_mark().is_none() && !has_unsaved(&app.store).unwrap());
    app.restart();
    app.call(Notebook::open_library);
    assert_eq!((app.book().order(), names(&app)), (Order::Title, after));
    // Going back is remembered too.
    app.call(|book, now| book.sort_by(Order::Updated, now));
    app.restart();
    app.call(Notebook::open_library);
    assert_eq!((app.book().order(), names(&app)), (Order::Updated, before));
}

/// The app ends before the server's answer. What this device has of the note is from before the
/// save, so it says nothing about that.
#[test]
fn an_undone_change_is_taken_back_also_if_the_app_ends_during_its_save() {
    for (got_there, is_open) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut app = opened();
        app.write("a", "one two");
        app.pass(1500);
        assert!(app.command("notes.update").is_some());
        app.write("a", "one");
        app.call(Notebook::pause);
        assert!(has_unsaved(&app.store).unwrap());
        app.restart();
        if is_open {
            app.open("a");
            assert_eq!(app.page("a").body(), "one");
        }
        app.reconnect(START + 1);
        app.belongs(true);
        app.pass(1500);
        assert!(app.command("notes.update").is_none());
        assert!(app.book().unsaved_mark().is_some());
        let now = if got_there {
            note("a", 2, "one two")
        } else {
            note("a", 1, "one")
        };
        app.answer("note", &now);
        app.pass(1500);
        let command = app.command("notes.update");
        assert_eq!(command.is_some(), got_there);
        if let Some((op, args)) = command {
            assert_eq!(
                (&args["body"], &args["revision"]),
                (&json!("one"), &json!(2))
            );
            app.done(&op, json!(3));
        }
        assert!(app.book().unsaved_mark().is_none());
        assert!(!has_unsaved(&app.store).unwrap());
    }
}

#[test]
fn somebody_else_wrote_while_the_app_was_closed() {
    let mut app = opened();
    app.cut();
    app.write("a", "mine");
    app.call(Notebook::pause);
    assert!(app.says.contains(&Say::Rested));
    app.restart();
    app.reconnect(START + 1);
    app.belongs(true);
    app.changed(11, "a", Some(summary("a", 2)));
    app.ready(11);
    app.answer("note", &note("a", 2, "theirs"));
    app.pass(60_000);
    assert!(app.command("notes.update").is_none());
    assert_eq!(app.saving("a"), Saving::Contested);
    app.call(|book, now| book.keep_mine(&id("a"), now));
    let (op, args) = app.command("notes.update").unwrap();
    assert_eq!(
        (&args["body"], &args["revision"]),
        (&json!("mine"), &json!(2))
    );
    app.done(&op, json!(3));
    // It wasn't open, so nothing of it is left.
    assert!(app.book().page(&id("a")).is_none());
}

#[test]
fn an_answer_that_was_lost_comes_with_the_next_connection() {
    let mut app = opened();
    app.write("a", "one two");
    app.pass(1500);
    let (op, _) = app.command("notes.update").unwrap();
    app.cut();
    app.reconnect(START + 1);
    // The same operation again, so the server does it once.
    let (again, _) = app.command("notes.update").unwrap();
    assert_eq!(op, again);
    app.done(&op, json!(2));
    assert_eq!(app.saving("a"), Saving::Saved);
}

#[test]
fn two_views_have_one_text() {
    let mut app = opened();
    app.open("a");
    app.write("a", "one two");
    app.call(|book, now| book.close(&id("a"), now));
    // The other one is still there, and goes on.
    assert!(app.page("a").is_writing());
    assert!(app.command("notes.update").is_none());
    app.call(|book, now| book.close(&id("a"), now));
    // The last one doesn't wait.
    let (op, _) = app.command("notes.update").unwrap();
    app.done(&op, json!(2));
    assert!(app.book().page(&id("a")).is_none());
}

#[test]
fn access_that_ends_leaves_only_the_own_words() {
    let mut app = opened();
    app.write("a", "one\nmy own line");
    app.pass(1000);
    app.belongs(false);
    assert_eq!(app.book().state(), State::Hidden);
    assert_eq!(app.rescued(), ["my own line"]);
    assert!(app.book().page(&id("a")).is_none());
    assert!(app.book().list(&Which::All).is_empty());
    app.pass(60_000);
    assert!(app.command("notes.update").is_none());
    app.restart();
    app.call(Notebook::open_library);
    assert_eq!(app.book().unsaved().count(), 0);
    assert!(app.book().list(&Which::All).is_empty());
    assert_eq!(app.rescued(), Vec::<&str>::new());
    // It can come back, and everything is loaded anew.
    app.reconnect(START + 1);
    app.belongs(true);
    app.has(12, &library(vec![summary("a", 1)]));
    assert_eq!(app.book().list(&Which::All).len(), 1);
}

#[test]
fn an_open_note_is_back_when_access_is() {
    let mut app = opened();
    app.open("b");
    app.answer("note", &note("b", 2, "two"));
    app.call(|book, now| book.look_back(&id("a"), now));
    app.belongs(false);
    assert!(app.book().page(&id("a")).is_none());
    // One of them is closed while nobody may see it.
    app.call(|book, now| book.close(&id("b"), now));
    app.frames.clear();
    app.asked.clear();
    app.belongs(true);
    let asks = app.frames.iter().find(|frame| frame["type"] == "subscribe");
    assert_eq!(asks.unwrap()["cursor"], Value::Null);
    assert!(app.book().page(&id("a")).is_none(), "not before it is here");
    app.has(20, &library(vec![summary("a", 1), summary("b", 2)]));
    app.answer("note", &note("a", 1, "one"));
    assert_eq!(app.page("a").body(), "one");
    assert!(app.page("a").history().is_some());
    assert!(app.book().page(&id("b")).is_none());
    // The view closes it like before.
    app.call(|book, now| book.close(&id("a"), now));
    assert!(app.book().page(&id("a")).is_none());
}

#[test]
fn a_workspace_that_ends_takes_the_notes_with_it() {
    let mut app = opened();
    app.write("a", "my own line");
    app.hear(Server::Closed {
        stream: "workspace".into(),
        error: failure(Code::Denied, "You aren’t in this workspace."),
    });
    assert_eq!(app.book().state(), State::Hidden);
    assert_eq!(app.rescued(), ["my own line"]);
}

#[test]
fn a_note_that_somebody_deletes_becomes_a_new_one() {
    let mut app = opened();
    app.write("a", "one\nmore");
    app.changed(11, "a", None);
    assert_eq!(app.saving("a"), Saving::Gone);
    assert!(app.rescued().is_empty());
    app.pass(60_000);
    assert!(app.command("notes.update").is_none());
    app.call(|book, now| book.as_new(&id("a"), now));
    let (op, args) = app.command("notes.create").unwrap();
    assert_eq!(args["title"], "Title of a");
    assert_eq!(args["body"], "one\nmore");
    app.done(&op, json!("n9"));
    assert!(app.says.contains(&Say::Created(id("n9"))));
    assert_eq!(app.book().unsaved().count(), 0);
    app.restart();
    assert_eq!(app.book().unsaved().count(), 0);
}

#[test]
fn a_refused_note_stays_with_its_reason() {
    let mut app = opened();
    app.write("a", "two");
    app.pass(1500);
    let (op, _) = app.command("notes.update").unwrap();
    app.failed(&op, failure(Code::Denied, "You can’t change this note."));
    let why = Saving::Refused("You can’t change this note.".into());
    assert_eq!(app.saving("a"), why);
    app.restart();
    assert_eq!(app.page("a").body(), "two");
}

#[test]
fn a_new_note_is_refused_offline_and_made_online() {
    let mut app = opened();
    let make = || CreateNote {
        title: "Packing".into(),
        body: String::new(),
        folder: Some(id("trips")),
        tags: vec![],
    };
    app.cut();
    app.call(|book, now| book.act(make(), now).1);
    let refused =
        |say: &Say| matches!(say, Say::Acted { result: Err(why), .. } if why == words::OFFLINE);
    assert!(app.says.iter().any(refused));
    app.reconnect(START + 1);
    assert!(app.command("notes.create").is_none());
    app.call(|book, now| book.act(make(), now).1);
    let (op, args) = app.command("notes.create").unwrap();
    assert_eq!(args["folder"], "trips");
    app.done(&op, json!("n9"));
    assert!(app.says.contains(&Say::Created(id("n9"))));
}

#[test]
fn a_note_that_was_read_is_there_without_a_connection() {
    let mut app = opened();
    app.restart();
    app.open("a");
    assert_eq!(app.page("a").body(), "one");
    // The other one was never read.
    app.open("b");
    assert!(app.page("b").note().is_none());
    // What was read stays when the library comes anew, unless it is another text by now.
    app.reconnect(START + 1);
    app.belongs(true);
    app.has(20, &library(vec![summary("a", 1), summary("b", 2)]));
    app.answer("note", &note("b", 2, "two"));
    app.has(30, &library(vec![summary("a", 1), summary("b", 3)]));
    app.restart();
    app.open("a");
    app.open("b");
    assert_eq!(app.page("a").body(), "one");
    assert!(app.page("b").note().is_none());
}

#[test]
fn the_longest_note_is_kept_and_sent_in_any_script() {
    let mut app = opened();
    let long = "語".repeat(100_000);
    app.write("a", &long);
    app.pass(1500);
    let (op, args) = app.command("notes.update").unwrap();
    assert_eq!(args["body"].as_str().map(str::len), Some(300_000));
    app.failed(&op, failure(Code::Unavailable, "Not now."));
    app.pass(4000);
    assert!(app.page("a").is_kept());
    app.restart();
    assert_eq!(app.page("a").body(), long);
}

#[test]
fn two_thousand_notes_come_and_stay() {
    let name = |at: i64| format!("n{at:04}");
    let notes: Vec<NoteSummary> = (0..2000).map(|at| summary(&name(at), at + 1)).collect();
    let mut first = library(notes[1000..].to_vec());
    first.next = Some(aulora_api::access::Cursor {
        at: START,
        id: name(1000),
    });
    let mut app = App::with(&first);
    // One of the older ones changes while the rest is on its way.
    let mut newer = summary(&name(5), 5000);
    newer.title = "Newer".into();
    app.changed(11, &name(5), Some(newer));
    app.answer(
        "list",
        &NotePage {
            notes: notes[..1000].to_vec(),
            next: None,
        },
    );
    assert!(app.book().is_whole());
    assert_eq!(app.book().places().all, 2000);
    app.restart();
    app.call(Notebook::open_library);
    assert_eq!(app.book().places().all, 2000);
    let list = app.book().list(&Which::All);
    assert_eq!(list[0].title, "Newer");
    app.reconnect(START + 1);
    let from = app.frames.iter().find(|frame| frame["type"] == "subscribe");
    assert_eq!(from.unwrap()["cursor"], 11);
}

#[test]
fn nothing_of_another_account_is_heard() {
    let mut app = opened();
    let told = aulora_account::Told::News {
        number: app.number + 1,
        news: aulora_api_client::News::Closed {
            stream: STREAM.into(),
            error: failure(Code::Denied, "No."),
        },
    };
    let now = app.now();
    let step = app.runner.told(&mut app.accounts, &told, now);
    assert!(step.says.is_empty());
    let kept: Option<&Note> = app.page("a").note();
    assert!(kept.is_some());
}
