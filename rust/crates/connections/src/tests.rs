//! The whole way, from a press to the server and back: with a real store in memory, real
//! accounts, and a server that says what the test wants it to. All of it is made up.

use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use aulora_account::{
    Accounts, Chance, Do, Event, Kept, Now, Saved, Timer, Told,
    fixtures::{id, user, workspace},
};
use aulora_api::{
    Code, Failure, Id, Server,
    calendar::{Answer, Draft, Reach, When},
    connections::{Access, Service},
    github::Kind,
    identity::{Device, Return},
};
use aulora_api_client::{News, Origin, Reply, Secret};
use aulora_client_chat::outbox::{self, Posted, Posting};
use aulora_client_connections::{
    day::{DAY, HOUR, MINUTE, local},
    github::{OTHER_AUTHOR, UNKNOWN_AUTHOR},
    meeting::Form,
};
use aulora_storage::{
    Account as Owner, DataKey, KeyError, KeyProvider, MemoryBackend, Options, Store, Submission,
};
use serde_json::{Value, json};

use crate::{cabinet::Came, *};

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

/// Work for the thread of the store, which does all of it in its order.
enum Errand {
    Job(Job),
    Post(Posting),
}

/// Mira's app, with one account.
struct App {
    accounts: Accounts,
    number: u64,
    socket: u64,
    epoch: i64,
    retry: Option<Timer>,
    services: Services,
    cabinet: Cabinet,
    store: Store,
    ticks: u64,
    wake: Option<u64>,
    /// The disk is slow, and does nothing until it isn't.
    slow: bool,
    queue: VecDeque<Errand>,
    says: Vec<Say>,
    frames: Vec<Value>,
    /// Requests that wait for an answer: ticket, path and body.
    asked: Vec<(u64, String, Value)>,
    pages: Vec<String>,
    /// What the account's outbox has.
    outbox: Vec<Posted>,
    /// Why the outbox takes nothing.
    full: Option<String>,
    /// The store can't be read or written, as after a long time without the server.
    locked: bool,
    /// Nobody can read this draft until somebody gives it up.
    damaged: Option<String>,
    /// The device takes no other words for this draft.
    refuses: Option<String>,
}

fn at(ticks: u64) -> Now {
    Now {
        ticks,
        unix: START + ticks as i64,
    }
}

fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

impl App {
    /// Not connected yet.
    fn new() -> Self {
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
        let mut store = store.unwrap();
        store.authorize().unwrap();
        let me = id("mira");
        let (services, step) = Services::new(&mut accounts, number, me.clone(), Return::App, at(0));
        let mut this = Self {
            accounts,
            number,
            socket: 0,
            epoch: START,
            retry: None,
            services,
            cabinet: Cabinet::new(&me),
            store,
            ticks: 0,
            wake: None,
            slow: false,
            queue: VecDeque::new(),
            says: vec![],
            frames: vec![],
            asked: vec![],
            pages: vec![],
            outbox: vec![],
            full: None,
            locked: false,
            damaged: None,
            refuses: None,
        };
        this.carry(first);
        this.take(step);
        this.settle();
        this
    }

    fn online() -> Self {
        let mut this = Self::new();
        this.welcome();
        this
    }

    /// Online, with GitHub and the calendar connected.
    fn connected() -> Self {
        let mut this = Self::online();
        this.links(&[github("c1"), calendar("c2", "write")]);
        this
    }

    /// The app ends and starts again on the same device, without a connection.
    fn restart(&mut self) {
        self.cut();
        let me = id("mira");
        let now = self.now();
        let (services, step) = Services::new(
            &mut self.accounts,
            self.number,
            me.clone(),
            Return::App,
            now,
        );
        self.services = services;
        self.cabinet = Cabinet::new(&me);
        self.queue.clear();
        self.says.clear();
        self.asked.clear();
        self.take(step);
        self.settle();
        self.hand_outbox();
    }

    /// The app ends right now, and whatever the disk hasn't done is lost. Then it starts again.
    fn crash(&mut self) {
        self.queue.clear();
        self.slow = false;
        self.restart();
    }

    fn now(&self) -> Now {
        at(self.ticks)
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => self.frames.push(serde_json::from_str(&text).unwrap()),
                Do::Send { ticket, ask, .. } => {
                    let body = ask.body.as_ref().map(|body| body.expose().to_owned());
                    let body = body.and_then(|body| serde_json::from_str(&body).ok());
                    self.asked
                        .push((ticket, ask.path, body.unwrap_or_default()));
                }
                Do::Browse(page) => self.pages.push(page),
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
        self.queue.extend(step.jobs.into_iter().map(Errand::Job));
        self.wake = step.wake.map(|after| self.ticks + after);
        for order in step.orders {
            match order {
                Order::Post(posting) => {
                    self.queue.push_back(Errand::Post(posting));
                    continue;
                }
                Order::Again(old) => {
                    let failed = self.outbox.iter_mut().find(|one| one.id == old);
                    let failed = failed.expect("it is in the outbox");
                    failed.id = self.accounts.new_id().unwrap();
                    failed.failed = None;
                }
                Order::GiveUp(old) => self.outbox.retain(|one| one.id != old),
            }
            self.hand_outbox();
        }
    }

    /// What the outbox of an account does, which takes the draft in the same step.
    fn post(&mut self, posting: Posting) -> Result<(), String> {
        let fillers = self.full.iter().flat_map(|_| 0..32);
        let fillers: Vec<_> = fillers.map(|number| format!("filler-{number}")).collect();
        for filler in &fillers {
            // Some have no room, because of what is there already.
            let _ = self.store.enqueue(&Submission {
                id: filler,
                stream: "filler",
                payload: b"x",
                replaces: None,
                draft: None,
            });
        }
        let result = outbox::post(&mut self.store, &posting);
        for filler in &fillers {
            let gone = aulora_storage::Reply::Acknowledged(0);
            self.store.resolve(filler, gone);
        }
        result.map_err(|error| self.full.clone().unwrap_or(format!("{error:?}")))?;
        self.outbox.push(Posted {
            id: posting.id,
            stream: posting.stream,
            name: posting.name,
            args: posting.args,
            failed: None,
        });
        Ok(())
    }

    /// The disk does this much of what waits, and the app ends before it hears of that.
    fn disk_only(&mut self, count: usize) {
        for _ in 0..count {
            match self.queue.pop_front().expect("something waits") {
                Errand::Job(job) => {
                    self.cabinet.run(&mut self.store, job);
                }
                Errand::Post(posting) => {
                    let _ = self.post(posting);
                }
            }
        }
    }

    /// How many are on their way into the outbox.
    fn leaving(&self) -> usize {
        let posts = self.queue.iter();
        posts.filter(|one| matches!(one, Errand::Post(_))).count()
    }

    fn hand_outbox(&mut self) {
        let posted = self.outbox.clone();
        self.call(|services, accounts, now| services.outbox(accounts, &posted, now));
    }

    /// Until nobody has anything left to do.
    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            let nothing = told.is_empty();
            for told in told {
                self.tell(&told);
            }
            if !nothing {
                continue;
            }
            if self.slow {
                return;
            }
            let job = match self.queue.pop_front() {
                None => return,
                Some(Errand::Job(job)) => job,
                Some(Errand::Post(posting)) => {
                    let op = posting.id.clone();
                    let result = self.post(posting);
                    let now = self.now();
                    let step = self.services.written(&mut self.accounts, &op, result, now);
                    self.take(step);
                    self.hand_outbox();
                    continue;
                }
            };
            let is_damaged = |name: &String| job.slot().ends_with(name.as_str());
            let is_damaged = self.damaged.as_ref().is_some_and(is_damaged);
            if is_damaged && job.gives_up() {
                self.damaged = None;
            }
            let is_refused = |name: &String| !job.is_read() && job.slot().ends_with(name.as_str());
            let back = if self.refuses.as_ref().is_some_and(is_refused) {
                Back {
                    slot: job.slot().to_owned(),
                    came: Came::Lost,
                    place: job.place,
                }
            } else if is_damaged && self.damaged.is_some() && job.is_read() {
                Back {
                    slot: job.slot().to_owned(),
                    came: Came::Unread { damaged: true },
                    place: job.place,
                }
            } else if self.locked {
                let came = if job.is_read() {
                    Came::Unread { damaged: false }
                } else {
                    Came::Lost
                };
                Back {
                    slot: job.slot().to_owned(),
                    came,
                    place: job.place,
                }
            } else {
                self.cabinet.run(&mut self.store, job)
            };
            let now = self.now();
            let step = self.services.back(&mut self.accounts, vec![back], now);
            self.take(step);
        }
    }

    fn tell(&mut self, told: &Told) {
        // As an app does. If this leaves too much out, the tests notice.
        if !self.services.concerns(told) {
            return;
        }
        let now = self.now();
        let step = self.services.told(&mut self.accounts, told, now);
        self.take(step);
    }

    fn call(&mut self, call: impl FnOnce(&mut Services, &mut Accounts, Now) -> Step) {
        let now = self.now();
        let step = call(&mut self.services, &mut self.accounts, now);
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

    fn welcome(&mut self) {
        self.hear(Server::Welcome {
            epoch: self.epoch,
            user: id("mira"),
            session: id("s1"),
        });
        self.snapshot("user:mira", user(true, &[], false));
        self.snapshot("workspace", workspace(&[], &[]));
    }

    fn cut(&mut self) {
        if self.services.is_online() {
            let socket = self.socket;
            let refused = None;
            self.happens(Event::Closed { socket, refused });
        }
    }

    fn reconnect(&mut self) {
        self.pass(MINUTE);
        self.epoch += 1;
        let timer = self.retry.take().expect("it was cut");
        self.happens(Event::Woke(timer));
        self.welcome();
    }

    fn snapshot(&mut self, stream: &str, data: Value) {
        self.hear(Server::Snapshot {
            stream: stream.into(),
            head: 1,
            data,
        });
        self.hear(Server::Ready {
            stream: stream.into(),
            cursor: 1,
        });
    }

    /// Events of the person's own stream, whose numbers don't matter here.
    fn event(&mut self, stream: &str, kind: &str, data: Value) {
        self.tell(&Told::News {
            number: self.number,
            news: News::Event {
                stream: stream.into(),
                seq: 2,
                kind: kind.into(),
                data: Some(data),
            },
        });
        self.settle();
    }

    fn close(&mut self, stream: &str) {
        self.hear(Server::Closed {
            stream: stream.into(),
            error: failure(Code::Denied, "Not here."),
        });
    }

    fn is_asked(&self, path: &str) -> bool {
        self.asked.iter().any(|(_, own, _)| own.ends_with(path))
    }

    /// Takes the last request whose path ends like this.
    fn request(&mut self, path: &str) -> (u64, Value) {
        let last = self
            .asked
            .iter()
            .rposition(|(_, own, _)| own.ends_with(path));
        let last = last.unwrap_or_else(|| panic!("nobody asks {path}: {:?}", self.asked));
        let (ticket, _, body) = self.asked.remove(last);
        (ticket, body)
    }

    fn reply(&mut self, ticket: u64, status: u16, body: String) {
        self.happens(Event::Replied {
            ticket,
            reply: Some(Reply { status, body }),
            refused: None,
        });
    }

    fn answer(&mut self, path: &str, answer: Value) {
        let (ticket, _) = self.request(path);
        self.reply(ticket, 200, answer.to_string());
    }

    fn refuse(&mut self, path: &str, failure: &Failure) {
        let (ticket, _) = self.request(path);
        self.reply(ticket, 400, serde_json::to_string(failure).unwrap());
    }

    fn links(&mut self, all: &[Value]) {
        self.answer("connections.list", json!(all));
    }

    /// Everything that was sent under this name.
    fn left(&self, command: &str) -> Vec<&Value> {
        let own = self.frames.iter().filter(|frame| frame["name"] == command);
        own.collect()
    }

    fn done(&mut self, command: &str, output: Value) {
        let last = self.left(command).last().map(|frame| frame["op"].clone());
        let op = last.unwrap_or_else(|| panic!("no {command} in {:?}", self.frames));
        let op = id(op.as_str().unwrap());
        self.hear(Server::Done { op, output });
    }

    /// The server says so often that it can't answer that nobody asks it again.
    fn unanswered(&mut self, command: &str) {
        let last = self.left(command).last().map(|frame| frame["op"].clone());
        let op = id(last.unwrap().as_str().unwrap());
        for _ in 0..6 {
            self.hear(Server::Failed {
                op: op.clone(),
                error: failure(Code::Unavailable, "Not now."),
            });
        }
    }

    /// The server takes the first command of the outbox.
    fn deliver(&mut self, output: Value) {
        let op = self.server_takes(&output);
        self.tell(&Told::News {
            number: self.number,
            news: News::Done { op, output },
        });
        self.settle();
        self.hand_outbox();
    }

    /// The outbox lets go of its first command, as the server has it. Nobody else hears of that.
    fn server_takes(&mut self, output: &Value) -> Id {
        let op = self.outbox.remove(0).id;
        let mut rules = outbox::Outbox::default();
        rules.answered(&mut self.store, &op, outbox::Answer::Done(output), 0);
        op
    }

    fn returned(&mut self, address: &str) {
        let now = self.now();
        let dos = self.accounts.returned(address, now);
        self.carry(dos);
        self.settle();
    }

    /// Time passes, and the timer goes off if it is time.
    fn pass(&mut self, ms: i64) {
        self.ticks += ms.unsigned_abs();
        if self.wake.is_some_and(|wake| wake <= self.ticks) {
            self.call(Services::tick);
        }
    }

    fn told(&self) -> Vec<&str> {
        let words = self.says.iter().filter_map(|say| match say {
            Say::Tell(words) => Some(words.as_str()),
            _ => None,
        });
        words.collect()
    }
}

fn github(connection: &str) -> Value {
    json!({
        "service": "github", "state": "active", "id": connection,
        "account": {"id": "7", "name": "mira"}, "access": "write", "lost": null,
        "connectedAt": START, "restingUntil": null,
    })
}

fn calendar(connection: &str, access: &str) -> Value {
    let mut calendar = github(connection);
    calendar["service"] = json!("googleCalendar");
    calendar["access"] = json!(access);
    calendar
}

fn item(number: u64) -> Value {
    json!({
        "repository": "ridgeline/maps", "number": number, "kind": "pull",
        "title": "Faster maps", "state": "open", "draft": false,
        "url": "https://github.com/ridgeline/maps/pull/7", "author": "eli",
        "labels": [], "updatedAt": "2027-01-15T08:00:00Z",
    })
}

fn queue(number: u64) -> Value {
    json!({
        "items": [{"reason": "reviewRequested", "item": item(number)}],
        "syncedAt": START,
    })
}

fn subject() -> Subject {
    Subject {
        repository: "ridgeline/maps".into(),
        kind: Kind::Pull,
        number: 7,
    }
}

fn detail() -> Value {
    json!({
        "item": item(7), "body": "", "createdAt": "2027-01-15T08:00:00Z", "assignees": [],
        "comments": 1, "pull": null,
    })
}

fn comment(number: u64) -> Value {
    json!({
        "id": number, "author": "eli", "body": "Fine", "createdAt": "2027-01-15T08:00:00Z",
        "updatedAt": "2027-01-15T08:00:00Z", "url": "",
    })
}

fn event(name: &str, from: i64) -> Value {
    json!({
        "calendar": "work", "event": name, "series": null, "title": name,
        "description": null, "location": null,
        "start": {"at": from, "zone": "Etc/UTC"}, "end": {"at": from + HOUR, "zone": "Etc/UTC"},
        "tentative": false, "url": null, "guests": [], "editable": true, "version": "v1",
        "meeting": null, "incomplete": false,
    })
}

fn events(all: &[Value]) -> Value {
    json!({"events": all, "more": false, "since": null})
}

fn work() -> Value {
    json!([{
        "id": "work", "name": "Work", "color": null, "timeZone": "Etc/UTC", "primary": true,
        "role": "owner", "selected": true, "syncedAt": START,
    }])
}

fn meeting(name: &str, from: i64, invited: bool) -> Value {
    json!({
        "id": name, "title": name, "description": "", "startsAt": from, "durationMinutes": 30,
        "leadMinutes": 5, "opensAt": from - 5 * MINUTE, "endsAt": from + 30 * MINUTE,
        "channel": null, "inviteOnly": true, "people": ["mira"], "roles": [],
        "createdBy": "eli", "status": "scheduled", "locked": false, "call": null,
        "invited": invited, "hosts": false, "early": false, "copied": false,
    })
}

fn meetings(all: &[Value]) -> Value {
    json!({"meetings": all, "own": [], "waiting": []})
}

fn way_back(tx: &Value, result: &str) -> String {
    let tx = tx.as_str().unwrap();
    format!("aulora://auth/callback?{result}&server=https%3A%2F%2Fchat.example.org&tx={tx}")
}

fn pending() -> Value {
    json!({
        "id": "p1", "service": "github", "account": {"id": "7", "name": "mira"},
        "access": "write", "picked": 0, "expiresAt": START + HOUR,
    })
}

/// Until the browser is open. Returns the mark of the visit.
fn go(app: &mut App) -> Value {
    app.call(|services, accounts, now| {
        services.connect(accounts, Service::Github, Access::Write, now)
    });
    let (ticket, body) = app.request("/connections/start");
    let page = json!({"url": "https://chat.example.org/v2/connections/go?k=1"});
    app.reply(ticket, 200, page.to_string());
    assert_eq!(app.pages.len(), 1);
    body["tx"].clone()
}

#[test]
fn an_account_is_connected_even_if_the_app_ends_meanwhile() {
    let mut app = App::online();
    let tx = go(&mut app);
    let goal = Goal::Connect(Service::Github, Access::Write);
    assert_eq!(*app.services.links().stage(), Stage::Away(goal));

    app.restart();
    assert_eq!(*app.services.links().stage(), Stage::Away(goal));
    // Any program can open such an address.
    app.returned(&way_back(&json!("f".repeat(64)), "code=abc"));
    assert!(!app.is_asked("/connections/collect"));

    app.returned(&way_back(&tx, "code=abc"));
    let (ticket, body) = app.request("/connections/collect");
    assert_eq!(body["code"], "abc");
    app.reply(ticket, 200, pending().to_string());
    let Stage::Asks(pending) = app.services.links().stage() else {
        panic!("{:?}", app.services.links().stage());
    };
    assert_eq!(pending.account.name, "mira");
    // The same address again does nothing.
    app.returned(&way_back(&tx, "code=abc"));
    assert!(!app.is_asked("/connections/collect"));

    app.reconnect();
    app.call(Services::agree);
    assert_eq!(app.left("connections.activate").len(), 1);
    app.done("connections.activate", json!(null));
    assert_eq!(*app.services.links().stage(), Stage::Idle);
    app.links(&[github("c1")]);
    assert!(app.services.links().active(Service::Github).is_some());
    assert!(app.is_asked("github.queue"));
}

#[test]
fn a_server_can_not_start_anything_with_the_address_of_a_provider() {
    for address in [
        r"\\\\host\share\a.exe",
        "file:///usr/bin/true",
        "file://host/share/a.exe",
        "javascript:alert(1)",
        "tel:+491234",
        "shortcuts://run-shortcut?name=x",
        "http://github.com/login/oauth/authorize",
    ] {
        let mut app = App::online();
        app.call(|services, accounts, now| {
            services.connect(accounts, Service::Github, Access::Write, now)
        });
        app.answer("/connections/start", json!({ "url": address }));
        assert!(app.pages.is_empty(), "{address}");
        let links = app.services.links();
        assert_eq!(*links.stage(), Stage::Idle);
        let why = links.problem().map(|problem| problem.message.clone());
        assert_eq!(why.as_deref(), Some(aulora_api_client::NOT_A_PAGE));
        // It can be tried again at once, and a restart remembers no visit.
        app.restart();
        assert_eq!(*app.services.links().stage(), Stage::Idle);
    }
}

#[test]
fn whoever_opens_the_first_page_late_is_online_all_the_same() {
    let mut app = App::online();
    app.asked.clear();
    app.frames.clear();
    // The connection has said its welcome long ago, and says it to nobody again.
    let (me, now) = (id("mira"), app.now());
    let (services, step) =
        Services::new(&mut app.accounts, app.number, me.clone(), Return::App, now);
    assert!(services.is_online());
    app.services = services;
    app.cabinet = Cabinet::new(&me);
    app.take(step);
    app.settle();
    app.links(&[github("c1")]);
    app.answer("github.queue", queue(7));
    assert!(app.services.github().queue().get().is_some());
    app.snapshot(
        "meetings",
        meetings(&[meeting("roadmap", START + HOUR, true)]),
    );
    assert!(app.services.meetings().is_live());
}

#[test]
fn what_is_said_in_conversations_wakes_nobody_here() {
    let app = App::connected();
    let concerns = |news: News| {
        let number = app.number;
        app.services.concerns(&Told::News { number, news })
    };
    let said = |stream: &str| News::Event {
        stream: stream.into(),
        seq: 1,
        kind: "message".into(),
        data: None,
    };
    assert!(!concerns(said("chat:general")) && !concerns(said("user:eli")));
    assert!(concerns(said("user:mira")) && concerns(said("meetings")));
    let done = News::Done {
        op: id("sent"),
        output: json!(null),
    };
    assert!(!concerns(done));
}

#[test]
fn a_browser_that_is_faster_than_the_disk_is_heard_all_the_same() {
    let mut app = App::online();
    let tx = go(&mut app);
    app.slow = true;
    app.restart();
    app.returned(&way_back(&tx, "code=abc"));
    assert!(!app.is_asked("/connections/collect"));
    app.slow = false;
    app.settle();
    assert!(app.is_asked("/connections/collect"));
}

#[test]
fn it_says_why_an_account_was_not_connected() {
    let mut app = App::online();
    let tx = go(&mut app);
    app.returned(&way_back(&tx, "error=wrong_account"));
    let links = app.services.links();
    assert_eq!(*links.stage(), Stage::Idle);
    assert!(links.problem().unwrap().message.contains("another account"));

    // Nobody came back within ten minutes.
    app.pages.clear();
    let tx = go(&mut app);
    for _ in 0..11 {
        app.pass(MINUTE);
    }
    assert_eq!(*app.services.links().stage(), Stage::Idle);
    app.returned(&way_back(&tx, "code=abc"));
    assert!(!app.is_asked("/connections/collect"));
}

#[test]
fn a_wrong_account_is_given_back() {
    let mut app = App::online();
    let tx = go(&mut app);
    app.returned(&way_back(&tx, "code=abc"));
    app.answer("/connections/collect", pending());
    app.call(Services::cancel);
    assert_eq!(app.left("connections.discard").len(), 1);
    assert_eq!(*app.services.links().stage(), Stage::Idle);
    assert!(app.left("connections.activate").is_empty());
}

#[test]
fn a_proof_that_is_missing_can_be_given_and_the_owner_tries_again() {
    let mut app = App::online();
    app.call(|services, accounts, now| services.register_app(accounts, None, now));
    let missing = failure(Code::ConfirmRequired, "Confirm that it’s you.");
    app.refuse("/github-app/start", &missing);
    let links = app.services.links();
    assert_eq!(links.problem(), Some(&missing));
    assert_eq!(*links.stage(), Stage::Idle);
    app.call(|services, accounts, now| services.register_app(accounts, None, now));
    let (ticket, body) = app.request("/github-app/start");
    app.reply(ticket, 200, json!({"url": "https://x.example"}).to_string());
    app.returned(&way_back(&body["tx"], "done=github-app"));
    assert!(app.is_asked("connections.setup"));
    assert!(app.told()[0].contains("registered"));
}

#[test]
fn the_queue_is_there_after_a_restart_and_goes_with_its_connection() {
    let mut app = App::connected();
    app.answer("github.queue", queue(7));
    app.pass(HOUR);
    app.restart();
    let kept = app.services.github().queue();
    assert_eq!(kept.get().unwrap().items[0].item.number, 7);
    assert!(app.now().unix - kept.at().unwrap() >= HOUR);

    // Meanwhile somebody connected another account elsewhere.
    app.reconnect();
    app.links(&[github("c9")]);
    assert_eq!(app.services.github().queue().get(), None);
    app.restart();
    assert_eq!(app.services.github().queue().get(), None);
}

#[test]
fn an_answer_for_the_last_account_shows_nowhere() {
    let mut app = App::connected();
    let (late, _) = app.request("github.queue");
    app.event("user:mira", "connection", json!({"service": "github"}));
    app.links(&[github("c9")]);
    app.reply(late, 200, queue(7).to_string());
    assert_eq!(app.services.github().queue().get(), None);
    app.answer("github.queue", queue(8));
    let queue = app.services.github().queue().get().unwrap();
    assert_eq!(queue.items[0].item.number, 8);
}

#[test]
fn what_someone_may_no_longer_see_goes_from_the_screen() {
    let mut app = App::connected();
    let open = |services: &mut Services, accounts: &mut Accounts, again, now| {
        services.open_thread(accounts, &subject(), again, now)
    };
    app.call(|services, accounts, now| open(services, accounts, false, now));
    app.answer("/github/item", detail());
    let page = json!({"items": [comment(1)], "more": false});
    app.answer("/github/comments", page);
    // A second window opens the same, and nothing is asked twice.
    app.asked.clear();
    app.call(|services, accounts, now| open(services, accounts, false, now));
    assert!(!app.is_asked("/github/item"));

    // GitHub is away for a moment, so what is there stays.
    app.call(|services, accounts, now| open(services, accounts, true, now));
    app.refuse("/github/item", &failure(Code::Unavailable, "Later."));
    let thread = app.services.github().thread(&subject()).unwrap();
    assert!(thread.detail.get().is_some() && thread.detail.problem().is_some());

    app.call(|services, accounts, now| open(services, accounts, true, now));
    let gone = failure(Code::NotFound, "That doesn’t exist there.");
    app.refuse("/github/item", &gone);
    app.refuse("/github/comments", &gone);
    let thread = app.services.github().thread(&subject()).unwrap();
    assert_eq!(thread.detail.get(), None);
    assert!(thread.comments.items().is_empty());
}

#[test]
fn a_comment_is_never_lost_and_never_called_sent_too_early() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.open_thread(accounts, &subject(), false, now));
    let page = json!({"items": [comment(1)], "more": false});
    app.answer("/github/comments", page);
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    app.call(|services, accounts, now| services.typed(accounts, &name, " Fine. ".into(), now));
    app.restart();
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    assert_eq!(app.services.draft(&name), Some(" Fine. "));

    app.call(|services, accounts, now| services.comment(accounts, &subject(), now));
    assert_eq!(app.services.draft(&name), Some(""));
    assert_eq!(app.services.letters()[0].standing, Standing::Waiting);
    // Still without a connection, the app ends again.
    app.restart();
    assert_eq!(app.services.letters().len(), 1);
    assert_eq!(app.outbox[0].args["body"], "Fine.");

    app.reconnect();
    app.links(&[github("c1")]);
    app.deliver(json!("m1"));
    assert_eq!(app.services.letters()[0].standing, Standing::Sending);
    app.answer("github.sent", json!({"state": "sending"}));
    app.event("user:mira", "github.comment", json!({"id": "m1"}));
    let refused = json!({"state": "failed", "message": "This conversation is locked."});
    app.answer("github.sent", refused);
    let why = Standing::Refused("This conversation is locked.".into());
    assert_eq!(app.services.letters()[0].standing, why);
    assert!(app.told()[0].contains("locked"));

    // They unlock it, and the same words go once more.
    let op = app.services.letters()[0].op.clone();
    app.call(|services, accounts, now| services.try_again(accounts, &op, now));
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    app.call(|services, accounts, now| services.open_thread(accounts, &subject(), false, now));
    let page = json!({"items": [comment(1)], "more": false});
    app.answer("/github/comments", page);
    app.deliver(json!("m2"));
    app.answer(
        "github.sent",
        json!({"state": "sent", "url": "https://x.example"}),
    );
    assert!(app.services.letters().is_empty());
    let page = json!({"items": [comment(1), comment(2)], "more": false});
    app.answer("/github/comments", page);
    let thread = app.services.github().thread(&subject()).unwrap();
    assert_eq!(thread.comments.items().len(), 2);
}

#[test]
fn a_comment_that_was_removed_goes_when_another_one_arrives() {
    let mut app = App::connected();
    let page = |all: std::ops::RangeInclusive<u64>, more: bool| {
        let items: Vec<_> = all.map(comment).collect();
        json!({"items": items, "more": more})
    };
    app.call(|services, accounts, now| services.open_thread(accounts, &subject(), false, now));
    app.answer("/github/comments", page(1..=50, true));
    app.call(|services, accounts, now| services.more_talk(accounts, &subject(), now));
    app.answer("/github/comments", page(51..=53, false));

    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine.".into(), now));
    app.call(|services, accounts, now| services.comment(accounts, &subject(), now));
    app.deliver(json!("m1"));
    app.answer(
        "github.sent",
        json!({"state": "sent", "url": "https://x.example"}),
    );
    // Somebody has removed the second and the 52nd, so one has moved to the first page.
    let numbers = |all: &[u64]| {
        all.iter()
            .map(|number| comment(*number))
            .collect::<Vec<_>>()
    };
    let mut first: Vec<u64> = (1..=51).collect();
    first.remove(1);
    app.answer(
        "/github/comments",
        json!({"items": numbers(&first), "more": true}),
    );
    app.answer(
        "/github/comments",
        json!({"items": numbers(&[53, 54]), "more": false}),
    );
    let thread = app.services.github().thread(&subject()).unwrap();
    let shown: Vec<u64> = thread.comments.items().iter().map(|one| one.id).collect();
    let expected: Vec<u64> = first.into_iter().chain([53, 54]).collect();
    assert_eq!(shown, expected);
    // Nothing more is asked for.
    assert!(!app.is_asked("/github/comments"));
}

#[test]
fn whoever_wrote_a_comment_decides_when_nobody_knows_whether_it_arrived() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.open_thread(accounts, &subject(), false, now));
    let page = |all: &[u64]| {
        let items: Vec<_> = all.iter().map(|number| comment(*number)).collect();
        json!({"items": items, "more": false})
    };
    app.answer("/github/comments", page(&[1]));
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine.".into(), now));
    app.call(|services, accounts, now| services.comment(accounts, &subject(), now));
    app.deliver(json!("m1"));
    app.answer("github.sent", json!({"state": "unsure"}));
    let told = app.told();
    assert!(told[0].contains("may be there already"), "{told:?}");
    assert!(!told[0].contains("didn’t work"), "{told:?}");
    // What is on GitHub is loaded again, so that they can look.
    app.answer("/github/comments", page(&[1, 2]));
    let letter = &app.services.letters()[0];
    assert!(matches!(&letter.standing, Standing::Refused(why) if why.contains("Look there")));
    let op = letter.op.clone();
    app.call(|services, accounts, now| services.give_up(accounts, &op, now));
    assert!(app.services.letters().is_empty());
    assert!(app.outbox.is_empty());
}

#[test]
fn a_draft_that_nobody_has_opened_is_known_after_a_start() {
    let mut app = App::connected();
    assert_eq!(app.services.has_drafts(), Some(false));
    let unsaved = |app: &App| has_unsaved(&app.store, &id("mira")).unwrap();
    assert!(!unsaved(&app) && app.services.unsaved_mark().is_none());
    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine.".into(), now));
    assert_eq!(app.services.has_drafts(), Some(true));
    let mark = app.services.unsaved_mark();
    assert!(unsaved(&app) && mark.is_some());
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine!".into(), now));
    assert_ne!(app.services.unsaved_mark(), mark);
    app.restart();
    assert!(unsaved(&app) && app.services.unsaved_mark().is_some());
    assert_eq!(app.services.has_drafts(), Some(true));
    // It was read, so nobody writes over it without knowing.
    assert_eq!(app.services.draft(&name), Some("Fine!"));
    app.call(|services, accounts, now| services.typed(accounts, "meeting", "{}".into(), now));
    app.call(|services, accounts, now| services.typed(accounts, &name, String::new(), now));
    assert_eq!(app.services.has_drafts(), Some(true));
    app.restart();
    app.call(|services, accounts, now| services.typed(accounts, "meeting", String::new(), now));
    assert_eq!(app.services.has_drafts(), Some(false));
    assert!(!unsaved(&app) && app.services.unsaved_mark().is_none());
    app.restart();
    assert_eq!(app.services.has_drafts(), Some(false));
}

#[test]
fn what_github_refuses_is_still_there_after_a_start() {
    let mut app = App::connected();
    let unsaved = |app: &App| has_unsaved(&app.store, &id("mira")).unwrap();
    let standing = |app: &App| app.services.letters()[0].standing.clone();
    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine.".into(), now));
    app.call(|services, accounts, now| services.comment(accounts, &subject(), now));
    app.deliver(json!("m1"));
    // The app ends before GitHub has answered. The server goes on, so nothing is lost yet.
    app.restart();
    assert_eq!(standing(&app), Standing::Sending);
    assert!(!unsaved(&app));
    app.reconnect();
    let refused = json!({"state": "failed", "message": "This conversation is locked."});
    app.answer("github.sent", refused);
    let why = Standing::Refused("This conversation is locked.".into());
    assert_eq!(standing(&app), why);
    let mark = app.services.unsaved_mark();
    assert!(unsaved(&app) && mark.is_some());

    app.restart();
    assert_eq!(standing(&app), why);
    assert_eq!(app.services.has_drafts(), Some(true));
    let letter = app.services.letters()[0].clone();
    let today = local(START, &|_| 0).0;
    assert_eq!(letter.wish.text(today, &|_| 0).unwrap(), "Fine.");
    app.call(|services, accounts, now| services.try_again(accounts, &letter.op, now));
    // The outbox has it now, and only that.
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    assert!(!unsaved(&app) && app.services.unsaved_mark().is_none());
    app.restart();
    assert_eq!(app.services.letters().len(), 1);

    // The server has forgotten it meanwhile, so nobody knows.
    app.reconnect();
    app.deliver(json!("m2"));
    app.refuse("github.sent", &failure(Code::NotFound, "Not here."));
    assert!(standing(&app).words().contains("Look there"));
    let op = app.services.letters()[0].op.clone();
    app.call(|services, accounts, now| services.give_up(accounts, &op, now));
    app.restart();
    assert!(app.services.letters().is_empty() && !unsaved(&app));
}

fn write(app: &mut App, name: &str, text: &str) {
    app.call(|services, accounts, now| services.typed(accounts, name, text.into(), now));
}

fn send(app: &mut App) {
    app.call(|services, accounts, now| services.comment(accounts, &subject(), now));
}

#[test]
fn a_comment_is_in_the_draft_or_in_the_outbox_whenever_the_app_ends() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    app.slow = true;
    send(&mut app);
    // The field is empty at once, and nobody can send it twice.
    assert_eq!(app.services.draft(&name), Some(""));
    assert!(app.services.is_sending(&name));
    send(&mut app);
    assert_eq!(app.leaving(), 1);
    app.crash();
    assert!(app.outbox.is_empty());
    assert_eq!(app.services.draft(&name), Some("Fine."));

    // Now it ends right after the outbox has it, before anybody hears of that.
    app.slow = true;
    send(&mut app);
    app.disk_only(1);
    app.crash();
    assert_eq!(app.outbox.len(), 1);
    assert_eq!(app.services.has_drafts(), Some(false));
    assert!(!has_unsaved(&app.store, &id("mira")).unwrap());
}

#[test]
fn the_next_comment_is_stored_while_the_one_before_leaves() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    app.slow = true;
    send(&mut app);
    write(&mut app, &name, "And another.");
    // One at a time, so that nothing leaves twice. The words stay in the field.
    send(&mut app);
    assert_eq!(app.leaving(), 1);
    assert!(app.told()[0].contains("still being saved"));
    assert_eq!(app.services.draft(&name), Some("And another."));
    // The disk has both, and the app ends before it hears of either.
    app.disk_only(app.queue.len());
    app.crash();
    assert_eq!(app.outbox.len(), 1);
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    assert_eq!(app.services.draft(&name), Some("And another."));
    send(&mut app);
    let bodies: Vec<_> = app.outbox.iter().map(|one| &one.args["body"]).collect();
    assert_eq!(bodies, ["Fine.", "And another."]);
    assert_eq!(app.services.has_drafts(), Some(false));
}

/// GitHub or Google can refuse it long after the server has taken it.
#[test]
fn what_the_server_has_taken_is_there_whenever_the_app_ends() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    send(&mut app);
    // The outbox is done with it, and nobody else has heard of that.
    app.server_takes(&json!("m1"));
    app.crash();
    assert!(app.outbox.is_empty());
    assert_eq!(app.services.letters()[0].standing, Standing::Sending);
    app.reconnect();
    let refused = json!({"state": "failed", "message": "This conversation is locked."});
    app.answer("github.sent", refused);
    let letter = app.services.letters()[0].clone();
    assert_eq!(letter.standing.words(), "This conversation is locked.");
    let today = local(START, &|_| 0).0;
    assert_eq!(letter.wish.text(today, &|_| 0).unwrap(), "Fine.");
    assert!(has_unsaved(&app.store, &id("mira")).unwrap());
    app.call(|services, accounts, now| services.give_up(accounts, &letter.op, now));
    app.restart();
    assert!(app.services.letters().is_empty());
    assert!(!has_unsaved(&app.store, &id("mira")).unwrap());
}

#[test]
fn a_comment_leaves_with_its_last_letter() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    app.slow = true;
    write(&mut app, &name, "Fine.");
    send(&mut app);
    assert!(app.outbox.is_empty());
    app.slow = false;
    app.settle();
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    assert_eq!(app.outbox[0].args["account"], "7");
    assert_eq!(app.services.draft(&name), Some(""));
    app.restart();
    assert_eq!(app.services.has_drafts(), Some(false));
    // Only what is in the list of drafts is read by itself. A page asks for its own.
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    assert_eq!(app.services.draft(&name), Some(""));
}

#[test]
fn a_full_outbox_gives_the_words_back() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    app.full = Some("Too many changes are waiting.".into());
    send(&mut app);
    assert_eq!(app.services.draft(&name), Some("Fine."));
    assert!(app.services.letters().is_empty());
    assert_eq!(app.told(), ["Too many changes are waiting."]);

    // Somebody has written the next one meanwhile. Then the first can be sent from the page.
    app.slow = true;
    send(&mut app);
    write(&mut app, &name, "And another.");
    app.slow = false;
    app.settle();
    assert_eq!(app.services.draft(&name), Some("And another."));
    let refused = |app: &App| {
        let letter = &app.services.letters()[0];
        assert_eq!(letter.standing.words(), "Too many changes are waiting.");
        letter.op.clone()
    };
    refused(&app);
    app.restart();
    assert_eq!(app.services.draft(&name), Some("And another."));
    let op = refused(&app);
    app.full = None;
    app.call(|services, accounts, now| services.try_again(accounts, &op, now));
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    app.restart();
    assert_eq!(app.services.letters().len(), 1);
    assert_eq!(app.services.letters()[0].standing, Standing::Waiting);
}

#[test]
fn a_comment_without_room_is_on_the_disk_before_anybody_hears_of_it() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    let today = local(START, &|_| 0).0;
    let text = |app: &App| {
        let letters = app.services.letters();
        let texts = letters.iter().map(|one| one.wish.text(today, &|_| 0));
        texts.map(Option::unwrap).collect::<Vec<_>>()
    };
    app.full = Some("Too many changes are waiting.".into());
    write(&mut app, &name, "Fine.");
    app.slow = true;
    send(&mut app);
    write(&mut app, &name, "And another.");
    app.disk_only(app.queue.len());
    app.crash();
    assert!(app.outbox.is_empty());
    assert_eq!(app.services.draft(&name), Some("And another."));
    assert_eq!(text(&app), ["Fine."]);
    let letter = app.services.letters()[0].clone();
    assert!(letter.standing.words().contains("wasn’t sent"));
    assert!(has_unsaved(&app.store, &id("mira")).unwrap());

    // Nobody has typed the next ones, and it isn't there twice.
    app.call(|services, accounts, now| services.give_up(accounts, &letter.op, now));
    app.slow = true;
    send(&mut app);
    app.disk_only(1);
    app.crash();
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    assert_eq!(app.services.draft(&name), Some(""));
    assert_eq!(text(&app), ["And another."]);

    // Whoever does hear of it has them in the field again, and only there.
    app.full = None;
    let op = app.services.letters()[0].op.clone();
    app.call(|services, accounts, now| services.try_again(accounts, &op, now));
    assert_eq!(app.outbox[0].args["body"], "And another.");
    app.full = Some("Too many changes are waiting.".into());
    write(&mut app, &name, "A third.");
    send(&mut app);
    app.restart();
    assert_eq!(app.services.draft(&name), Some("A third."));
    assert_eq!(text(&app), ["And another."]);
}

#[test]
fn what_is_written_while_a_comment_leaves_stays() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    app.slow = true;
    send(&mut app);
    write(&mut app, &name, "And another.");
    app.slow = false;
    app.settle();
    assert_eq!(app.outbox[0].args["body"], "Fine.");
    assert_eq!(app.services.draft(&name), Some("And another."));
    app.restart();
    assert_eq!(app.services.draft(&name), Some("And another."));
}

#[test]
fn a_draft_that_could_not_be_read_is_not_written_over() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "From before.");
    app.locked = true;
    app.restart();
    // Nobody knows, and nobody says that there is nothing.
    app.call(|services, accounts, now| services.open_draft(accounts, &name, now));
    assert_eq!(app.services.draft(&name), None);
    assert_eq!(app.services.has_drafts(), None);
    assert!(app.services.is_draft_unknown(&name));
    write(&mut app, &name, "And now.");
    send(&mut app);
    assert_eq!(app.services.draft(&name), None);
    // Nobody can give up what the device doesn't even let anybody touch.
    let start = |app: &mut App| {
        app.call(|services, accounts, now| services.start_without_draft(accounts, &name, now));
    };
    start(&mut app);
    assert!(app.services.is_draft_unknown(&name));
    app.locked = false;
    app.reconnect();
    assert!(!app.services.is_draft_unknown(&name));
    assert_eq!(app.services.draft(&name), Some("From before."));
    // It can be read, so nothing is given up any more.
    start(&mut app);
    assert_eq!(app.services.draft(&name), Some("From before."));
}

#[test]
fn somebody_can_start_without_a_draft_that_nobody_can_read() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "From before.");
    app.damaged = Some(name.clone());
    app.restart();
    assert!(app.services.is_draft_unknown(&name));
    // Whoever signs out is still asked.
    assert_eq!(app.services.has_drafts(), Some(true));
    app.call(|services, accounts, now| services.start_without_draft(accounts, &name, now));
    assert_eq!(app.services.draft(&name), Some(""));
    write(&mut app, &name, "Anew.");
    app.restart();
    assert_eq!(app.services.draft(&name), Some("Anew."));
}

#[test]
fn a_form_from_another_version_is_only_given_up_by_somebody() {
    let mut app = App::connected();
    write(&mut app, "event", "{newer");
    app.call(|services, accounts, now| services.odd_draft(accounts, "event", now));
    assert!(app.services.is_draft_unknown("event"));
    write(&mut app, "event", "{}");
    app.restart();
    assert_eq!(app.services.draft("event"), Some("{newer"));
    app.call(|services, accounts, now| services.odd_draft(accounts, "event", now));
    app.call(|services, accounts, now| services.start_without_draft(accounts, "event", now));
    assert_eq!(app.services.draft("event"), Some(""));
    write(&mut app, "event", "{}");
    assert_eq!(app.services.draft("event"), Some("{}"));
}

#[test]
fn whoever_types_before_the_device_has_answered_gets_both() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "From before.");
    app.slow = true;
    app.restart();
    write(&mut app, &name, "And now.");
    app.slow = false;
    app.settle();
    let both = "From before.\n\nAnd now.";
    assert_eq!(app.services.draft(&name), Some(both));
    // Nobody knew yet which account is connected when they typed that.
    let unknown = Some(("mira", UNKNOWN_AUTHOR));
    assert_eq!(app.services.other_commenter(&subject()), unknown);
    app.restart();
    assert_eq!(app.services.draft(&name), Some(both));
    assert_eq!(app.services.other_commenter(&subject()), unknown);
}

#[test]
fn the_store_can_open_a_moment_after_the_connection() {
    let mut app = App::connected();
    write(&mut app, "event", "{}");
    app.locked = true;
    app.restart();
    app.reconnect();
    assert_eq!(app.services.has_drafts(), None);
    app.locked = false;
    app.pass(1000);
    assert_eq!(app.services.has_drafts(), Some(true));
    assert_eq!(app.services.draft("event"), Some("{}"));
}

#[test]
fn many_long_comments_that_github_refuses_are_all_kept() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    let long = "x".repeat(63_000);
    for number in 0..20 {
        write(&mut app, &name, &format!("{number} {long}"));
        send(&mut app);
        app.deliver(json!(format!("m{number}")));
        let refused = json!({"state": "failed", "message": "This conversation is locked."});
        app.answer("github.sent", refused);
    }
    app.restart();
    assert_eq!(app.services.letters().len(), 20);
    // One goes, and the others stay.
    let op = app.services.letters()[3].op.clone();
    app.call(|services, accounts, now| services.give_up(accounts, &op, now));
    app.restart();
    assert_eq!(app.services.letters().len(), 19);
    assert!(app.services.letters().iter().all(|one| one.op != op));
    for letter in app.services.letters().to_vec() {
        app.call(|services, accounts, now| services.give_up(accounts, &letter.op, now));
    }
    assert!(!has_unsaved(&app.store, &id("mira")).unwrap());
}

#[test]
fn a_question_that_fails_is_asked_again_until_somebody_knows() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    send(&mut app);
    app.deliver(json!("m1"));
    app.answer("github.sent", json!({"state": "sending"}));
    app.event("user:mira", "github.comment", json!({"id": "m1"}));
    // The end was heard, and only the question about it fails.
    let busy = failure(Code::Unavailable, "Not now.");
    app.refuse("github.sent", &busy);
    assert!(!app.is_asked("github.sent"));
    for _ in 0..3 {
        app.pass(MINUTE);
        app.refuse("github.sent", &busy);
    }
    app.pass(MINUTE);
    let done = json!({"state": "sent", "url": "https://x.example"});
    app.answer("github.sent", done);
    assert!(app.services.letters().is_empty());
    app.pass(HOUR);
    assert!(!app.is_asked("github.sent"));
}

#[test]
fn a_comment_goes_out_with_another_account_only_if_somebody_says_so() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    send(&mut app);
    // The server refuses it, because the account is another one by now.
    let mut other = github("c9");
    other["account"] = json!({"id": "8", "name": "mira-at-home"});
    app.event("user:mira", "connection", json!({}));
    app.links(&[other]);
    app.outbox[0].failed = Some("This was written with another account.".into());
    app.hand_outbox();
    let accounts = |app: &App| -> Vec<String> {
        let all = app.outbox.iter();
        all.map(|one| one.args["account"].as_str().unwrap().to_owned())
            .collect()
    };
    // The usual way changes nothing about who has written it.
    let op = app.services.letters()[0].op.clone();
    app.call(|services, accounts, now| services.try_again(accounts, &op, now));
    assert_eq!(accounts(&app), ["7"]);
    app.outbox[0].failed = Some("This was written with another account.".into());
    app.hand_outbox();

    // Somebody reads the other name, and says yes to that one.
    let letter = app.services.letters()[0].clone();
    assert_eq!(app.services.other_author(&letter), Some("mira-at-home"));
    let send_as = |app: &mut App, name: &str| {
        app.call(|services, accounts, now| services.send_as(accounts, &letter.op, name, now));
    };
    send_as(&mut app, "somebody-else");
    assert_eq!(accounts(&app), ["7"]);
    send_as(&mut app, "mira-at-home");
    assert_eq!(accounts(&app), ["8"]);
    let letters = app.services.letters();
    assert_eq!(letters.len(), 1);
    assert_eq!(app.services.other_author(&letters[0]), None);
}

/// It was never sent, so no server has seen with which account it was begun.
#[test]
fn a_comment_that_was_begun_with_another_account_waits_for_a_yes() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    write(&mut app, &name, "Fine.");
    assert_eq!(app.services.commenter(), Some("mira"));
    assert_eq!(app.services.other_commenter(&subject()), None);
    app.restart();
    app.reconnect();
    let mut other = github("c9");
    other["account"] = json!({"id": "8", "name": "mira-at-home"});
    app.links(&[other]);
    // Whoever goes on with it doesn't begin it anew.
    write(&mut app, &name, "Fine, and more.");
    assert_eq!(
        app.services.other_commenter(&subject()),
        Some(("mira-at-home", OTHER_AUTHOR))
    );
    send(&mut app);
    let send_as = |app: &mut App, name: &str| {
        app.call(|services, accounts, now| services.comment_as(accounts, &subject(), name, now));
    };
    send_as(&mut app, "somebody-else");
    assert!(app.outbox.is_empty());
    assert_eq!(app.services.draft(&name), Some("Fine, and more."));
    let told = app.told();
    let is_said = |words: &&str| words.starts_with("It isn’t clear with which GitHub account");
    assert!(told.iter().any(is_said), "{told:?}");
    send_as(&mut app, "mira-at-home");
    assert_eq!(app.outbox[0].args["account"], "8");

    // The next one there is begun with this account, also after a start.
    write(&mut app, &name, "Once more.");
    app.restart();
    assert_eq!(app.services.other_commenter(&subject()), None);
    // Nobody has written which account it is, so nobody is asked about that.
    write(&mut app, &name, "");
    assert_eq!(app.services.has_drafts(), Some(false));
    assert!(!has_unsaved(&app.store, &id("mira")).unwrap());
}

/// The words and their account are one draft, so the device has both or neither. One without an account
/// can still be there, such as from before this was so.
#[test]
fn a_restored_comment_that_names_no_account_waits_for_a_yes() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    let slot = format!("connections.draft.{name}");
    write(&mut app, &name, "Fine.");
    let kept = app.store.draft("user:mira", &slot).unwrap();
    let both: Value = serde_json::from_str(&kept.text).unwrap();
    assert_eq!(both, json!({"account": "7", "text": "Fine."}));

    let saved = app
        .store
        .save_draft("user:mira", &slot, kept.revision, "Fine.");
    assert!(saved.is_ok());
    app.restart();
    assert_eq!(app.services.draft(&name), Some("Fine."));
    // Whoever goes on with it doesn't begin it.
    write(&mut app, &name, "Fine, and more.");
    app.restart();
    let unknown = Some(("mira", UNKNOWN_AUTHOR));
    assert_eq!(app.services.other_commenter(&subject()), unknown);
    send(&mut app);
    assert!(app.outbox.is_empty());
    app.call(|services, accounts, now| services.comment_as(accounts, &subject(), "mira", now));
    assert_eq!(app.outbox[0].args["account"], "7");
    assert_eq!(app.outbox[0].args["body"], "Fine, and more.");
}

#[test]
fn an_event_that_google_refuses_is_kept_and_can_be_copied() {
    let mut app = App::connected();
    let day = |date: &str| When::Day { date: date.into() };
    let draft = Draft {
        title: "Lunch".into(),
        description: "Bring maps".into(),
        location: "Hut".into(),
        start: day("2027-01-16"),
        end: day("2027-01-17"),
    };
    let wish = Wish::Create {
        calendar: id("work"),
        draft,
    };
    app.call(|services, accounts, now| services.change_event(accounts, wish, "event.new", now));
    app.deliver(json!({"id": "w1", "event": "e1"}));
    let refused = json!({"state": "failed", "message": "Google says no."});
    app.answer("calendar.write", refused);
    app.restart();
    let letter = &app.services.letters()[0];
    assert_eq!(letter.standing.words(), "Google says no.");
    let today = local(START, &|_| 0).0;
    let text = letter.wish.text(today, &|_| 0).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(
        (lines[0], lines[2], lines[3]),
        ("Lunch", "Hut", "Bring maps")
    );
}

#[test]
fn an_answer_and_a_change_of_a_series_go_out_with_the_time_that_was_meant() {
    let mut app = App::connected();
    let start = When::Time {
        at: START + HOUR,
        zone: "Etc/UTC".into(),
    };
    let wish = Wish::Respond {
        calendar: id("work"),
        event: "dinner".into(),
        version: "v1".into(),
        series_version: Some("s1".into()),
        title: "Dinner".into(),
        reach: Reach::One,
        at: Some(start.clone()),
        answer: Answer::Tentative,
        note: "Maybe late".into(),
        notify: false,
    };
    app.call(|services, accounts, now| services.change_event(accounts, wish, "", now));
    let sent = &app.outbox[0];
    assert_eq!(sent.name, "calendar.respond");
    assert_eq!(sent.args["answer"], "tentative");
    assert_eq!(sent.args["seriesVersion"], "s1");
    assert_eq!(
        sent.args["at"],
        json!({"at": START + HOUR, "zone": "Etc/UTC"})
    );
    // Every change of an event has this version under the same name, and the server reads it there.
    let delete = Wish::Delete {
        calendar: id("work"),
        event: "dinner".into(),
        version: "v1".into(),
        series_version: Some("s1".into()),
        title: "Dinner".into(),
        notify: false,
        reach: Reach::All,
        at: Some(start.clone()),
    };
    let update = Wish::Update {
        calendar: id("work"),
        event: "dinner".into(),
        version: "v1".into(),
        series_version: Some("s1".into()),
        draft: Draft {
            title: "Dinner".into(),
            description: String::new(),
            location: String::new(),
            start: start.clone(),
            end: start.clone(),
        },
        notify: false,
        reach: Reach::All,
        at: Some(start.clone()),
    };
    for wish in [delete, update] {
        let mut app = App::connected();
        app.call(|services, accounts, now| services.change_event(accounts, wish, "", now));
        assert_eq!(app.outbox[0].args["seriesVersion"], "s1");
    }
    // Whatever is refused can be copied, also after a restart.
    app.deliver(json!({"id": "w1", "event": "dinner"}));
    app.answer(
        "calendar.write",
        json!({"state": "failed", "message": "It has moved."}),
    );
    app.restart();
    let letter = &app.services.letters()[0];
    assert_eq!(letter.wish.words(), "Answering “Dinner”");
    let text = letter.wish.text(local(START, &|_| 0).0, &|_| 0);
    assert_eq!(text.as_deref(), Some("Maybe late"));

    // What an older version kept has no reach yet.
    let old = json!({"Delete": {"calendar": "work", "event": "e1", "version": "v1",
        "title": "Lunch", "notify": false}});
    let old: Wish = serde_json::from_value(old).unwrap();
    assert_eq!(old.words(), "Deleting “Lunch”");
    let Wish::Delete { reach, at, .. } = old else {
        panic!("another wish");
    };
    assert_eq!((reach, at), (Reach::One, None));
}

#[test]
fn a_refusal_of_the_outbox_can_be_given_up() {
    let mut app = App::connected();
    let draft = Draft {
        title: "Lunch".into(),
        description: String::new(),
        location: String::new(),
        start: When::Day {
            date: "2027-01-16".into(),
        },
        end: When::Day {
            date: "2027-01-17".into(),
        },
    };
    let wish = Wish::Create {
        calendar: id("work"),
        draft,
    };
    app.call(|services, accounts, now| services.change_event(accounts, wish, "event.new", now));
    app.outbox[0].failed = Some("Allow Aulora to make changes first.".into());
    app.hand_outbox();
    let letter = &app.services.letters()[0];
    assert_eq!(letter.wish.words(), "Creating “Lunch”");
    assert!(letter.standing.words().starts_with("Allow"));
    let op = letter.op.clone();
    app.call(|services, accounts, now| services.give_up(accounts, &op, now));
    assert!(app.outbox.is_empty() && app.services.letters().is_empty());
}

const PULL: &str = "https://github.com/ridgeline/maps/pull/7";

fn pull(title: &str) -> Value {
    json!({"url": PULL, "title": title, "kind": "pull", "state": "open"})
}

/// The title under a message, and whether its author showed it to everyone.
fn under(app: &App, message: &str) -> Vec<(String, bool)> {
    let shown = app.services.linked().of(&id(message));
    let shown = shown
        .iter()
        .map(|one| (one.shared.title.clone(), one.by_author));
    shown.collect()
}

fn see(app: &mut App, message: &str) {
    let seen = [
        (id(message), format!("See {PULL}")),
        (id("other"), "Lunch?".into()),
    ];
    app.call(|services, accounts, now| services.see_messages(accounts, &seen, now));
}

#[test]
fn a_reader_without_an_account_sees_only_what_the_author_showed() {
    let mut app = App::online();
    app.links(&[]);
    see(&mut app, "m1");
    let (ticket, asked) = app.request("github.cards");
    // Nobody hears about a message without such a link.
    assert!(asked.to_string().contains("m1") && !asked.to_string().contains("other"));
    app.reply(ticket, 200, "[]".into());
    assert!(under(&app, "m1").is_empty());
    assert!(!app.is_asked("github/resolve"));
    assert!(app.services.linked().own(&id("m1")).is_empty());

    app.event("chat:general", "github", json!({"message": "m1"}));
    let shared = json!([{"message": "m1", "shared": pull("Faster maps")}]);
    app.answer("github.cards", shared);
    assert_eq!(under(&app, "m1"), [(String::from("Faster maps"), true)]);
}

#[test]
fn what_an_account_sees_goes_with_it() {
    let mut app = App::connected();
    see(&mut app, "m1");
    app.answer("github.cards", json!([]));
    app.answer(
        "github/resolve",
        json!([{"url": PULL, "now": pull("Secret plan")}]),
    );
    assert_eq!(under(&app, "m1"), [(String::from("Secret plan"), false)]);
    app.event("user:mira", "connection", json!({"service": "github"}));
    app.links(&[github("c9")]);
    assert!(under(&app, "m1").is_empty());
    // The other account can't see it.
    app.answer("github/resolve", json!([{"url": PULL, "now": null}]));
    assert!(under(&app, "m1").is_empty());
    app.close("workspace");
    assert!(app.services.linked().own(&id("m1")).is_empty());
}

#[test]
fn an_author_shows_a_title_after_reading_what_others_will_see() {
    let mut app = App::connected();
    see(&mut app, "m1");
    app.answer("github.cards", json!([]));
    app.call(|services, accounts, now| services.offer_link(accounts, id("m1"), PULL, now));
    let preview = json!({"id": "p1", "private": true, "shared": pull("Faster maps")});
    app.answer("github/preview", preview);
    let asks = |app: &App| {
        let mut says = app.says.iter().rev();
        says.find_map(|say| match say {
            Say::Offer { message, question } => Some((message.clone(), question.clone())),
            _ => None,
        })
    };
    let (message, question) = asks(&app).unwrap();
    assert_eq!(message, id("m1"));
    assert!(question.contains("“Faster maps”") && question.contains("private repository"));
    assert!(app.left("github.shareLink").is_empty());
    app.call(|services, accounts, now| services.answer_offer(accounts, true, now));
    let sent = app.left("github.shareLink");
    assert_eq!(sent[0]["args"], json!({"message": "m1", "preview": "p1"}));
    let op = id(sent[0]["op"].as_str().unwrap());
    let error = failure(Code::Conflict, "Look at it again first.");
    app.hear(Server::Failed { op, error });
    let why = Say::NotOffered {
        message: id("m1"),
        why: "Look at it again first.".into(),
    };
    assert!(app.says.contains(&why));

    // One question has one answer, and a no sends nothing.
    app.call(|services, accounts, now| services.answer_offer(accounts, true, now));
    app.call(|services, accounts, now| services.offer_link(accounts, id("m1"), PULL, now));
    let preview = json!({"id": "p2", "private": false, "shared": pull("Faster maps")});
    app.answer("github/preview", preview);
    app.call(|services, accounts, now| services.answer_offer(accounts, false, now));
    assert_eq!(app.left("github.shareLink").len(), 1);
    // The timer goes on, or nobody would be reminded of an event any more.
    assert!(app.wake.is_some());
}

#[test]
fn a_card_is_made_after_reading_what_others_will_see() {
    let mut app = App::connected();
    app.call(|services, accounts, now| services.open_making(accounts, PULL, now));
    let board = |name: &str, title: &str, archived: bool| {
        json!({"id": name, "name": title, "private": false, "archived": archived,
            "updatedAt": 1})
    };
    let boards = json!([
        board("z", "Zoo", false),
        board("old", "Attic", true),
        board("b", "barn", false),
    ]);
    app.snapshot("boards", boards);
    let names = |app: &App| {
        let making = app.services.making(PULL).unwrap();
        let boards = making.boards().unwrap().iter();
        boards.map(|one| one.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&app), ["barn", "Zoo"]);
    let column = |name: &str| json!({"id": name, "name": name});
    let columns = json!({"board": {"columns": [column("todo"), column("done")]}, "cards": []});
    app.snapshot("board:b", columns);
    // Nobody has read what others will see.
    let make = |app: &mut App| {
        let mut sent = None;
        app.call(|services, accounts, now| {
            let (op, step) = services.make_card(accounts, PULL, " Faster maps ", now);
            sent = op;
            step
        });
        sent
    };
    assert_eq!(make(&mut app), None);
    assert!(app.wake.is_some());
    let preview = json!({"id": "p1", "private": true, "shared": pull("Faster maps")});
    app.answer("github/preview", preview);
    let making = app.services.making(PULL).unwrap();
    assert_eq!(making.title(), Some("Faster maps"));
    let question = making.question().unwrap();
    assert!(question.starts_with("Everyone who can see the board will see “Faster maps”"));
    app.call(|services, accounts, now| services.choose_column(accounts, PULL, "done", now));
    let op = make(&mut app).unwrap();
    let args = json!({"board": "b", "column": "done", "title": "Faster maps", "githubLink": PULL});
    assert_eq!(app.left("board.create_card")[0]["args"], args);
    app.done("board.create_card", json!("c7"));
    assert_eq!(app.services.ended(&op), Some(Ok(json!("c7"))));

    // Another board has other columns.
    app.call(|services, accounts, now| services.choose_board(accounts, PULL, &id("z"), now));
    assert!(app.services.making(PULL).unwrap().columns().is_empty());
    assert_eq!(make(&mut app), None);
    // Another tab makes one from something else, and a third one from the same. This one stays as it is.
    let other = "https://github.com/ridgeline/maps/issues/12";
    for url in [other, PULL] {
        app.call(|services, accounts, now| services.open_making(accounts, url, now));
    }
    assert!(app.services.making(other).unwrap().title().is_none());
    let making = app.services.making(PULL).unwrap();
    assert_eq!(
        (making.title(), making.board()),
        (Some("Faster maps"), Some(&id("z")))
    );
    for url in [other, PULL] {
        app.call(|services, accounts, now| services.close_making(accounts, url, now));
    }
    assert!(app.services.making(other).is_none() && app.services.making(PULL).is_some());
    app.close("workspace");
    assert!(app.services.making(PULL).is_none());
}

#[test]
fn the_title_of_a_card_outlasts_its_form_until_the_card_is_there() {
    let mut app = App::connected();
    let name = card_draft(PULL);
    let open = |app: &mut App| {
        app.call(|services, accounts, now| services.open_making(accounts, PULL, now));
    };
    open(&mut app);
    assert_eq!(app.services.draft(&name), Some(""));
    let title = "Print the maps";
    app.call(|services, accounts, now| services.typed(accounts, &name, title.into(), now));
    // Its tab is closed.
    app.call(|services, accounts, now| services.close_making(accounts, PULL, now));
    assert!(app.services.making(PULL).is_none());
    assert_eq!(app.services.has_drafts(), Some(true));
    open(&mut app);
    assert_eq!(app.services.draft(&name), Some(title));

    let board = json!({"id": "b", "name": "Trail", "private": false, "archived": false,
        "updatedAt": 1});
    app.snapshot("boards", json!([board]));
    let columns = json!({"board": {"columns": [{"id": "todo", "name": "To do"}]}, "cards": []});
    app.snapshot("board:b", columns);
    let preview = json!({"id": "p1", "private": true, "shared": pull("Faster maps")});
    app.answer("github/preview", preview);
    app.call(|services, accounts, now| services.make_card(accounts, PULL, title, now).1);
    assert!(app.services.is_sending(&name));
    // The tab is closed again before the server has answered.
    app.call(|services, accounts, now| services.close_making(accounts, PULL, now));
    assert_eq!(app.services.draft(&name), Some(title));
    app.done("board.create_card", json!("c7"));
    assert_eq!(app.services.draft(&name), Some(""));
    assert_eq!(app.services.has_drafts(), Some(false));

    app.call(|services, accounts, now| services.typed(accounts, &name, title.into(), now));
    app.restart();
    assert!(has_unsaved(&app.store, &id("mira")).unwrap());
    assert_eq!(app.services.draft(&name), Some(title));
}

#[test]
fn a_title_that_is_only_a_number_can_be_copied_too() {
    let mut app = App::connected();
    let name = card_draft(PULL);
    app.call(|services, accounts, now| services.open_making(accounts, PULL, now));
    app.slow = true;
    app.call(|services, accounts, now| services.typed(accounts, &name, "404".into(), now));
    assert_eq!(app.services.unwritten_words(), ["404"]);
}

/// Nobody can do anything with IDs, days and time zones.
#[test]
fn of_a_form_only_what_somebody_has_written_can_be_copied() {
    let mut app = App::connected();
    app.slow = true;
    let words = |app: &mut App, name: &str, form: Value| {
        app.call(|services, accounts, now| services.typed(accounts, name, form.to_string(), now));
        let words = app.services.unwritten_words();
        app.call(|services, accounts, now| services.typed(accounts, name, String::new(), now));
        words
    };
    let event = |title: &str, place: &str, was: Value| {
        json!({
            "form": {
                "title": title, "place": place, "description": "", "zone": "Europe/Berlin",
                "times": {"first": "2027-03-01", "from": 600}, "was": was,
            },
            "typed": ["2027-03-01", "10:00", "2027-03-01", "11:00"],
            "calendar": "work", "of": null,
        })
    };
    let new = event("Pack the maps", "Boat house", Value::Null);
    let both = "Title: Pack the maps\nPlace: Boat house";
    assert_eq!(words(&mut app, "event", new), [both]);
    // They have only changed the title of this one.
    let was = json!({"title": "Pack", "location": "Boat house", "description": ""});
    let changed = event("Pack the maps", "Boat house", was);
    assert_eq!(words(&mut app, "event", changed), ["Pack the maps"]);
    let times_only = event("", "", Value::Null);
    assert!(words(&mut app, "event", times_only).is_empty());

    let meeting = json!({
        "form": {"title": "Pack the maps", "description": "Bring a lamp", "first": "2027-03-01",
            "people": ["theo"], "channel": "general"},
        "typed": ["2027-03-01", "10:00", "30", "5"], "of": "m1",
        "was": {"title": "Pack the maps", "description": "", "first": "2027-03-01"},
    });
    assert_eq!(words(&mut app, "meeting", meeting), ["Bring a lamp"]);
    // It is a title, even if it looks like something else.
    let name = card_draft(PULL);
    assert_eq!(words(&mut app, &name, json!({"a": 1})), ["{\"a\":1}"]);
}

#[test]
fn a_calendar_without_a_connection_shows_what_it_knows_and_reminds_once() {
    let mut app = App::connected();
    let from = START + 2 * HOUR;
    app.answer("calendar.list", work());
    app.answer("calendar.events", events(&[event("Call", from)]));
    app.restart();
    let today = (START, START + 12 * HOUR);
    app.call(|services, accounts, now| services.open_calendar(accounts, today, now));
    let entries = app.services.calendar().entries(today, &[], &|_| 0);
    assert_eq!(entries[0].title, "Call");
    assert!(
        app.services
            .calendar()
            .events(today)
            .unwrap()
            .at()
            .is_some()
    );

    let count = |app: &App| {
        let reminders = app.says.iter().filter(|say| matches!(say, Say::Remind(_)));
        reminders.count()
    };
    app.pass(HOUR);
    assert_eq!(count(&app), 0);
    // A phone gives this to its system, which shows it while the app is stopped.
    let ahead = |app: &App| app.services.calendar().ahead(app.now().unix);
    let next = ahead(&app);
    assert_eq!(next.len(), 1);
    assert_eq!((next[0].0, &*next[0].1.title), (from - 10 * MINUTE, "Call"));
    app.pass(50 * MINUTE + 100);
    assert_eq!(count(&app), 1);
    assert!(ahead(&app).is_empty());
    app.pass(MINUTE);
    app.call(Services::tick);
    assert_eq!(count(&app), 1);
}

#[test]
fn a_start_reminds_again_of_what_is_still_to_come() {
    let reminders = |app: &App| -> Vec<String> {
        let all = app.says.iter().filter_map(|say| match say {
            Say::Remind(entry) => Some(entry.title.clone()),
            _ => None,
        });
        all.collect()
    };
    let mut app = App::connected();
    let all = [
        event("Begun", START + 40 * MINUTE),
        event("Call", START + HOUR),
        event("Lunch", START + 2 * HOUR),
    ];
    app.answer("calendar.list", work());
    app.answer("calendar.events", events(&all));
    app.pass(30 * MINUTE + 100);
    app.pass(25 * MINUTE);
    assert_eq!(reminders(&app), ["Begun", "Call"]);
    app.restart();
    assert_eq!(reminders(&app), ["Call"]);
    app.pass(MINUTE);
    app.call(Services::tick);
    assert_eq!(reminders(&app), ["Call"]);

    // Another setting sends nothing at once, and a start knows it before it reminds.
    app.call(|services, accounts, now| services.set_reminder(accounts, Some(60), now));
    assert_eq!(reminders(&app), ["Call"]);
    app.call(|services, accounts, now| services.set_reminder(accounts, None, now));
    app.restart();
    assert!(reminders(&app).is_empty());
}

#[test]
fn an_event_that_was_moved_to_soon_still_reminds() {
    let reminders = |app: &App| -> Vec<String> {
        let all = app.says.iter().filter_map(|say| match say {
            Say::Remind(entry) => Some(entry.title.clone()),
            _ => None,
        });
        all.collect()
    };
    let mut app = App::connected();
    let call = START + HOUR;
    app.answer("calendar.list", work());
    let before = events(&[
        event("Call", call + 2 * HOUR),
        event("Lunch", call + 3 * HOUR),
    ]);
    app.answer("calendar.events", before);
    // The app is closed, and somebody brings the call forward. It starts five minutes before that.
    app.ticks += (55 * MINUTE).unsigned_abs();
    app.epoch += 55 * MINUTE;
    app.restart();
    assert!(reminders(&app).is_empty(), "what was kept is old");
    app.reconnect();
    app.links(&[github("c1"), calendar("c2", "write")]);
    app.answer("calendar.list", work());
    let now = events(&[event("Call", call), event("Lunch", call + 3 * HOUR)]);
    app.answer("calendar.events", now.clone());
    assert_eq!(reminders(&app), ["Call"]);
    // Once, however often the list comes.
    app.event("user:mira", "calendar", json!({}));
    app.answer("calendar.events", now);
    app.pass(MINUTE);
    app.call(Services::tick);
    assert_eq!(reminders(&app), ["Call"]);

    // The same while it runs. One that has begun by then comes too late.
    let soon = app.now().unix + 3 * MINUTE;
    app.event("user:mira", "calendar", json!({}));
    let moved = [
        event("Call", call),
        event("Lunch", soon),
        event("Gone", START),
    ];
    app.answer("calendar.events", events(&moved));
    assert_eq!(reminders(&app), ["Call", "Lunch"]);
}

#[test]
fn another_setting_reminds_of_nothing_at_once_whenever_the_events_come() {
    let count = |app: &App| {
        let reminders = app.says.iter().filter(|say| matches!(say, Say::Remind(_)));
        reminders.count()
    };
    let soon = events(&[event("Call", START + 30 * MINUTE)]);
    let mut app = App::connected();
    app.call(|services, accounts, now| services.set_reminder(accounts, Some(60), now));
    app.answer("calendar.list", work());
    app.answer("calendar.events", soon.clone());
    assert_eq!(count(&app), 0);

    let mut app = App::connected();
    app.answer("calendar.list", work());
    app.answer("calendar.events", soon.clone());
    app.call(|services, accounts, now| services.set_reminder(accounts, None, now));
    app.call(|services, accounts, now| services.set_reminder(accounts, Some(60), now));
    app.event("user:mira", "calendar", json!({}));
    app.answer("calendar.events", soon);
    assert_eq!(count(&app), 0);
}

#[test]
fn a_reminder_chosen_before_the_disk_answers_counts() {
    let mut app = App::connected();
    app.call(|services, accounts, now| services.set_reminder(accounts, Some(5), now));
    app.slow = true;
    app.restart();
    app.call(|services, accounts, now| services.set_reminder(accounts, None, now));
    app.slow = false;
    // Only now it says what was chosen before.
    app.settle();
    assert_eq!(app.services.calendar().reminder(), None);
    app.restart();
    assert_eq!(app.services.calendar().reminder(), None);
}

#[test]
fn a_reminder_goes_with_its_event_and_no_other() {
    let reminders = |app: &App| -> (Vec<String>, Vec<String>) {
        let mut all = (vec![], vec![]);
        for say in &app.says {
            match say {
                Say::Remind(entry) => all.0.push(entry.title.clone()),
                Say::Forget(entry) => all.1.push(entry.title.clone()),
                _ => {}
            }
        }
        all
    };
    let mut app = App::connected();
    let from = START + HOUR;
    let both = [event("Call", from), event("Lunch", from)];
    app.answer("calendar.list", work());
    app.answer("calendar.events", events(&both));
    app.pass(50 * MINUTE + 100);
    assert_eq!(reminders(&app).0, ["Call", "Lunch"]);
    // The same answer again takes nothing away, and neither does a moment without one.
    app.event("user:mira", "calendar", json!({}));
    app.answer("calendar.events", events(&both));
    app.event("user:mira", "calendar", json!({}));
    app.refuse("calendar.events", &failure(Code::Unavailable, "Later."));
    assert!(reminders(&app).1.is_empty());

    // Somebody cancelled the call.
    app.event("user:mira", "calendar", json!({}));
    app.answer("calendar.events", events(&both[1..]));
    assert_eq!(reminders(&app).1, ["Call"]);
    app.event(
        "user:mira",
        "connection",
        json!({"service": "googleCalendar"}),
    );
    app.links(&[]);
    assert_eq!(reminders(&app).1, ["Call", "Lunch"]);
}

#[test]
fn a_reminder_of_long_ago_goes_as_well() {
    let mut app = App::connected();
    app.answer("calendar.list", work());
    let call = event("Call", START + HOUR);
    app.answer("calendar.events", events(&[call]));
    app.pass(50 * MINUTE + 100);
    let gone = |app: &App| app.says.iter().any(|say| matches!(say, Say::Forget(_)));
    // Days later the list is about other days, and the call isn't in it.
    app.pass(3 * DAY);
    assert!(!gone(&app));
    app.answer("calendar.events", events(&[]));
    assert!(gone(&app));
}

#[test]
fn a_change_by_someone_else_is_read_again() {
    let mut app = App::connected();
    let week = (START, START + 7 * DAY);
    app.call(|services, accounts, now| services.open_calendar(accounts, week, now));
    app.answer("calendar.events", events(&[event("Old", START + 5 * DAY)]));
    app.asked.clear();
    app.event("user:mira", "calendar", json!({}));
    assert!(app.is_asked("calendar.list"));
    // The last question is that of the week.
    app.answer("calendar.events", events(&[event("New", START + 5 * DAY)]));
    let entries = app.services.calendar().entries(week, &[], &|_| 0);
    assert_eq!(entries[0].title, "New");
}

#[test]
fn whoever_waits_goes_in_when_it_opens_and_only_here() {
    let mut app = App::online();
    let from = START + HOUR;
    app.snapshot("meetings", meetings(&[meeting("roadmap", from, true)]));
    let roadmap: Id = id("roadmap");
    app.call(|services, accounts, now| services.wait_for(accounts, &roadmap, now));
    let waiting = json!({
        "meeting": "roadmap", "user": "mira", "kind": "early", "state": "waiting",
        "requestedAt": START, "expiresAt": from,
    });
    let answer = json!({"type": "waiting", "waiting": waiting});
    app.done("meetings.ask", answer);
    assert!(app.services.meetings().waits(&roadmap));
    app.pass(50 * MINUTE);
    assert!(!app.says.contains(&Say::Enter(roadmap.clone())));
    app.pass(5 * MINUTE + 100);
    assert!(app.says.contains(&Say::Enter(roadmap.clone())));
    assert!(!app.services.meetings().waits(&roadmap));

    // Another device of the same person only sees that somebody waits.
    let mut other = App::online();
    let mut all = meetings(&[meeting("roadmap", from, true)]);
    all["own"] = json!([waiting]);
    other.snapshot("meetings", all);
    other.pass(56 * MINUTE);
    assert!(!other.says.contains(&Say::Enter(roadmap)));
}

#[test]
fn someone_who_is_turned_away_hears_it() {
    let mut app = App::online();
    let from = START + 2 * MINUTE;
    app.snapshot("meetings", meetings(&[meeting("board", from, false)]));
    let board = id("board");
    app.call(|services, accounts, now| services.wait_for(accounts, &board, now));
    let mut knock = json!({
        "meeting": "board", "user": "mira", "kind": "knock", "state": "waiting",
        "requestedAt": START, "expiresAt": START + 10 * MINUTE,
    });
    app.done("meetings.ask", json!({"type": "waiting", "waiting": knock}));
    knock["state"] = json!("declined");
    let change = json!({"meeting": "board", "own": knock, "waiting": []});
    app.event("meetings", "waiting", change);
    assert!(app.told()[0].contains("didn’t let you in"));
    assert!(!app.services.meetings().waits(&board));
}

#[test]
fn meetings_go_when_they_are_turned_off_and_come_back() {
    let mut app = App::online();
    let from = START + HOUR;
    app.snapshot("meetings", meetings(&[meeting("roadmap", from, true)]));
    app.restart();
    let kept = app.services.meetings();
    assert_eq!(kept.planned().all().len(), 1);
    assert!(kept.at().is_some() && !kept.is_live());

    app.reconnect();
    app.close("meetings");
    let closed = app.services.meetings();
    assert!(closed.planned().all().is_empty() && closed.closed().is_some());
    app.restart();
    assert!(app.services.meetings().planned().all().is_empty());
}

#[test]
fn nothing_stays_of_a_workspace_that_someone_left() {
    let mut app = App::connected();
    app.answer("github.queue", queue(7));
    app.answer("calendar.list", work());
    app.answer("calendar.events", events(&[event("Call", START + HOUR)]));
    app.snapshot(
        "meetings",
        meetings(&[meeting("roadmap", START + HOUR, true)]),
    );
    app.close("workspace");
    let empty = |app: &App| {
        let services = &app.services;
        let calendar = services.calendar().calendars().get().is_none();
        let meetings = services.meetings().planned().all().is_empty();
        services.github().queue().get().is_none() && calendar && meetings
    };
    assert!(empty(&app));
    app.restart();
    assert!(empty(&app));
}

/// The place can be lost while the app is closed, and then no stream ends.
#[test]
fn what_someone_wrote_for_a_workspace_goes_with_their_place_there() {
    let mut app = App::connected();
    let name = comment_draft(&subject());
    app.call(|services, accounts, now| services.typed(accounts, &name, "Fine.".into(), now));
    app.restart();
    assert_eq!(app.services.has_drafts(), Some(true));
    app.reconnect();
    let own = json!({"member": false, "directs": [], "more": false, "preferences": []});
    app.snapshot("user:mira", own);
    assert_eq!(app.services.has_drafts(), Some(false));
    assert!(!has_unsaved(&app.store, &id("mira")).unwrap());
}

#[test]
fn a_form_for_a_meeting_learns_what_came_of_it() {
    let mut app = App::online();
    let mut form = Form::new(local(START + DAY, &|_| 0).0, 600);
    form.title = "Roadmap".into();
    form.people = vec![id("eli")];
    let create = form.create(START, &|_| 0).unwrap();
    let mut sent = None;
    app.call(|services, accounts, now| {
        let (op, step) = services.plan(accounts, &create, now);
        sent = op;
        step
    });
    let op = sent.unwrap();
    assert_eq!(app.services.ended(&op), None);
    let refused = failure(Code::Invalid, "Only members can be invited, and no bots.");
    app.hear(Server::Failed {
        op: op.clone(),
        error: refused.clone(),
    });
    assert_eq!(app.services.ended(&op), Some(Err(refused)));
    // The form shows it, so nobody says it a second time.
    assert!(app.told().is_empty());
    assert_eq!(app.services.ended(&op), None);
}

#[test]
fn a_meeting_that_the_server_has_leaves_no_draft_to_send_again() {
    let mut app = App::online();
    let day = local(START + DAY, &|_| 0).0;
    let mut form = Form::new(day, 600);
    form.title = "Roadmap".into();
    form.people = vec![id("eli")];
    let create = form.create(START, &|_| 0).unwrap();
    app.call(|services, accounts, now| services.typed(accounts, "meeting", "{}".into(), now));
    app.call(|services, accounts, now| services.plan(accounts, &create, now).1);
    assert_eq!(app.services.draft("meeting"), Some("{}"));
    // Nobody has the form open any more.
    app.done("meetings.create", json!("m1"));
    assert_eq!(app.services.draft("meeting"), Some(""));
}

#[test]
fn what_is_changed_while_a_meeting_is_saved_stays() {
    let mut app = App::online();
    let mut form = Form::new(local(START + DAY, &|_| 0).0, 600);
    form.title = "Roadmap".into();
    form.people = vec![id("eli")];
    let create = form.create(START, &|_| 0).unwrap();
    write(&mut app, "meeting", &begun("Roadmap", None));
    app.call(|services, accounts, now| services.plan(accounts, &create, now).1);
    assert!(app.services.is_sending("meeting"));
    let sent = app.services.sent_text("meeting");
    assert_eq!(sent, Some(begun("Roadmap", None).as_str()));
    write(&mut app, "meeting", &begun("Roof", None));
    app.done("meetings.create", json!("m1"));
    assert!(!app.services.is_sending("meeting"));
    // Nobody has the form open any more. Whoever saves this changes the meeting that is there, and
    // makes no second one. That is on the device too.
    assert_eq!(changes(&app), (json!("m1"), json!("Roadmap")));
    app.restart();
    app.call(|services, accounts, now| services.open_draft(accounts, "meeting", now));
    assert_eq!(changes(&app), (json!("m1"), json!("Roadmap")));
}

/// It was sent for a channel that is open to everybody there. What is written after that is for a
/// few people, and has to stay out of it.
#[test]
fn what_is_written_for_another_place_never_changes_the_meeting_that_was_sent() {
    let mut app = App::online();
    write(&mut app, "meeting", &begun("Roadmap", Some("hall")));
    let op = plan(&mut app, "Roadmap");
    app.unanswered("meetings.create");
    let secret = begun("Who has to go", None);
    write(&mut app, "meeting", &secret);
    assert_eq!(plan(&mut app, "Who has to go"), op);
    app.done("meetings.create", json!("m1"));
    assert_eq!(app.services.draft("meeting"), Some(secret.as_str()));
    // The next one is another.
    assert_ne!(plan(&mut app, "Who has to go"), op);
}

/// The draft of a new meeting, as the forms of all clients keep it.
fn begun(title: &str, channel: Option<&str>) -> String {
    let mut form = Form::new(local(START + DAY, &|_| 0).0, 600);
    form.title = title.into();
    form.channel = channel.map(id);
    form.people = vec![id("eli")];
    json!({"form": form, "of": null}).to_string()
}

/// Which meeting the draft changes, and the title of that one when it was sent.
fn changes(app: &App) -> (Value, Value) {
    let draft: Value = serde_json::from_str(app.services.draft("meeting").unwrap()).unwrap();
    (draft["of"].clone(), draft["was"]["title"].clone())
}

/// Sends what the form has, and returns its operation.
fn plan(app: &mut App, title: &str) -> Id {
    let mut form = Form::new(local(START + DAY, &|_| 0).0, 600);
    form.title = title.into();
    form.people = vec![id("eli")];
    let create = form.create(START, &|_| 0).unwrap();
    let mut sent = None;
    app.call(|services, accounts, now| {
        let (op, step) = services.plan(accounts, &create, now);
        sent = op;
        step
    });
    sent.unwrap()
}

/// The operation and the title of each that has left.
fn planned(app: &App) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let all = app.left("meetings.create").into_iter();
    all.map(|one| (text(&one["op"]), text(&one["args"]["title"])))
        .collect()
}

#[test]
fn a_meeting_that_was_sent_right_before_the_end_is_planned_once() {
    let mut app = App::online();
    write(&mut app, "meeting", "{}");
    app.slow = true;
    let op = plan(&mut app, "Roadmap");
    // Only what the device has can go again after a start.
    assert!(planned(&app).is_empty() && app.services.is_sending("meeting"));
    app.slow = false;
    app.settle();
    let first = (op.to_string(), "Roadmap".to_owned());
    assert_eq!(planned(&app), std::slice::from_ref(&first));

    // The server has it, and the app ends before it hears of that.
    app.restart();
    assert_eq!(app.services.draft("meeting"), Some("{}"));
    assert_eq!(has_unsaved(&app.store, &id("mira")), Ok(true));
    app.frames.clear();
    app.reconnect();
    assert!(app.services.is_sending("meeting"));
    // Whoever presses again gets the same one.
    assert_eq!(plan(&mut app, "Roadmap"), op);
    assert!(planned(&app).iter().all(|one| *one == first));
    app.hear(Server::Done {
        op,
        output: json!("m1"),
    });
    assert_eq!(app.services.draft("meeting"), Some(""));
    assert!(!app.services.is_sending("meeting"));
    assert_eq!(has_unsaved(&app.store, &id("mira")), Ok(false));
}

/// Otherwise the next start knows only the form, and somebody plans it a second time.
#[test]
fn a_meeting_does_not_leave_before_the_device_has_its_record() {
    let mut app = App::online();
    write(&mut app, "meeting", "{}");
    app.locked = true;
    let op = plan(&mut app, "Roadmap");
    assert!(planned(&app).is_empty() && app.services.is_sending("meeting"));
    // Nobody says that it wasn't sent, and it is tried again.
    let words = "Your meeting hasn’t left yet";
    let told = |app: &App| {
        app.told()
            .iter()
            .filter(|own| own.starts_with(words))
            .count()
    };
    app.pass(1000);
    assert!(planned(&app).is_empty() && told(&app) == 1);
    app.locked = false;
    app.pass(5000);
    assert_eq!(planned(&app), [(op.to_string(), "Roadmap".to_owned())]);
    app.done("meetings.create", json!("m1"));

    // The app ends while it waits. Nothing has left, and the form is still there.
    write(&mut app, "meeting", "{}");
    app.locked = true;
    let lost = plan(&mut app, "Roof");
    app.locked = false;
    app.restart();
    app.reconnect();
    assert!(!app.services.is_sending("meeting"));
    assert_eq!(app.services.draft("meeting"), Some("{}"));
    assert!(planned(&app).iter().all(|(op, _)| *op != lost.to_string()));
}

/// Each of the two can fail alone: the draft, and the record of what has left from it.
#[test]
fn the_record_of_a_meeting_stays_until_its_draft_is_settled() {
    let mut app = App::online();
    write(&mut app, "meeting", "{}");
    let op = plan(&mut app, "Roadmap");
    let first = (op.to_string(), "Roadmap".to_owned());
    // It is there, and the device still has the form as one for a new meeting.
    app.refuses = Some("draft.meeting".into());
    app.done("meetings.create", json!("m1"));
    assert_eq!(app.services.draft("meeting"), Some(""));
    app.refuses = None;
    // The next start can't read the form at first. Until then nothing goes again.
    app.damaged = Some("draft.meeting".into());
    app.restart();
    app.frames.clear();
    app.reconnect();
    assert!(planned(&app).is_empty());
    app.damaged = None;
    app.pass(60_000);
    // The same one, so the server makes no second meeting.
    assert_eq!(planned(&app), [first]);
    app.done("meetings.create", json!("m1"));
    assert_eq!(app.services.draft("meeting"), Some(""));
    app.restart();
    app.frames.clear();
    app.reconnect();
    assert!(planned(&app).is_empty());
    assert_eq!(has_unsaved(&app.store, &id("mira")), Ok(false));
}

#[test]
fn a_meeting_without_an_answer_goes_again_as_it_was() {
    let mut app = App::online();
    write(&mut app, "meeting", &begun("Roadmap", None));
    let op = plan(&mut app, "Roadmap");
    app.unanswered("meetings.create");
    let why = app.services.ended(&op).unwrap().unwrap_err();
    assert!(why.message.contains("won’t be planned twice"));
    assert!(!app.services.is_sending("meeting"));

    // What is different by now is a change of it.
    write(&mut app, "meeting", &begun("Roof", None));
    assert_eq!(plan(&mut app, "Roof"), op);
    let first = (op.to_string(), "Roadmap".to_owned());
    assert_eq!(planned(&app), [first.clone(), first]);
    app.done("meetings.create", json!("m1"));
    assert_eq!(changes(&app), (json!("m1"), json!("Roadmap")));
    // The next one is another.
    assert_ne!(plan(&mut app, "Roof"), op);
}

#[test]
fn a_meeting_that_somebody_gave_up_or_the_server_refused_does_not_go_again() {
    let mut app = App::online();
    write(&mut app, "meeting", "{}");
    let first = plan(&mut app, "Roadmap");
    app.unanswered("meetings.create");
    write(&mut app, "meeting", "");
    app.restart();
    app.reconnect();
    assert!(!app.services.is_sending("meeting"));

    write(&mut app, "meeting", "{}");
    let second = plan(&mut app, "Roadmap");
    assert_ne!(first, second);
    app.restart();
    app.reconnect();
    app.hear(Server::Failed {
        op: second.clone(),
        error: failure(Code::Invalid, "Only members can be invited, and no bots."),
    });
    // Nobody has the form open, and what they wrote is still there.
    assert_eq!(app.told(), ["Only members can be invited, and no bots."]);
    assert_eq!(app.services.draft("meeting"), Some("{}"));
    assert_ne!(plan(&mut app, "Roadmap"), second);
}

#[test]
fn a_meeting_of_long_ago_needs_somebody_to_look() {
    let mut app = App::online();
    write(&mut app, "meeting", "{}");
    plan(&mut app, "Roadmap");
    app.unanswered("meetings.create");
    app.restart();
    app.frames.clear();
    app.epoch += 8 * DAY;
    app.reconnect();
    // The server may have forgotten it by the time it answers.
    assert!(planned(&app).is_empty() && !app.services.is_sending("meeting"));
    assert!(app.told()[0].starts_with("Aulora doesn’t know whether your meeting was planned."));
    assert_eq!(app.services.draft("meeting"), Some("{}"));
}

#[test]
fn a_link_to_an_old_meeting_finds_it_or_says_that_it_is_gone() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[]));
    let (old, gone) = (id("old"), id("gone"));
    app.call(|services, accounts, now| services.open_meeting(accounts, &old, false, now));
    assert!(app.services.meetings().search(&old).unwrap().is_loading());
    app.answer("meetings.get", meeting("old", START - 90 * DAY, true));
    assert_eq!(app.services.meetings().get(&old).unwrap().title, "old");
    // It is known now, so nobody asks again.
    app.asked.clear();
    app.call(|services, accounts, now| services.open_meeting(accounts, &old, false, now));
    assert!(!app.is_asked("meetings.get"));

    app.call(|services, accounts, now| services.open_meeting(accounts, &gone, false, now));
    app.refuse("meetings.get", &failure(Code::NotFound, "Not here."));
    let search = app.services.meetings().search(&gone).unwrap();
    assert_eq!(search.problem().unwrap().code, Code::NotFound);
    app.call(|services, accounts, now| services.open_meeting(accounts, &gone, false, now));
    assert!(!app.is_asked("meetings.get"));
    app.call(|services, accounts, now| services.open_meeting(accounts, &gone, true, now));
    assert!(app.is_asked("meetings.get"));

    // The person may no longer see the old one.
    app.event("meetings", "meeting", json!({"id": "old", "meeting": null}));
    assert!(app.services.meetings().get(&old).is_none());
}

#[test]
fn older_meetings_come_after_a_page_of_which_none_is_over() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[]));
    app.call(|services, accounts, now| services.open_past(accounts, false, now));
    let live: Vec<_> = (0..50)
        .map(|n| meeting(&format!("live{n}"), START - MINUTE, true))
        .collect();
    app.answer("meetings.list", json!(live));
    let (ticket, body) = app.request("meetings.list");
    assert_eq!(
        (&body["after"], &body["until"]),
        (&json!("live49"), &json!(START - MINUTE))
    );
    let old = json!([meeting("old", START - DAY, true)]);
    app.reply(ticket, 200, old.to_string());
    let past = app.services.meetings().past();
    assert_eq!(
        past.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(),
        ["old"]
    );
    assert!(!app.services.meetings().has_older());
}

#[test]
fn an_old_meeting_gets_a_note_and_stays_in_its_list() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[]));
    app.call(|services, accounts, now| services.open_past(accounts, false, now));
    let mut old = meeting("old", START - DAY, true);
    app.answer("meetings.list", json!([old]));
    let mut sent = None;
    app.call(|services, accounts, now| {
        let (op, step) = services.note_of_meeting(accounts, id("old"), now);
        sent = op;
        step
    });
    app.done("meetings.note", json!("n1"));
    let made = app.services.ended(&sent.unwrap());
    assert_eq!(made, Some(Ok(json!("n1"))));
    old["note"] = json!("n1");
    app.event("meetings", "meeting", json!({"id": "old", "meeting": old}));
    let past = app.services.meetings().past();
    assert_eq!(past.len(), 1);
    assert_eq!(past[0].note, Some(id("n1")));
}

fn lobby(call: &str, names: &[&str]) -> Value {
    let guest = |name: &&str| {
        json!({
            "guest": name, "name": name, "affiliation": null, "requestedAt": START,
            "expiresAt": START + 10 * MINUTE,
        })
    };
    let pending: Vec<_> = names.iter().map(guest).collect();
    json!({"call": call, "lobby": {"pending": pending, "admitted": []}})
}

/// A meeting that Mira hosts, with a call that goes on.
fn hosted() -> Value {
    let mut meeting = meeting("roadmap", START, true);
    meeting["hosts"] = json!(true);
    meeting["call"] = json!("call");
    meeting
}

fn waits(app: &App) -> Vec<String> {
    let call = id("call");
    let lobbies = app.services.guests().lobbies();
    let guests = lobbies.pending(&call, app.now().unix);
    guests.map(|guest| guest.name.clone()).collect()
}

#[test]
fn a_host_sees_who_waits_and_an_old_answer_takes_nobody_away() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[hosted()]));
    // While that is on its way, somebody knocks.
    app.event("meetings", "lobby", lobby("call", &["Ada"]));
    assert_eq!(waits(&app), ["Ada"]);
    app.answer("guests.lobby", json!({"pending": [], "admitted": []}));
    assert_eq!(waits(&app), ["Ada"]);
    app.event("meetings", "lobby", lobby("call", &["Ada", "Ben"]));
    assert_eq!(waits(&app), ["Ada", "Ben"]);
    // It is known now, and only the stream has something new to say.
    app.event(
        "meetings",
        "meeting",
        json!({"id": "roadmap", "meeting": hosted()}),
    );
    assert!(!app.is_asked("guests.lobby"));

    app.call(|services, accounts, now| services.answer_guest(accounts, id("Ada"), true, now));
    assert_eq!(app.left("guests.admit")[0]["args"]["guest"], "Ada");
    // Nobody answered Ben for ten minutes.
    app.pass(10 * MINUTE + 100);
    assert!(waits(&app).is_empty());
    app.close("meetings");
    assert!(!app.services.guests().lobbies().answers(&id("call")));
}

/// The stream says only what changes, so nothing else shows who waited before.
#[test]
fn a_busy_server_is_asked_again_who_waits() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[hosted()]));
    app.refuse("guests.lobby", &failure(Code::Unavailable, "Not now."));
    assert!(!app.is_asked("guests.lobby"));
    app.pass(5_100);
    app.refuse("guests.lobby", &failure(Code::Unavailable, "Not now."));
    // Without a connection nobody asks, and the next one does at once.
    app.cut();
    app.pass(5_100);
    assert!(!app.is_asked("guests.lobby"));
    app.reconnect();
    app.answer("guests.lobby", lobby("call", &["Ada"])["lobby"].clone());
    assert_eq!(waits(&app), ["Ada"]);
    assert!(!app.is_asked("guests.lobby"));
}

#[test]
fn guests_go_from_the_screen_of_whoever_loses_their_call() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[hosted()]));
    let there = lobby("call", &["Ada"])["lobby"].clone();
    app.answer("guests.lobby", there.clone());
    assert_eq!(waits(&app), ["Ada"]);
    let gone = json!({"call": "call", "lobby": null});
    app.event("meetings", "lobby", gone.clone());
    assert!(waits(&app).is_empty());
    assert!(!app.services.guests().lobbies().answers(&id("call")));

    // They look again. An answer from before the next loss doesn't bring anybody back.
    app.call(|services, accounts, now| services.open_lobby(accounts, &id("call"), now));
    let (ticket, _) = app.request("guests.lobby");
    app.event("meetings", "lobby", gone);
    app.reply(ticket, 200, there.to_string());
    assert!(waits(&app).is_empty());
    app.answer("guests.lobby", json!(null));
    assert!(!app.services.guests().lobbies().answers(&id("call")));
    // Once they answer for them again, the stream says so.
    app.event("meetings", "lobby", lobby("call", &["Ada"]));
    assert_eq!(waits(&app), ["Ada"]);
}

#[test]
fn a_link_is_shown_once_and_the_server_sees_only_its_code() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[hosted()]));
    let hosted = Hosted::Meeting(id("roadmap"));
    let new = NewLink {
        hosted: hosted.clone(),
        label: " Roofers ".into(),
        life_ms: HOUR,
        max_uses: 5,
    };
    app.call(|services, accounts, now| services.open_guests(accounts, &hosted, now));
    app.answer("guests.links", json!([]));
    app.call(|services, accounts, now| services.make_link(accounts, new.clone(), now));
    assert!(app.services.guests().is_making());
    assert!(app.services.guests().made(&hosted).is_none());
    let sent = app.left("guests.create_link")[0]["args"].clone();
    assert_eq!(
        (&sent["label"], &sent["maxUses"]),
        (&json!("Roofers"), &json!(5))
    );

    app.done("guests.create_link", json!({}));
    let made = app.services.guests().made(&hosted).unwrap();
    let code = sent["code"].as_str().unwrap();
    let address = format!("https://chat.example.org/call/guest#{code}");
    assert_eq!(made.expose(), address);
    assert!(!format!("{:?}", app.says).contains(code));
    // Another page doesn't show it.
    let other = Hosted::Meeting(id("board"));
    assert!(app.services.guests().made(&other).is_none());
    assert!(app.is_asked("guests.links"));
    app.call(Services::put_link_away);
    assert!(app.services.guests().made(&hosted).is_none());

    app.call(|services, accounts, now| services.make_link(accounts, new, now));
    let last = app.left("guests.create_link")[1]["op"].clone();
    app.hear(Server::Failed {
        op: id(last.as_str().unwrap()),
        error: failure(Code::Denied, "Guests are turned off."),
    });
    let guests = app.services.guests();
    assert_eq!(guests.problem(), Some("Guests are turned off."));
    assert!(guests.made(&hosted).is_none() && !guests.is_making());
}

/// A link for the roofers, as the server lists it.
fn guest_link(name: &str, change: &Value) -> Value {
    let mut link = json!({
        "id": name, "createdBy": "mira", "createdAt": START, "expiresAt": START + HOUR,
        "maxUses": 5, "uses": 0, "revoked": false, "paused": false, "label": "Roofers",
    });
    let change = change.as_object().unwrap().clone();
    link.as_object_mut().unwrap().extend(change);
    link
}

#[test]
fn a_link_that_is_over_can_not_be_copied_any_more() {
    let hosted = Hosted::Meeting(id("roadmap"));
    let is_there = |app: &App| app.services.guests().made(&hosted).is_some();
    let made = || {
        let mut app = App::online();
        app.snapshot("meetings", meetings(&[self::hosted()]));
        app.call(|services, accounts, now| services.open_guests(accounts, &hosted, now));
        app.answer("guests.links", json!([]));
        let new = NewLink {
            hosted: hosted.clone(),
            label: "Roofers".into(),
            life_ms: HOUR,
            max_uses: 5,
        };
        app.call(|services, accounts, now| services.make_link(accounts, new, now));
        app.done("guests.create_link", guest_link("new", &json!({})));
        let both = [guest_link("new", &json!({})), guest_link("old", &json!({}))];
        app.answer("guests.links", json!(both));
        assert!(is_there(&app));
        app
    };
    let revoke = |app: &mut App, link: &str| {
        let link = id(link);
        app.call(|services, accounts, now| services.revoke_link(accounts, link, now));
    };
    // Before the list says it, and only once the server has done it.
    let mut app = made();
    revoke(&mut app, "old");
    app.done("guests.revoke_link", json!(null));
    assert!(is_there(&app), "that was another one");
    revoke(&mut app, "new");
    assert!(is_there(&app));
    app.done("guests.revoke_link", json!(null));
    assert!(!is_there(&app));

    // Somebody else revoked it, or it has let in as many as it may.
    for change in [json!({"revoked": true}), json!({"uses": 5})] {
        let mut app = made();
        app.call(|services, accounts, now| services.open_guests(accounts, &hosted, now));
        app.answer("guests.links", json!([guest_link("new", &change)]));
        assert!(!is_there(&app), "{change}");
    }

    // Its time is over, and nobody says so.
    let mut app = made();
    app.pass(HOUR - MINUTE);
    assert!(is_there(&app));
    app.pass(2 * MINUTE);
    assert!(!is_there(&app));
}

#[test]
fn whoever_tries_again_without_an_answer_gets_one_link() {
    let mut app = App::online();
    app.snapshot("meetings", meetings(&[hosted()]));
    let make = |app: &mut App| {
        let new = NewLink {
            hosted: Hosted::Meeting(id("roadmap")),
            label: "Roofers".into(),
            life_ms: HOUR,
            max_uses: 5,
        };
        app.call(|services, accounts, now| services.make_link(accounts, new, now));
        let last = app.left("guests.create_link").pop().unwrap();
        (last["op"].clone(), last["args"].clone())
    };
    let first = make(&mut app);
    app.unanswered("guests.create_link");
    assert!(!app.services.guests().is_making());
    // The same code too, or the server would take it for another one.
    assert_eq!(make(&mut app), first);
    app.done("guests.create_link", json!({}));
    let (op, args) = make(&mut app);
    assert!(op != first.0 && args["code"] != first.1["code"]);
}

fn transcript(name: &str, summary: &str) -> Value {
    json!({
        "id": name, "call": "call", "channel": null, "meeting": null, "startedBy": "eli",
        "startedAt": START, "endedAt": START + HOUR, "status": "ended", "title": name,
        "lines": 2, "summary": summary, "expiresAt": null, "canEdit": true,
    })
}

fn detail_of(name: &str, summary: &str) -> Value {
    json!({
        "transcript": transcript(name, summary), "summary": null, "summaryModel": null,
        "summaryAt": null, "summaryEditedAt": null, "summaryError": null,
        "summariesGoTo": "summaries.example",
    })
}

fn said(name: &str, at: i64) -> Value {
    json!({
        "id": name, "speaker": "user:eli", "name": "Eli", "text": name, "startMs": at,
        "endMs": at + 500, "confidence": null, "language": null, "edited": false,
    })
}

fn library(all: &[Value]) -> Value {
    json!({
        "transcripts": all,
        "service": {
            "installed": true, "ready": true, "model": "m", "modelStatus": "ready",
            "progress": null, "error": null,
        },
    })
}

fn words(app: &App, name: &str) -> Vec<String> {
    let sheet = app.services.transcripts().sheet(&id(name)).unwrap();
    let turns = sheet.reading().turns();
    let lines = turns.iter().flat_map(|turn| &turn.lines);
    lines.map(|line| line.text.clone()).collect()
}

fn live(name: &str, lines: &[Value]) -> Value {
    json!({"transcript": transcript(name, "none"), "lines": lines})
}

#[test]
fn a_transcript_is_read_to_its_beginning_and_by_two_tabs_at_once() {
    let mut app = App::online();
    let roof = id("roof");
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    app.snapshot("transcript:roof", live("roof", &[said("late", 9_000)]));
    let next = json!({"startMs": 1_000, "place": 1});
    app.answer(
        "transcripts.lines",
        json!({"lines": [said("first", 0)], "next": next}),
    );
    // The second page breaks off.
    app.refuse("transcripts.lines", &failure(Code::Unavailable, "Later."));
    let sheet = app.services.transcripts().sheet(&roof).unwrap();
    assert!(sheet.problem().is_some() && !sheet.is_loading());
    assert_eq!(words(&app, "roof"), ["first", "late"]);
    app.asked.clear();
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    assert!(!app.is_asked("transcripts.lines"));

    app.call(|services, accounts, now| services.reread_transcript(accounts, &roof, now));
    let all = [said("first", 0), said("middle", 4_000), said("late", 9_000)];
    app.answer("transcripts.lines", json!({"lines": all, "next": null}));
    // Somebody corrects a line while others read.
    let mut fixed = said("middle", 4_000);
    fixed["text"] = json!("the middle");
    app.event("transcript:roof", "line", fixed);
    assert_eq!(words(&app, "roof"), ["first", "the middle", "late"]);

    // One tab is closed, and the other goes on.
    app.call(|services, accounts, now| services.leave_transcript(accounts, &roof, now));
    app.event("transcript:roof", "line", said("end", 9_800));
    assert_eq!(words(&app, "roof").len(), 4);
    app.close("transcript:roof");
    let sheet = app.services.transcripts().sheet(&roof).unwrap();
    assert!(sheet.closed().is_some() && sheet.reading().turns().is_empty());
    app.call(|services, accounts, now| services.leave_transcript(accounts, &roof, now));
    assert!(app.services.transcripts().sheet(&roof).is_none());
}

#[test]
fn a_correction_stays_when_an_older_page_comes_after_it() {
    let mut app = App::online();
    let roof = id("roof");
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    app.snapshot("transcript:roof", live("roof", &[said("late", 9_000)]));
    // The server has read this page before somebody corrected it.
    let (ticket, _) = app.request("transcripts.lines");
    let mut fixed = said("first", 0);
    fixed["text"] = json!("the first");
    app.event("transcript:roof", "line", fixed);
    let next = json!({"startMs": 0, "place": 1});
    let page = json!({"lines": [said("first", 0)], "next": next});
    app.reply(ticket, 200, page.to_string());
    assert_eq!(words(&app, "roof"), ["the first", "late"]);
    let rest = json!({"lines": [said("late", 9_000)], "next": null});
    app.answer("transcripts.lines", rest);
    assert_eq!(words(&app, "roof"), ["the first", "late"]);
}

#[test]
fn a_break_in_the_connection_leaves_no_gap_in_a_transcript() {
    let mut app = App::online();
    let roof = id("roof");
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    app.snapshot("transcript:roof", live("roof", &[said("first", 0)]));
    app.answer(
        "transcripts.lines",
        json!({"lines": [said("first", 0)], "next": null}),
    );
    app.cut();
    app.reconnect();
    let all = [said("first", 0), said("missed", 2_000)];
    app.answer("transcripts.lines", json!({"lines": all, "next": null}));
    assert_eq!(words(&app, "roof"), ["first", "missed"]);
}

#[test]
fn a_search_goes_on_until_it_finds_something() {
    let mut app = App::online();
    app.call(Services::open_library);
    app.snapshot("transcripts", library(&[transcript("roof", "none")]));
    app.call(|services, accounts, now| services.look_for(accounts, " tiles ", now));
    let next = json!({"startedAt": START, "transcript": "roof", "after": null});
    app.answer("transcripts.search", json!({"hits": [], "next": next}));
    assert!(app.services.transcripts().search().is_busy());
    let hit = json!({"transcript": transcript("roof", "none"), "line": said("tiles", 0)});
    app.answer("transcripts.search", json!({"hits": [hit], "next": next}));
    let search = app.services.transcripts().search();
    assert_eq!(search.words().as_deref(), Some("One line"));
    assert!(search.has_more() && !search.is_busy());

    // An answer to an earlier search shows nowhere.
    app.call(Services::look_further);
    let (late, _) = app.request("transcripts.search");
    app.call(|services, accounts, now| services.look_for(accounts, "rope", now));
    app.reply(late, 200, json!({"hits": [hit], "next": null}).to_string());
    assert!(app.services.transcripts().search().hits().is_empty());
    app.answer("transcripts.search", json!({"hits": [hit], "next": null}));

    // It is deleted for everyone, and so it isn't found any more either.
    let gone = json!({"id": "roof", "transcript": null});
    app.event("transcripts", "transcript", gone);
    let transcripts = app.services.transcripts();
    assert!(transcripts.shelf().unwrap().all().is_empty());
    assert!(transcripts.search().hits().is_empty());
}

#[test]
fn a_file_has_all_of_a_transcript_or_is_none() {
    let mut app = App::online();
    let roof = id("roof");
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    app.call(|services, accounts, now| services.export(accounts, &roof, now));
    let next = json!({"startMs": 1_000, "place": 1});
    app.answer(
        "transcripts.export",
        json!({"text": "# Roof\n", "next": next}),
    );
    app.answer(
        "transcripts.export",
        json!({"text": "Eli: tiles\n", "next": null}),
    );
    let text = "# Roof\nEli: tiles\n".to_owned();
    let transcript = roof.clone();
    assert!(app.says.contains(&Say::Exported { transcript, text }));

    app.says.clear();
    app.call(|services, accounts, now| services.export(accounts, &roof, now));
    app.answer(
        "transcripts.export",
        json!({"text": "# Roof\n", "next": next}),
    );
    app.refuse("transcripts.export", &failure(Code::Unavailable, "Later."));
    assert_eq!(app.told(), ["Later."]);
    assert!(
        !app.says
            .iter()
            .any(|say| matches!(say, Say::Exported { .. }))
    );
    let sheet = app.services.transcripts().sheet(&roof).unwrap();
    assert!(!sheet.is_exporting());
}

#[test]
fn a_summary_that_never_comes_can_be_asked_for_again() {
    use aulora_client_calls::transcript::summary;
    let mut app = App::online();
    let roof = id("roof");
    app.call(|services, accounts, now| services.open_transcript(accounts, &roof, now));
    app.snapshot("transcript:roof", live("roof", &[]));
    app.answer("transcripts.get", detail_of("roof", "none"));
    app.call(|services, accounts, now| services.summarize(accounts, roof.clone(), Some(5), now));
    // The server hears which correction they knew.
    assert_eq!(app.left("transcripts.summarize")[0]["args"]["editedAt"], 5);
    app.done("transcripts.summarize", json!(null));
    app.answer("transcripts.get", detail_of("roof", "pending"));
    let button = |app: &App| {
        let sheet = app.services.transcripts().sheet(&roof).unwrap();
        summary(sheet.detail().get().unwrap(), sheet.pending_ms(app.now())).button
    };
    assert_eq!(button(&app), None);
    app.pass(11 * MINUTE);
    assert_eq!(button(&app), Some("Ask again"));
}

/// Only a finished look that found nothing says that something isn't on this device.
#[test]
fn the_device_says_when_it_has_looked() {
    let mut app = App::new();
    assert!(!app.services.is_reading());
    app.slow = true;
    app.restart();
    assert!(app.services.is_reading());
    app.slow = false;
    app.settle();
    assert!(!app.services.is_reading());
    assert_eq!(app.services.meetings().at(), None);
}

#[test]
fn a_correction_stays_until_the_server_has_all_of_it() {
    let mut app = App::online();
    let roof = id("roof");
    let name = correction_draft(&roof);
    let correct = |app: &mut App, line: &str| {
        app.call(|services, accounts, now| {
            let line = id(line);
            services
                .correct_line(accounts, &roof, line, "tyles", "tiles", now)
                .1
        });
        let sent = app.left("transcripts.edit_line");
        id(sent.last().unwrap()["op"].as_str().unwrap())
    };
    let done = |op: Id| Server::Done {
        op,
        output: Value::Null,
    };
    write(&mut app, &name, "one turn");
    let ops = [correct(&mut app, "l1"), correct(&mut app, "l2")];
    let [first, second] = ops;
    app.hear(done(first));
    assert_eq!(app.services.draft(&name), Some("one turn"));
    assert!(app.services.is_sending(&name));
    app.hear(done(second));
    assert_eq!(app.services.draft(&name), Some(""));

    // One part is refused, so nobody loses the others either.
    write(&mut app, &name, "another turn");
    let ops = [correct(&mut app, "l1"), correct(&mut app, "l2")];
    let [first, second] = ops;
    app.hear(Server::Failed {
        op: first,
        error: failure(Code::Conflict, "It says something else now."),
    });
    app.hear(done(second));
    assert_eq!(app.services.draft(&name), Some("another turn"));

    // What is typed meanwhile isn't there yet.
    let last = correct(&mut app, "l1");
    write(&mut app, &name, "a longer turn");
    app.hear(done(last));
    assert_eq!(app.services.draft(&name), Some("a longer turn"));
    assert_eq!(app.services.has_drafts(), Some(true));
}
