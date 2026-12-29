//! Whole changes, from the field to the server and back: with real accounts, and a server that
//! says what the test wants it to. Everyone and everything here is made up.

mod access;
mod account;
mod server;

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use aulora_account::{
    Account, Accounts, Chance, Do, Event, Kept, Now, Saved, Timer,
    fixtures::{self, id},
};
use aulora_api::{
    Code, Failure, Server,
    access::{Permission, Permissions},
    identity::Device,
};
use aulora_api_client::{Origin, Reply, Secret};
use serde_json::{Value, json};

use crate::*;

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

fn rights(list: &[Permission]) -> Value {
    serde_json::to_value(Permissions::of(list)).unwrap()
}

fn role(name: &str, position: i32, list: &[Permission]) -> Value {
    json!({
        "id": name, "name": name, "color": null, "position": position,
        "permissions": rights(list), "hoisted": false, "mentionable": false,
    })
}

fn me(factor: bool, has_password: bool) -> Value {
    json!({
        "user": "mira", "email": "mira@example.org", "emailVerified": true, "name": "Mira",
        "hasPassword": has_password, "providers": ["google"], "factor": factor,
        "backupCodesLeft": 0,
    })
}

/// Mira's app, with one account.
struct App {
    accounts: Accounts,
    number: u64,
    socket: u64,
    settings: Settings,
    ticks: u64,
    wake: Option<u64>,
    retry: Option<Timer>,
    seq: i64,
    says: Vec<Say>,
    /// What the server answers by itself, by the name of the question.
    server: BTreeMap<&'static str, Value>,
    /// Every question that left, and those that still wait for an answer.
    asked: Vec<String>,
    waiting: Vec<(u64, String, String)>,
    /// The commands that left: operation, name and arguments.
    sent: Vec<(String, String, Value)>,
    /// Those of the streams that aren't the account's own.
    streams: Vec<String>,
    puts: Vec<(u64, String, usize)>,
    pages: Vec<String>,
    workspace: Value,
}

impl App {
    /// Not connected yet.
    fn new() -> Self {
        let (mut accounts, _) = Accounts::new(Device::default(), chance());
        let now = Now {
            ticks: 0,
            unix: START,
        };
        accounts.shown(true, now);
        let mira = Kept {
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
        let mut this = Self {
            accounts,
            number,
            socket: 0,
            settings: Settings::new(number),
            ticks: 0,
            wake: None,
            retry: None,
            seq: 1,
            says: vec![],
            server: BTreeMap::new(),
            asked: vec![],
            waiting: vec![],
            sent: vec![],
            streams: vec![],
            puts: vec![],
            pages: vec![],
            workspace: fixtures::workspace(&[], &[]),
        };
        this.carry(first);
        this.settle();
        this
    }

    /// Mira is in a workspace, with these rights there.
    fn member(owner: bool, list: &[Permission]) -> Self {
        let mut this = Self::new();
        let own = &mut this.workspace["access"]["me"];
        own["owner"] = owner.into();
        own["roles"] = json!(["lead"]);
        own["permissions"] = if owner {
            serde_json::to_value(Permissions::ALL).unwrap()
        } else {
            rights(list)
        };
        this.workspace["roles"] = json!([
            role("chief", 3, &[Permission::Administrator]),
            role("lead", 2, list),
            role("guest", 1, &[]),
            role("everyone", 0, &[]),
        ]);
        this.server.insert("identity.me", me(false, true));
        this.welcome();
        this.belongs();
        this
    }

    fn owner() -> Self {
        Self::member(true, &[])
    }

    fn now(&self) -> Now {
        Now {
            ticks: self.ticks,
            unix: START + self.ticks as i64,
        }
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => {
                    let frame: Value = serde_json::from_str(&text).unwrap();
                    let text = |key: &str| frame[key].as_str().unwrap_or_default().to_owned();
                    match frame["type"].as_str().unwrap() {
                        "command" => {
                            let args = frame["args"].clone();
                            self.sent.push((text("op"), text("name"), args));
                        }
                        "subscribe" => self.streams.push(text("stream")),
                        _ => {}
                    }
                }
                Do::Send { ticket, ask, .. } => {
                    let body = ask.body.as_ref().map(|body| body.expose().to_owned());
                    let name = ask.path.trim_start_matches("/v2/query/").to_owned();
                    self.asked.push(name.clone());
                    self.waiting.push((ticket, name, body.unwrap_or_default()));
                }
                Do::Put {
                    ticket,
                    path,
                    bytes,
                    ..
                } => self.puts.push((ticket, path, bytes.0.len())),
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
        self.wake = step.wake.map(|after| self.ticks + after);
    }

    /// Until nobody has anything left to do.
    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            if !told.is_empty() {
                for told in told {
                    let now = self.now();
                    let step = self.settings.told(&mut self.accounts, &told, now);
                    self.take(step);
                }
                continue;
            }
            let known = |(_, name, _): &(u64, String, String)| self.server.contains_key(&**name);
            let Some(at) = self.waiting.iter().position(known) else {
                return;
            };
            let (ticket, name, _) = self.waiting.remove(at);
            let body = self.server[&*name].to_string();
            self.replied(ticket, 200, body);
        }
    }

    fn replied(&mut self, ticket: u64, status: u16, body: String) {
        let event = Event::Replied {
            ticket,
            reply: Some(Reply { status, body }),
            refused: None,
        };
        let now = self.now();
        let dos = self.accounts.handle(event, now);
        self.carry(dos);
    }

    fn call(&mut self, call: impl FnOnce(&mut Settings, &mut Accounts, Now) -> Step) {
        let now = self.now();
        let step = call(&mut self.settings, &mut self.accounts, now);
        self.take(step);
        self.settle();
    }

    fn open(&mut self, page: &Page) {
        self.call(|settings, accounts, now| settings.open(accounts, page, now));
    }

    fn close(&mut self, page: &Page) {
        self.call(|settings, accounts, now| settings.close(accounts, page, now));
    }

    fn write(&mut self, page: &Page, field: Field, text: &str) {
        let account = self.accounts.account(self.number).unwrap();
        self.settings.write(account, page, field, text.to_owned());
    }

    fn save(&mut self, page: &Page) {
        self.call(|settings, accounts, now| settings.save(accounts, page, now));
    }

    fn account(&self) -> &Account {
        self.accounts.account(self.number).unwrap()
    }

    fn field(&self, page: &Page, field: &Field) -> Written {
        self.settings.field(self.account(), page, field)
    }

    fn hear(&mut self, frame: Server) {
        let (socket, now) = (self.socket, self.now());
        let dos = self.accounts.handle(Event::Received { socket, frame }, now);
        self.carry(dos);
        self.settle();
    }

    fn welcome(&mut self) {
        self.hear(Server::Welcome {
            epoch: START + self.ticks as i64,
            user: id("mira"),
            session: id("s1"),
        });
    }

    fn belongs(&mut self) {
        let workspace = self.workspace.clone();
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

    fn event(&mut self, stream: &str, kind: &str, data: Value) {
        self.seq += 1;
        self.hear(Server::Event {
            stream: stream.into(),
            seq: self.seq,
            kind: kind.into(),
            data: Some(data),
        });
    }

    /// Mira's rights are others from now on.
    fn allowed(&mut self, list: &[Permission]) {
        let mut access = self.workspace["access"].clone();
        access["me"]["owner"] = false.into();
        access["me"]["permissions"] = rights(list);
        self.event("workspace", "access", access);
    }

    fn cut(&mut self) {
        let (socket, now) = (self.socket, self.now());
        let closed = Event::Closed {
            socket,
            refused: None,
        };
        let dos = self.accounts.handle(closed, now);
        self.carry(dos);
        self.settle();
    }

    fn reconnect(&mut self) {
        self.ticks += 60_000;
        let (timer, now) = (self.retry.take().unwrap(), self.now());
        let dos = self.accounts.handle(Event::Woke(timer), now);
        self.carry(dos);
        self.welcome();
    }

    /// Lets time pass, a wake at a time.
    fn pass(&mut self, time: u64) {
        let end = self.ticks + time;
        while let Some(at) = self.wake.filter(|at| *at <= end) {
            self.ticks = self.ticks.max(at);
            self.call(Settings::tick);
        }
        self.ticks = end;
    }

    /// The last command with this name.
    fn last(&self, name: &str) -> (&str, &Value) {
        let sent = self.sent.iter().rfind(|(_, own, _)| own == name);
        let (op, _, args) = sent.unwrap();
        (op, args)
    }

    fn count(&self, name: &str) -> usize {
        let commands = self.sent.iter().filter(|(_, own, _)| own == name);
        let questions = self.asked.iter().filter(|own| *own == name);
        commands.count() + questions.count()
    }

    fn done(&mut self, name: &str, output: Value) {
        let op = id(self.last(name).0);
        self.hear(Server::Done { op, output });
    }

    fn fail(&mut self, name: &str, code: Code) {
        let op = id(self.last(name).0);
        let error = failure(code);
        self.hear(Server::Failed { op, error });
    }

    /// The body of the oldest request to this address that has no answer yet.
    fn body(&self, path: &str) -> &str {
        let mut waiting = self.waiting.iter();
        &waiting.find(|(_, own, _)| own == path).unwrap().2
    }

    fn reply(&mut self, path: &str, status: u16, body: &Value) {
        let mut waiting = self.waiting.iter();
        let at = waiting.position(|(_, own, _)| own == path);
        let (ticket, ..) = self.waiting.remove(at.unwrap());
        self.replied(ticket, status, body.to_string());
        self.settle();
    }

    /// The server refuses the request, for this reason.
    fn refuse(&mut self, path: &str, code: Code) {
        let body = serde_json::to_value(failure(code)).unwrap();
        self.reply(path, 400, &body);
    }

    fn confirm(&mut self, typed: &str) {
        let typed = Secret::new(typed);
        self.call(|settings, accounts, now| settings.confirm(accounts, &typed, now));
    }
}

fn failure(code: Code) -> Failure {
    Failure {
        code,
        message: "Not like this.".into(),
        retry_after_ms: None,
    }
}
