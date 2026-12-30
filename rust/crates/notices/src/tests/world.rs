//! A made-up server with a memory, and an app with real accounts, real stores in memory and
//! one [`Notices`]. Everyone in it is made up too.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use aulora_account::{
    Accounts, Chance, Departed, Do, Event, Kept, Now, Saved, Timer,
    fixtures::{self, id},
};
use aulora_api::{
    Code, Failure, Id, Server, SessionOver,
    chat::{Mentions, Message, Replies, Unread},
    identity::Device,
};
use aulora_api_client::{Origin, Reply, Secret};
use aulora_storage::{
    Account as Owner, Clock, KeyError, MemoryBackend, Options, SecretVault, Store, VaultKeys,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::*;

pub(crate) const START: i64 = 1_800_000_000_000;
pub(crate) const MINUTE: u64 = 60_000;
pub(crate) const HOME: &str = "https://chat.example.org";
/// Everything that a channel allows.
const ALL: &str = "1125899906842623";

#[derive(Clone, Default)]
struct Time(Arc<AtomicU64>);

impl Clock for Time {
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

pub(crate) fn no(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

/// What the server has.
pub(crate) struct World {
    pub channels: Vec<Value>,
    pub directs: Vec<Value>,
    pub categories: Vec<Value>,
    pub sections: Value,
    pub people: BTreeMap<String, String>,
    pub messages: Vec<Message>,
    pub read: BTreeMap<String, i64>,
    /// Threads that Mira follows, and up to where they have seen the mentions in them.
    pub threads: BTreeMap<String, i64>,
    pub preferences: Value,
    pub status: &'static str,
    pub cards: BTreeMap<String, &'static str>,
    pub queue: Value,
    /// When GitHub was asked for that. Null before the first time.
    pub synced_at: Value,
    pub connections: Value,
    pub files: Value,
    /// What the server keeps for For you.
    pub waits: Vec<Value>,
    /// How many threads are on a page.
    pub page: usize,
    pub calls: BTreeMap<String, Value>,
    pub meetings: BTreeMap<String, Value>,
    pub waiting: Value,
    pub wakes: BTreeMap<String, Value>,
    /// What this phone was woken for and is over.
    pub gone: Value,
    /// These channels aren't for Mira any more.
    pub lost: BTreeSet<String>,
    /// Mira isn't in the workspace any more.
    pub removed: bool,
    /// Mira can only read until then.
    pub timeout: Option<i64>,
    events: Vec<(String, i64, &'static str, Value)>,
    /// Older events than these are gone.
    pub kept_from: i64,
}

impl World {
    fn new() -> Self {
        let mut people = BTreeMap::new();
        for (user, name) in [("theo", "Theo Park"), ("nina", "Nina Finch")] {
            people.insert(user.into(), name.into());
        }
        Self {
            channels: vec![channel("general", 0), channel("trips", 1)],
            directs: vec![direct("dm", &["mira", "theo"])],
            categories: vec![],
            sections: json!([
                ["meetings", "available"],
                ["board", "available"],
                ["github", "available"],
                ["drive", "available"],
            ]),
            people,
            messages: vec![],
            read: BTreeMap::new(),
            threads: BTreeMap::new(),
            preferences: preferences(&json!({}), &json!([])),
            status: "automatic",
            cards: BTreeMap::new(),
            queue: json!([]),
            synced_at: json!(START),
            connections: json!([]),
            files: json!([]),
            waits: vec![],
            page: 50,
            calls: BTreeMap::new(),
            meetings: BTreeMap::new(),
            waiting: json!([]),
            wakes: BTreeMap::new(),
            gone: json!([]),
            lost: BTreeSet::new(),
            removed: false,
            timeout: None,
            events: vec![],
            kept_from: 0,
        }
    }

    fn head(&self, stream: &str) -> i64 {
        let own = self.events.iter().filter(|(own, ..)| own == stream);
        own.map(|(_, seq, ..)| *seq).max().unwrap_or(1)
    }

    fn mentions(&self, thread: &str) -> bool {
        let seen = self.threads.get(thread).copied().unwrap_or_default();
        let mut all = self.replies(thread);
        all.any(|message| message.mentions_me && message.seq > seen)
    }

    fn replies<'a>(&'a self, thread: &'a str) -> impl Iterator<Item = &'a Message> {
        let own = move |message: &&Message| {
            message
                .thread
                .as_ref()
                .is_some_and(|own| own.as_str() == thread)
                && message.deleted_at.is_none()
        };
        self.messages.iter().filter(own)
    }

    fn root(&self, thread: &str) -> Message {
        let mut all = self.messages.iter();
        let mut root = all.find(|own| own.id.as_str() == thread).unwrap().clone();
        let count = self.replies(thread).count();
        root.replies = self.replies(thread).last().map(|last| Replies {
            count: count as u32,
            last_at: last.at,
            people: vec![last.author.clone()],
        });
        root
    }

    fn counts(&self, channel: &str) -> Unread {
        let read = self.read.get(channel).copied().unwrap_or_default();
        let all = self.messages.iter();
        let own: Vec<&Message> = all
            .filter(|one| one.channel.as_str() == channel && one.thread.is_none())
            .filter(|one| one.deleted_at.is_none())
            .collect();
        let new = own
            .iter()
            .filter(|one| one.seq > read && one.author.as_str() != "mira");
        let mass = new
            .clone()
            .filter(|one| one.mentions.everyone && !one.mentions_me)
            .count() as u32;
        let named = new.clone().filter(|one| one.mentions_me).count() as u32;
        let mut threads = 0;
        for thread in self.threads.keys() {
            let here = self.root(thread).channel.as_str() == channel;
            threads += u32::from(here && self.mentions(thread));
        }
        Unread {
            channel: id(channel),
            read,
            // The server stops counting there.
            unread: new.count().min(100) as u32,
            mentions: named + mass,
            mass_mentions: mass,
            threads,
            last_at: own.last().map(|one| one.at),
            last_seq: own.last().map(|one| one.seq),
            last_author: own.last().map(|one| one.author.clone()),
            cursor: self.head(&format!("activity:{channel}")),
        }
    }

    fn workspace(&self) -> Value {
        let there = |one: &&Value| !self.lost.contains(one["id"].as_str().unwrap());
        let channels: Vec<Value> = self.channels.iter().filter(there).cloned().collect();
        let mut all = fixtures::workspace(&self.categories, &channels);
        all["access"]["me"]["sections"] = self.sections.clone();
        // The same as in the conversation, as on a server.
        all["access"]["me"]["permissions"] = json!(ALL);
        all["access"]["me"]["timeoutUntil"] = json!(self.timeout);
        all
    }

    fn snapshot(&self, stream: &str) -> Option<Value> {
        if let Some(channel) = stream.strip_prefix("activity:") {
            return (!self.lost.contains(channel)).then(|| json!(self.counts(channel)));
        }
        Some(match stream {
            "user:mira" => fixtures::user(!self.removed, &self.directs, false),
            "workspace" => self.workspace(),
            "for_you:mira" => json!({"entries": self.waits}),
            "calls" => {
                let calls: Vec<&Value> = self.calls.values().collect();
                json!({"available": true, "calls": calls})
            }
            "meetings" => {
                let meetings: Vec<&Value> = self.meetings.values().collect();
                json!({"meetings": meetings, "own": [], "waiting": self.waiting})
            }
            _ => json!({}),
        })
    }

    fn answer(&self, query: &str, args: &Value) -> Result<Value, Failure> {
        let gone = || no(Code::NotFound, "Not here.");
        let text = |name: &str| args[name].as_str().unwrap_or_default();
        let window = |all: Vec<&Message>, limit: usize| {
            let from = all.len().saturating_sub(limit);
            json!({"messages": all[from..], "older": from > 0, "newer": false})
        };
        let limit = args["limit"].as_u64().unwrap_or(100) as usize;
        let is_there = |one: &Message| {
            let seq = args["from"]["seq"].as_i64();
            match args["from"]["type"].as_str() {
                Some("after") => one.seq > seq.unwrap(),
                Some("before") => one.seq < seq.unwrap(),
                _ => true,
            }
        };
        Ok(match query {
            "people.by_id" => {
                let users = args["users"].as_array().unwrap().iter();
                let known = users.filter_map(|user| {
                    let user = user.as_str()?;
                    Some(fixtures::person(user, self.people.get(user)?, None))
                });
                json!(known.collect::<Vec<_>>())
            }
            "chat.unread" => {
                let all = args["channels"].as_array().unwrap().iter();
                let all = all.map(|one| one.as_str().unwrap());
                let all = all.filter(|one| !self.lost.contains(*one));
                json!(all.map(|one| self.counts(one)).collect::<Vec<_>>())
            }
            "chat.history" => {
                let channel = text("channel");
                if self.lost.contains(channel) {
                    return Err(no(Code::Denied, "Not yours."));
                }
                let own = self.messages.iter().filter(|one| {
                    one.channel.as_str() == channel && one.thread.is_none() && is_there(one)
                });
                let mut own: Vec<&Message> = own.collect();
                if args["from"]["type"] == "after" {
                    // Those that come next, and not the newest.
                    own.truncate(limit);
                }
                window(own, limit)
            }
            "chat.messages" => {
                let wanted = args["messages"].as_array().unwrap();
                let there = self.messages.iter().filter(|one| {
                    wanted.contains(&json!(one.id)) && !self.lost.contains(one.channel.as_str())
                });
                json!(there.collect::<Vec<_>>())
            }
            "chat.threads" => {
                let key = |thread: &str| {
                    let last = self.root(thread).replies.map_or(0, |own| own.last_at);
                    (self.mentions(thread), last)
                };
                // One whose last reply was deleted is no thread any more.
                let all = self.threads.keys();
                let all = all.filter(|own| self.replies(own).next().is_some());
                let mut all: Vec<&String> = all.collect();
                all.sort_by_key(|thread| std::cmp::Reverse(key(thread)));
                let before = &args["before"];
                if let Some(at) = before["last"]["at"].as_i64() {
                    let mentioned = before["mentioned"] == true;
                    all.retain(|own| key(own) < (mentioned, at));
                }
                let page = &all[..all.len().min(self.page)];
                let items: Vec<Value> = page
                    .iter()
                    .map(|own| {
                        json!({"root": self.root(own), "mentioned": self.mentions(own),
                            "replied": true})
                    })
                    .collect();
                let next = page.last().filter(|_| all.len() > page.len());
                let next = next.map(|own| {
                    let (mentioned, at) = key(own);
                    json!({"mentioned": mentioned, "last": {"at": at, "id": own}})
                });
                json!({"items": items, "next": next})
            }
            "chat.thread" => {
                let thread = text("thread");
                let replies = self.replies(thread).filter(|one| is_there(one));
                let replies = window(replies.collect(), limit);
                let following = self.threads.contains_key(thread);
                json!({"root": self.root(thread), "replies": replies, "following": following})
            }
            "chat.loose_replies" => {
                let seq = self.messages.last().map_or(0, |one| one.seq);
                let after = args["after"].as_i64().unwrap_or(i64::MAX);
                let own = self.messages.iter().filter(|one| {
                    let thread = one.thread.as_ref();
                    one.channel.as_str() == text("channel")
                        && one.seq > after
                        && one.author.as_str() != "mira"
                        && thread.is_some_and(|own| !self.threads.contains_key(own.as_str()))
                });
                json!({"messages": own.collect::<Vec<_>>(), "seq": seq})
            }
            "notifications.preferences" => self.preferences.clone(),
            "people.status" => json!({
                "choice": self.status,
                "presence": {"user": "mira", "status": "online", "text": null, "version": 1},
            }),
            "board.card" => {
                let card = text("card");
                let title = self.cards.get(card).ok_or_else(gone)?;
                self::card(card, title)
            }
            "board.titles" => {
                let all = args["cards"].as_array().unwrap().iter();
                let known = all.filter_map(|card| {
                    let title = self.cards.get(card.as_str()?)?;
                    Some(json!({"card": card, "board": "b1", "title": title}))
                });
                json!(known.collect::<Vec<_>>())
            }
            "github.queue" => json!({"items": self.queue, "syncedAt": self.synced_at}),
            "github.waiting" => self.queue.get(0).cloned().unwrap_or_default(),
            "connections.list" => self.connections.clone(),
            "files.notices" => self.files.clone(),
            "notifications.wake" => {
                let wake = args["wake"].as_str().unwrap_or("w1");
                self.wakes.get(wake).cloned().unwrap_or_default()
            }
            "notifications.seen" => self.gone.clone(),
            "calls.get" => self.calls.get(text("call")).cloned().ok_or_else(gone)?,
            "meetings.get" => {
                let found = self.meetings.get(text("meeting"));
                found.cloned().ok_or_else(gone)?
            }
            _ => return Err(gone()),
        })
    }
}

pub(crate) fn channel(name: &str, position: i32) -> Value {
    let mut channel = fixtures::channel(name, "text", position);
    channel["permissions"] = json!(ALL);
    channel
}

pub(crate) fn direct(name: &str, people: &[&str]) -> Value {
    let mut direct = fixtures::direct(name, people);
    direct["permissions"] = json!(ALL);
    direct
}

pub(crate) fn preferences(workspace: &Value, channels: &Value) -> Value {
    json!({"workspace": workspace, "dnd": "broadcasts", "noReviews": false,
        "noConnections": false, "channels": channels, "next": null})
}

pub(crate) fn card(card: &str, title: &str) -> Value {
    let summary = json!({"id": card, "column": "c1", "title": title, "priority": "none",
        "labels": [], "assignees": [], "startAt": null, "dueAt": null, "estimateMinutes": null,
        "hasNotes": false, "checklistDone": 0, "checklistTotal": 0, "links": 0, "files": 0,
        "timer": {"trackedMs": 0, "running": null}, "archived": false, "creator": "theo",
        "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false});
    json!({"board": "b1", "summary": summary, "notes": "", "checklist": [],
        "githubLinks": [], "links": [], "files": []})
}

pub(crate) fn call(
    own: &str,
    channel: &str,
    version: i64,
    ringing: &[&str],
    inside: &[&str],
) -> Value {
    let participant = |user: &&str| {
        json!({"user": user, "generation": 1, "identity": user, "guest": null, "joinedAt": 1,
            "media": {"muted": false, "deafened": false, "camera": false, "sharing": false},
            "silenced": false, "client": null, "rights": null})
    };
    let inside: Vec<Value> = inside.iter().map(participant).collect();
    let status = if ringing.is_empty() {
        "active"
    } else {
        "ringing"
    };
    json!({"id": own, "channel": channel, "kind": "video", "status": status,
        "initiator": "theo", "version": version, "room": 1, "startedAt": 1, "ringing": ringing,
        "sharer": null, "participants": inside, "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null, "putOut": null,
        "codecs": ["vp8"], "report": false, "serverNow": 1})
}

pub(crate) fn meeting(own: &str, starts_at: i64, status: &str) -> Value {
    json!({"id": own, "title": "Trail plan", "description": "", "startsAt": starts_at,
        "durationMinutes": null, "leadMinutes": 5, "opensAt": starts_at - 300_000,
        "endsAt": starts_at + 3_600_000, "channel": null, "inviteOnly": true,
        "people": ["mira"], "roles": [], "createdBy": "theo", "status": status,
        "locked": false, "call": null, "invited": true, "hosts": false, "early": false,
        "copied": false})
}

pub(crate) fn review(number: u64) -> Value {
    json!({"reason": "reviewRequested", "item": {"repository": "ridge/maps", "number": number,
        "kind": "pull", "title": "Draw the north trail", "state": "open", "draft": false,
        "url": "https://github.com/ridge/maps", "author": "theo", "labels": [],
        "updatedAt": "2027-01-15T08:00:00Z"}})
}

pub(crate) fn connection(state: &str) -> Value {
    json!({"service": "github", "state": state, "id": "g1", "account": null, "access": null,
        "lost": null, "connectedAt": null, "restingUntil": null})
}

fn empty(origin: &str, time: &Time) -> Store {
    let mut store = Store::open_with_clock(
        MemoryBackend::default(),
        VaultKeys(Vault::default()),
        Owner::new(origin, "mira").unwrap(),
        Options::default(),
        time.clone(),
    )
    .unwrap();
    store.authorize().unwrap();
    store
}

/// Mira's app and the server.
pub(crate) struct App {
    pub accounts: Accounts,
    pub notices: Notices,
    pub world: World,
    stores: BTreeMap<String, Store>,
    time: Time,
    /// Whose sockets these are.
    sockets: BTreeMap<u64, u64>,
    follows: BTreeSet<(u64, String)>,
    timers: BTreeMap<Timer, u64>,
    wake: Option<u64>,
    /// Somebody else who is signed in to the first server on this device from the next start on.
    /// The server never answers their connection.
    pub other_person: Option<&'static str>,
    events: VecDeque<Event>,
    /// Whether anyone can reach the server.
    pub online: bool,
    /// Queries whose answers are held back.
    pub slow: BTreeSet<&'static str>,
    held: Vec<(u64, Option<Reply>)>,
    /// Every question so far.
    pub asked: Vec<String>,
    /// Changes that wait for an answer: operation, name and arguments.
    pub changes: Vec<(u64, Id, String, Value)>,
    /// What the system shows now.
    pub screen: Vec<Notice>,
    /// Everything that it ever showed.
    pub shown: Vec<Notice>,
    pub woken: Vec<(Option<Id>, Outcome)>,
    pub says: Vec<String>,
    /// What the app wrote for a process beside it.
    pub ledger: String,
}

/// What a process beside the app came to.
pub(crate) struct Left {
    pub outcome: Outcome,
    pub ledger: String,
}

impl App {
    /// Mira is signed in and online, and nothing has happened yet.
    pub fn start() -> Self {
        Self::with(World::new(), Settings::default(), &[HOME])
    }

    pub fn with_two() -> Self {
        let other = "https://harbor.example.org";
        Self::with(World::new(), Settings::default(), &[HOME, other])
    }

    pub fn world(change: impl FnOnce(&mut World)) -> Self {
        let mut world = World::new();
        change(&mut world);
        Self::with(world, Settings::default(), &[HOME])
    }

    fn with(world: World, settings: Settings, origins: &[&str]) -> Self {
        let time = Time::default();
        let store = |origin: &&str| ((*origin).to_owned(), empty(origin, &time));
        let stores = origins.iter().map(store).collect();
        let (accounts, _) = Accounts::new(Device::default(), chance());
        let mut this = Self {
            accounts,
            notices: Notices::new(settings, 0),
            world,
            stores,
            time,
            sockets: BTreeMap::new(),
            follows: BTreeSet::new(),
            timers: BTreeMap::new(),
            wake: None,
            other_person: None,
            events: VecDeque::new(),
            online: true,
            slow: BTreeSet::new(),
            held: vec![],
            asked: vec![],
            changes: vec![],
            screen: vec![],
            shown: vec![],
            woken: vec![],
            says: vec![],
            ledger: String::new(),
        };
        this.sign_in();
        this.pass(1_000);
        this
    }

    fn sign_in(&mut self) {
        let kept = |origin: &str, user: &str| Kept {
            origin: Origin::parse(origin).unwrap(),
            user: id(user),
            session: id("s1"),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        let mira = self.stores.keys().map(|origin| kept(origin, "mira"));
        let other = self.other_person.map(|user| Kept {
            token: Secret::new("other"),
            ..kept(HOME, user)
        });
        let saved = Saved {
            accounts: mira.chain(other).collect(),
            visit: None,
        };
        let now = self.now();
        let dos = self.accounts.shown(true, now);
        self.carry(dos);
        self.happens(Event::Recalled(Ok(saved)));
    }

    /// The app ends. The server goes on, and so does the time.
    pub fn quit(&mut self) {
        self.sockets.clear();
        self.follows.clear();
        self.timers.clear();
        self.events.clear();
        self.held.clear();
        self.changes.clear();
        self.wake = None;
        self.accounts = Accounts::new(Device::default(), chance()).0;
        self.notices = Notices::new(self.notices.settings().clone(), 0);
    }

    /// Everything that this device has is gone, as on another one.
    pub fn wipe(&mut self) {
        for (origin, store) in &mut self.stores {
            *store = empty(origin, &self.time);
        }
    }

    /// The same, and nothing can be read or written before the store is authorized again.
    pub fn wipe_and_close(&mut self) {
        for store in self.stores.values_mut() {
            assert!(store.deny().confirmed());
        }
    }

    /// The device was without a connection for longer than its stores may be read. Call it while
    /// the app is closed.
    pub fn lets_leases_run_out(&mut self) {
        let lease = Options::default().lease + Duration::from_secs(1);
        self.pass(lease.as_millis() as u64);
    }

    /// The app starts again on the same device.
    pub fn launch(&mut self) {
        self.sign_in();
        self.pass(1_000);
    }

    pub fn store(&mut self, origin: &str) -> &mut Store {
        self.stores.get_mut(origin).unwrap()
    }

    pub fn number(&self) -> u64 {
        self.accounts.all()[0].number
    }

    pub fn now(&self) -> Now {
        let ticks = self.time.0.load(Relaxed);
        Now {
            ticks,
            unix: START + ticks as i64,
        }
    }

    pub fn server_now(&self) -> i64 {
        self.now().unix
    }

    fn hear(&mut self, socket: u64, frame: Server) {
        self.events.push_back(Event::Received { socket, frame });
    }

    fn carry(&mut self, dos: Vec<Do>) {
        for one in dos {
            match one {
                Do::Open { token, .. } if token.expose() == "other" => {}
                Do::Open { socket, origin, .. } => {
                    let mut all = self.accounts.all().iter();
                    let owner = all.find(|own| own.kept.origin == origin).unwrap().number;
                    if !self.online {
                        let refused = None;
                        self.events.push_back(Event::Closed { socket, refused });
                        continue;
                    }
                    self.sockets.insert(socket, owner);
                    let epoch = self.server_now();
                    let (user, session) = (id("mira"), id("s1"));
                    let welcome = Server::Welcome {
                        epoch,
                        user,
                        session,
                    };
                    self.hear(socket, welcome);
                }
                Do::Close { socket } => {
                    self.sockets.remove(&socket);
                    self.follows.retain(|(own, _)| *own != socket);
                }
                Do::Frame { socket, text } => self.frame(socket, &text),
                Do::Send { ticket, ask, .. } => {
                    let query = ask.path.rsplit('/').next().unwrap().to_owned();
                    let args = ask.body.as_ref().map_or("null", Secret::expose);
                    let args = serde_json::from_str(args).unwrap();
                    self.asked.push(query.clone());
                    self.question(ticket, query, args);
                }
                Do::Wake { timer, after } => {
                    self.timers.insert(timer, self.now().ticks + after);
                }
                Do::Keep { ticket, .. } => {
                    let (kept, gone) = (true, Departed::Gone);
                    self.events.push_back(Event::Saved { ticket, kept, gone });
                }
                _ => {}
            }
        }
    }

    fn question(&mut self, ticket: u64, query: String, args: Value) {
        let reply = self.online.then(|| match self.world.answer(&query, &args) {
            Ok(answer) => Reply {
                status: 200,
                body: answer.to_string(),
            },
            Err(failure) => Reply {
                status: 400,
                body: serde_json::to_string(&failure).unwrap(),
            },
        });
        if self.slow.contains(query.as_str()) {
            self.held.push((ticket, reply));
        } else {
            self.reply(ticket, reply);
        }
    }

    fn reply(&mut self, ticket: u64, reply: Option<Reply>) {
        let refused = None;
        self.events.push_back(Event::Replied {
            ticket,
            reply,
            refused,
        });
    }

    /// What was held back arrives, as it was when it was asked.
    pub fn answer_all(&mut self) {
        self.slow.clear();
        for (ticket, reply) in std::mem::take(&mut self.held) {
            self.reply(ticket, reply);
        }
        self.settle();
    }

    /// The server says no to what was held back.
    pub fn refuse_all(&mut self) {
        self.slow.clear();
        for (ticket, _) in std::mem::take(&mut self.held) {
            let failure = no(Code::Denied, "Not yours.");
            let reply = Some(Reply {
                status: 403,
                body: serde_json::to_string(&failure).unwrap(),
            });
            self.reply(ticket, reply);
        }
        self.settle();
    }

    /// The server is too busy for what was held back.
    pub fn too_busy(&mut self) {
        self.slow.clear();
        for (ticket, _) in std::mem::take(&mut self.held) {
            let failure = no(Code::Unavailable, "Try again.");
            let reply = Some(Reply {
                status: 503,
                body: serde_json::to_string(&failure).unwrap(),
            });
            self.reply(ticket, reply);
        }
        self.settle();
    }

    fn frame(&mut self, socket: u64, text: &str) {
        let frame: Value = serde_json::from_str(text).unwrap();
        let stream = frame["stream"].as_str().unwrap_or_default().to_owned();
        match frame["type"].as_str().unwrap() {
            "subscribe" => {
                self.follows.insert((socket, stream.clone()));
                let cursor = frame["cursor"].as_i64();
                let head = self.world.head(&stream);
                match cursor.filter(|cursor| *cursor >= self.world.kept_from) {
                    Some(cursor) => {
                        let events = self.world.events.clone().into_iter();
                        let own = events.filter(|(own, seq, ..)| *own == stream && *seq > cursor);
                        for (stream, seq, kind, data) in own {
                            let event = Server::Event {
                                stream,
                                seq,
                                kind: kind.into(),
                                data: Some(data),
                            };
                            self.hear(socket, event);
                        }
                    }
                    None => {
                        let Some(data) = self.world.snapshot(&stream) else {
                            let error = no(Code::Denied, "Not yours.");
                            self.hear(socket, Server::Closed { stream, error });
                            return;
                        };
                        let stream = stream.clone();
                        self.hear(socket, Server::Snapshot { stream, head, data });
                    }
                }
                let cursor = head;
                self.hear(socket, Server::Ready { stream, cursor });
            }
            "unsubscribe" => {
                self.follows.remove(&(socket, stream));
            }
            "command" => {
                let op = id(frame["op"].as_str().unwrap());
                let name = frame["name"].as_str().unwrap().to_owned();
                let again = self.changes.iter().any(|(_, own, ..)| *own == op);
                if !again {
                    self.changes.push((socket, op, name, frame["args"].clone()));
                }
            }
            "ping" => self.hear(socket, Server::Pong),
            _ => {}
        }
    }

    fn take(&mut self, step: Step) {
        self.carry(step.dos);
        self.screen.retain(|one| !step.hides.contains(&one.id));
        for notice in step.shows {
            self.screen.retain(|one| one.id != notice.id);
            self.screen.push(notice.clone());
            self.shown.push(notice);
        }
        self.woken.extend(step.woken);
        self.says.extend(step.says);
        self.wake = step.wake.map(|after| self.now().ticks + after);
        for job in step.jobs {
            let Some(account) = self.accounts.account(job.account) else {
                continue;
            };
            let store = self.stores.get_mut(account.kept.origin.as_str()).unwrap();
            self.ledger = job.ledger().unwrap_or(std::mem::take(&mut self.ledger));
            if let Some(back) = job.run(store) {
                let now = self.now();
                let step = self.notices.back(&mut self.accounts, back, now);
                self.take(step);
            }
        }
    }

    /// Until nobody has anything to say any more.
    pub fn settle(&mut self) {
        loop {
            let told = self.accounts.told();
            if !told.is_empty() {
                let now = self.now();
                let step = self.notices.told(&mut self.accounts, &told, now);
                self.take(step);
                continue;
            }
            let Some(event) = self.events.pop_front() else {
                return;
            };
            let now = self.now();
            let dos = self.accounts.handle(event, now);
            self.carry(dos);
            // An answer to the accounts themselves is told to nobody.
            let step = self.notices.told(&mut self.accounts, &[], now);
            self.take(step);
        }
    }

    pub fn happens(&mut self, event: Event) {
        self.events.push_back(event);
        self.settle();
    }

    pub fn call(&mut self, call: impl FnOnce(&mut Notices, &mut Accounts, Now) -> Step) {
        let now = self.now();
        let step = call(&mut self.notices, &mut self.accounts, now);
        self.take(step);
        self.settle();
    }

    /// Lets time pass, with everything that is due in it.
    pub fn pass(&mut self, time: u64) {
        let end = self.now().ticks + time;
        loop {
            let timer = self.timers.iter().min_by_key(|(_, at)| **at);
            let timer = timer.map(|(timer, at)| (*timer, *at));
            let next = timer.map(|(_, at)| at).into_iter().chain(self.wake).min();
            let Some(at) = next.filter(|at| *at <= end) else {
                break;
            };
            self.time.0.fetch_max(at, Relaxed);
            if self.wake == Some(at) {
                self.wake = None;
                self.call(Notices::tick);
            } else if let Some((timer, _)) = timer {
                self.timers.remove(&timer);
                self.happens(Event::Woke(timer));
            }
        }
        self.time.0.fetch_max(end, Relaxed);
    }

    /// A push wakes a process that has the sign-in and this ledger of the app.
    pub fn beside(&self, app: &str, wake: &str) -> Left {
        let now = self.now();
        let mut accounts = Accounts::new(Device::default(), chance()).0;
        let kept = self.accounts.all().iter().map(|own| own.kept.clone());
        let saved = Saved {
            accounts: kept.collect(),
            visit: None,
        };
        // It never opens the connection.
        drop(accounts.handle(Event::Recalled(Ok(saved)), now));
        let number = accounts.all()[0].number;
        let mut notices = Notices::new(self.notices.settings().clone(), 0);
        let mut left = String::new();
        let mut steps = vec![notices.woken(&mut accounts, number, Some(id(wake)), now)];
        while let Some(step) = steps.pop() {
            if let Some((_, outcome)) = step.woken.into_iter().next() {
                for job in step.jobs {
                    if let Apart::Write(text) = job.run_apart(&[]) {
                        left = text;
                    }
                }
                return Left {
                    outcome,
                    ledger: left,
                };
            }
            for job in step.jobs {
                let apart = job.run_apart(&[app, &left]);
                match apart {
                    Apart::Back(back) => steps.push(notices.back(&mut accounts, back, now)),
                    Apart::Write(text) => left = text,
                    Apart::Nothing => {}
                }
            }
            for one in step.dos {
                let Do::Send { ticket, ask, .. } = one else {
                    continue;
                };
                let query = ask.path.rsplit('/').next().unwrap();
                let args = ask.body.as_ref().map_or("null", Secret::expose);
                let args = serde_json::from_str(args).unwrap();
                let answer = self.world.answer(query, &args).unwrap();
                let replied = Event::Replied {
                    ticket,
                    reply: Some(Reply {
                        status: 200,
                        body: answer.to_string(),
                    }),
                    refused: None,
                };
                drop(accounts.handle(replied, now));
                let told = accounts.told();
                steps.push(notices.told(&mut accounts, &told, now));
            }
        }
        panic!("the push has no answer");
    }

    // What others do.

    /// The server puts something on Mira's list. Something new about it takes the old one's place,
    /// and so does another call of the same person.
    pub fn waits(&mut self, kind: &str, subject: &str, deed: &str, by: Option<&str>) -> Value {
        let channel = self.world.calls.get(subject);
        let channel = channel.map(|call| call["channel"].clone());
        let calls = kind == "missedCall";
        let id = match by.filter(|_| calls) {
            Some(by) => format!("{kind}-of-{by}"),
            None => format!("{kind}-{subject}"),
        };
        let mut old = self.world.waits.iter();
        let old = old.find(|one| calls && one["id"] == id.as_str());
        let count = old.map_or(1, |one| one["count"].as_u64().unwrap() + 1);
        let entry = json!({"id": id, "kind": kind, "subject": subject, "channel": channel,
            "deed": deed, "by": by, "at": self.server_now(), "seen": false, "count": count});
        self.world.waits.retain(|one| one["id"] != entry["id"]);
        self.world.waits.push(entry.clone());
        self.emit("for_you:mira", "entry", json!({"id": id, "entry": entry}));
        entry
    }

    /// Something happens on a stream, and everyone who follows it hears of it.
    pub fn emit(&mut self, stream: &str, kind: &'static str, data: Value) {
        if let Some(deed) = kind.strip_prefix("board.") {
            let (card, by) = (data["card"].as_str(), data["actor"].as_str());
            self.waits("card", card.unwrap(), deed, by);
        }
        let seq = self.world.head(stream) + 1;
        self.world
            .events
            .push((stream.into(), seq, kind, data.clone()));
        let follows = self.follows.iter().filter(|(_, own)| own == stream);
        let sockets: Vec<u64> = follows.map(|(socket, _)| *socket).collect();
        for socket in sockets {
            let event = Server::Event {
                stream: stream.into(),
                seq,
                kind: kind.into(),
                data: Some(data.clone()),
            };
            self.hear(socket, event);
        }
        self.settle();
    }

    fn counted(&mut self, channel: &str) {
        let stream = format!("activity:{channel}");
        let mut counts = self.world.counts(channel);
        counts.cursor += 1;
        self.emit(&stream, "activity", json!(counts));
    }

    /// Someone writes. A moment passes before that.
    pub fn say(&mut self, channel: &str, author: &str, text: &str) -> String {
        self.write(channel, author, text, |_| {})
    }

    pub fn write(
        &mut self,
        channel: &str,
        author: &str,
        text: &str,
        change: impl FnOnce(&mut Message),
    ) -> String {
        self.pass(10);
        let own = self.add(channel, author, text, change);
        self.counted(channel);
        own
    }

    /// Someone writes in the same moment as the one before.
    pub fn at_once(&mut self, channel: &str, author: &str, text: &str) {
        self.add(channel, author, text, |_| {});
        self.counted(channel);
    }

    /// The server has it, and nobody hears of it yet.
    pub fn add(
        &mut self,
        channel: &str,
        author: &str,
        text: &str,
        change: impl FnOnce(&mut Message),
    ) -> String {
        let seq = self.world.messages.len() as i64 + 1;
        let mut message = Message {
            id: id(&format!("m{seq}")),
            channel: id(channel),
            seq,
            author: id(author),
            at: self.server_now(),
            body: Some(text.into()),
            thread: None,
            reply_to: None,
            attachments: vec![],
            mentions: Mentions::default(),
            mentions_me: false,
            reactions: vec![],
            replies: None,
            edited_at: None,
            deleted_at: None,
            pinned_at: None,
            system: None,
        };
        change(&mut message);
        self.world.messages.push(message);
        format!("m{seq}")
    }

    /// Mira reads everything in a channel, on another device.
    pub fn read_elsewhere(&mut self, channel: &str) {
        let seq = self.world.messages.len() as i64;
        self.world.read.insert(channel.into(), seq);
        self.emit("user:mira", "read", json!({"id": channel, "seq": seq}));
    }

    /// Only those who have the conversation open are told of that.
    pub fn edit(&mut self, message: &str, text: &str) {
        let mut all = self.world.messages.iter_mut();
        let own = all.find(|own| own.id.as_str() == message).unwrap();
        own.body = Some(text.into());
    }

    /// The app follows as many channels as it may, and this one isn't among them.
    pub fn follows_no_more(&mut self, channel: &str) {
        let stream = format!("activity:{channel}");
        self.follows.retain(|(_, own)| *own != stream);
    }

    /// It asks for the counts of a channel without being told of anything new there.
    pub fn asks_for_counts(&mut self, channel: &str) {
        let seq = self.world.read.get(channel).copied().unwrap_or_default();
        self.emit("user:mira", "read", json!({"id": channel, "seq": seq}));
    }

    pub fn delete(&mut self, message: &str) {
        let now = self.server_now();
        let mut all = self.world.messages.iter_mut();
        let own = all.find(|own| own.id.as_str() == message).unwrap();
        (own.deleted_at, own.body) = (Some(now), None);
        let channel = own.channel.to_string();
        self.counted(&channel);
    }

    /// Mira may not read this channel any more.
    pub fn lose(&mut self, channel: &str) {
        self.world.lost.insert(channel.into());
        self.change_rights();
    }

    /// The server sends what Mira may do, and which channels they are in.
    pub fn change_rights(&mut self) {
        let access = self.world.workspace()["access"].clone();
        self.emit("workspace", "access", access);
    }

    pub fn ring(&mut self, call: Value) {
        let own = call["id"].as_str().unwrap().to_owned();
        self.world.calls.insert(own.clone(), call.clone());
        self.emit("calls", "call", json!({"id": own, "call": call}));
    }

    pub fn hang_up(&mut self, call: &str) {
        self.world.calls.remove(call);
        self.emit("calls", "call", json!({"id": call, "call": null}));
    }

    pub fn meet(&mut self, meeting: Value) {
        let own = meeting["id"].as_str().unwrap().to_owned();
        self.world.meetings.insert(own.clone(), meeting.clone());
        self.emit(
            "meetings",
            "meeting",
            json!({"id": own, "meeting": meeting}),
        );
    }

    // The connection.

    pub fn cut(&mut self) {
        self.online = false;
        let sockets = std::mem::take(&mut self.sockets);
        self.follows.clear();
        for (socket, _) in sockets {
            let refused = None;
            self.events.push_back(Event::Closed { socket, refused });
        }
        self.settle();
    }

    /// The password is another one now, so everybody has to sign in again.
    pub fn lapse(&mut self) {
        let reason = Some(SessionOver::PasswordChanged);
        for (socket, _) in std::mem::take(&mut self.sockets) {
            self.hear(socket, Server::SignInRequired { reason });
        }
        self.settle();
    }

    pub fn reconnect(&mut self) {
        self.online = true;
        self.pass(40_000);
    }

    /// The server takes the oldest change, or refuses it.
    pub fn settle_change(&mut self, refused: Option<Failure>) -> (String, Value) {
        let (socket, op, name, args) = self.changes.remove(0);
        let output = Value::Null;
        self.hear(
            socket,
            match refused {
                None => Server::Done { op, output },
                Some(error) => Server::Failed { op, error },
            },
        );
        self.settle();
        (name, args)
    }

    // What there is.

    /// Titles and bodies of what the system shows.
    pub fn sees(&self) -> Vec<(&str, &str)> {
        let all = self.screen.iter();
        all.map(|one| (one.title.as_str(), one.body.as_str()))
            .collect()
    }

    pub fn front(&mut self, places: Vec<Place>) {
        let account = self.number();
        let views = places.into_iter().map(|place| View { account, place });
        let views = views.collect();
        self.call(|notices, accounts, now| notices.front(accounts, views, now));
    }

    pub fn set(&mut self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.notices.settings().clone();
        change(&mut settings);
        self.call(|notices, accounts, now| notices.set(accounts, settings, now));
    }

    pub fn choose(&mut self, edit: Edit) {
        let number = self.number();
        self.call(|notices, accounts, now| notices.choose(accounts, number, &edit, now));
    }

    pub fn list(&mut self) {
        let number = self.number();
        self.call(|notices, accounts, now| notices.list(accounts, number, true, now));
        self.pass(1_000);
    }

    pub fn inbox(&self) -> Inbox {
        let (number, now) = (self.number(), self.now());
        self.notices.inbox(&self.accounts, number, now).unwrap()
    }

    /// Titles in the list, with a star for those that are new.
    pub fn rows(&self) -> Vec<String> {
        let all = self.inbox().entries.into_iter();
        all.map(|one| format!("{}{}", if one.new { "* " } else { "" }, one.title))
            .collect()
    }

    pub fn badge(&self) -> (u32, bool) {
        let badge = self.notices.badge(&self.accounts, self.now());
        (badge.count, badge.dot)
    }
}

pub(crate) fn at(channel: &str) -> Place {
    Place::Channel {
        channel: id(channel),
        message: None,
    }
}
