//! Whole changes, from the tap to the server and back: with real accounts, and a server that
//! says what the test wants it to. Everyone and everything here is made up.

mod list;
mod notes;
mod places;

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use aulora_account::{
    Account, Accounts, Chance, Do, Event, Kept, Now, Saved, Timer,
    fixtures::{self, id},
};
use aulora_api::{Code, Failure, Id, Server, identity::Device};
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

/// A member as the server describes them.
fn person(user: &str, status: &str, version: i64) -> Value {
    let mut person = fixtures::person(user, user, None);
    person["presence"]["status"] = status.into();
    person["presence"]["version"] = version.into();
    person
}

fn page(people: &[Value], next: Option<&str>) -> Value {
    let next = next.map(|user| json!({"label": user, "user": user}));
    json!({"items": people, "next": next})
}

/// Mira's app, with one account that is in a workspace.
struct App {
    accounts: Accounts,
    number: u64,
    socket: u64,
    people: People,
    ticks: u64,
    wake: Option<u64>,
    retry: Option<Timer>,
    /// The last event of each stream since its snapshot. The connection takes a gap for a loss.
    seqs: BTreeMap<String, i64>,
    says: Vec<Say>,
    /// The questions that wait for an answer: ticket, name and arguments.
    waiting: Vec<(u64, String, Value)>,
    /// The commands that left: operation, name and arguments.
    sent: Vec<(String, String, Value)>,
}

impl App {
    fn new() -> Self {
        Self::with(&[], &[])
    }

    /// With these channels and conversations.
    fn with(channels: &[Value], directs: &[Value]) -> Self {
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
            people: People::new(number),
            ticks: 0,
            wake: None,
            retry: None,
            seqs: BTreeMap::new(),
            says: vec![],
            waiting: vec![],
            sent: vec![],
        };
        this.carry(first);
        this.settle();
        this.arrive(channels, directs);
        this
    }

    fn now(&self) -> Now {
        Now {
            ticks: self.ticks,
            unix: START + self.ticks as i64,
        }
    }

    fn account(&self) -> &Account {
        self.accounts.account(self.number).unwrap()
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { socket, .. } => self.socket = socket,
                Do::Frame { text, .. } => {
                    let frame: Value = serde_json::from_str(&text).unwrap();
                    if frame["type"] == "command" {
                        let text = |key: &str| frame[key].as_str().unwrap().to_owned();
                        let args = frame["args"].clone();
                        self.sent.push((text("op"), text("name"), args));
                    }
                }
                Do::Send { ticket, ask, .. } => {
                    let body = ask.body.as_ref().map_or("null", |body| body.expose());
                    let body = serde_json::from_str(body).unwrap();
                    let name = ask.path.trim_start_matches("/v2/query/").to_owned();
                    self.waiting.push((ticket, name, body));
                }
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

    /// Passes on everything that the accounts say.
    fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            if told.is_empty() {
                return;
            }
            for told in told {
                let now = self.now();
                let step = self.people.told(&mut self.accounts, &told, now);
                self.take(step);
            }
        }
    }

    fn call(&mut self, call: impl FnOnce(&mut People, &mut Accounts, Now) -> Step) {
        let now = self.now();
        let step = call(&mut self.people, &mut self.accounts, now);
        self.take(step);
        self.settle();
    }

    fn handle(&mut self, event: Event) {
        let now = self.now();
        let dos = self.accounts.handle(event, now);
        self.carry(dos);
        self.settle();
    }

    fn hear(&mut self, frame: Server) {
        let socket = self.socket;
        self.handle(Event::Received { socket, frame });
    }

    /// The server lets this device in, and says everything from the start.
    fn arrive(&mut self, channels: &[Value], directs: &[Value]) {
        self.hear(Server::Welcome {
            epoch: START + self.ticks as i64,
            user: id("mira"),
            session: id("s1"),
        });
        self.seqs.clear();
        let own = json!({"me": {"choice": "automatic",
            "presence": {"user": "mira", "status": "online", "text": null, "version": 1}}});
        for (stream, data) in [
            ("user:mira", fixtures::user(true, directs, false)),
            ("people", own),
            ("workspace", fixtures::workspace(&[], channels)),
        ] {
            let stream = stream.into();
            self.hear(Server::Snapshot {
                stream,
                head: 1,
                data,
            });
        }
        // The names in the lists aren't what these tests are about.
        let own = ["people.sections", "people.directory", "people.note"];
        self.waiting
            .retain(|(_, name, _)| own.contains(&name.as_str()));
    }

    fn event(&mut self, stream: &str, kind: &str, data: Value) {
        let seq = self.seqs.entry(stream.to_owned()).or_insert(1);
        *seq += 1;
        let seq = *seq;
        self.hear(Server::Event {
            stream: stream.into(),
            seq,
            kind: kind.into(),
            data: Some(data),
        });
    }

    fn cut(&mut self) {
        let socket = self.socket;
        self.handle(Event::Closed {
            socket,
            refused: None,
        });
    }

    fn reconnect(&mut self, directs: &[Value]) {
        self.ticks += 60_000;
        self.waiting.clear();
        let timer = self.retry.take().unwrap();
        self.handle(Event::Woke(timer));
        self.arrive(&[], directs);
    }

    /// Lets time pass, a wake at a time.
    fn pass(&mut self, time: u64) {
        let end = self.ticks + time;
        while let Some(at) = self.wake.filter(|at| *at <= end) {
            self.ticks = self.ticks.max(at);
            self.call(People::tick);
        }
        self.ticks = end;
    }

    /// The names of the questions that wait.
    fn asked(&self) -> Vec<&str> {
        let waiting = self.waiting.iter();
        waiting.map(|(_, name, _)| name.as_str()).collect()
    }

    /// Answers the oldest question with this name, and returns what it asked.
    fn answer(&mut self, name: &str, status: u16, body: &Value) -> Value {
        let mut waiting = self.waiting.iter();
        let at = waiting.position(|(_, own, _)| own == name);
        let at = at.unwrap_or_else(|| panic!("{name} wasn't asked: {:?}", self.waiting));
        let (ticket, _, args) = self.waiting.remove(at);
        let body = body.to_string();
        self.handle(Event::Replied {
            ticket,
            reply: Some(Reply { status, body }),
            refused: None,
        });
        args
    }

    fn refuse(&mut self, name: &str, code: Code) {
        let body = serde_json::to_value(failure(code)).unwrap();
        self.answer(name, 400, &body);
    }

    /// The last command with this name.
    fn last(&self, name: &str) -> (Id, Value) {
        let sent = self.sent.iter().rfind(|(_, own, _)| own == name);
        let (op, _, args) = sent.unwrap_or_else(|| panic!("{name} wasn't sent: {:?}", self.sent));
        (id(op), args.clone())
    }

    fn done(&mut self, name: &str, output: Value) {
        let (op, _) = self.last(name);
        self.hear(Server::Done { op, output });
    }

    fn fail(&mut self, name: &str, code: Code) {
        let (op, _) = self.last(name);
        let error = failure(code);
        self.hear(Server::Failed { op, error });
    }

    /// Takes Mira out of the workspace.
    fn leave(&mut self) {
        let mut nobody = fixtures::access(&[], false);
        nobody["me"] = Value::Null;
        self.event("workspace", "access", nobody);
    }

    fn said(&mut self) -> Vec<Say> {
        std::mem::take(&mut self.says)
    }
}

fn failure(code: Code) -> Failure {
    Failure {
        code,
        message: "Not like this.".into(),
        retry_after_ms: None,
    }
}
