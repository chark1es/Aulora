//! Conversations, with a store in memory that answers at once.

mod alerts;
mod arriving;
mod board;
mod calendar;
mod calling;
mod camera;
mod channels;
mod drive;
mod files;
mod flood;
mod github;
mod google;
mod keeping;
mod lists;
mod meetings;
mod notes;
mod own;
mod own_screen;
mod people;
mod reacting;
mod reading;
mod review;
mod searching;
mod sharing;

use aulora_api::{
    access::Permissions,
    chat::{ChannelSnapshot, Mentions, Message, Window},
};
use aulora_storage::{Account as Owner, DataKey, KeyError, KeyProvider, MemoryBackend, Store};

use super::*;
use crate::{
    chat::{Board, Does, Room, Said, State, Text},
    finding::{PAUSE, SETTLE},
    stores::Hands,
};

struct NoKeys;

impl KeyProvider for NoKeys {
    fn wrap(&self, _: &Owner, _: &DataKey) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable("nothing is kept".into()))
    }
    fn unwrap(&self, _: &Owner, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Owner) -> Result<(), KeyError> {
        Ok(())
    }
}

fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

fn message(seq: i64, author: &str) -> Message {
    Message {
        id: id(&format!("m{seq}")),
        channel: id("general"),
        seq,
        author: id(author),
        at: seq * 600_000,
        body: Some(format!("text {seq}")),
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
    }
}

/// Mira's phone, in a workspace with one channel.
struct Phone {
    client: Client,
    stores: BTreeMap<u64, (Store, Hands)>,
    account: u64,
    socket: u64,
    ticks: u64,
    /// Whether the time of day goes on too, as on every phone. Without it, only what counts
    /// from a moment passes.
    has_clock: bool,
    /// The last event that a test made up, of each stream. The connection takes a gap for a
    /// loss.
    seqs: BTreeMap<String, i64>,
    /// Everything that left, since someone looked.
    out: Vec<Do>,
    errands: Vec<String>,
    /// The phone's disk hasn't answered yet about what the calendar and GitHub keep there.
    is_slow: bool,
    held: Vec<Errand>,
}

impl Phone {
    /// The app has just started, and nobody has answered it.
    fn before(client: Client, out: &[Do], stores: BTreeMap<u64, (Store, Hands)>) -> Self {
        Self {
            account: client.accounts.all()[0].number,
            client,
            stores,
            socket: socket(out),
            ticks: 0,
            has_clock: false,
            seqs: BTreeMap::new(),
            out: vec![],
            errands: vec![],
            is_slow: false,
            held: vec![],
        }
    }

    fn new() -> Self {
        Self::start(BTreeMap::new())
    }

    /// With what an earlier run of the app has left.
    fn start(stores: BTreeMap<u64, (Store, Hands)>) -> Self {
        Self::start_as(stores, false)
    }

    fn start_as(stores: BTreeMap<u64, (Store, Hands)>, is_slow: bool) -> Self {
        let (client, out) = one_account();
        let mut this = Self::before(client, &out, stores);
        this.is_slow = is_slow;
        this.settle(out);
        this.hear(welcome());
        this.hear(snapshot("user:mira", user(true, &[], false)));
        let mut general = channel("general", "text", 0);
        general["permissions"] = json!(Permissions::ALL.bits().to_string());
        this.hear(snapshot("workspace", workspace(&[], &[general])));
        this.out.clear();
        this
    }

    /// With the channel open, and these messages in it.
    fn with(messages: Vec<Message>) -> Self {
        let mut this = Self::new();
        this.act(&Action::OpenChannel(this.account, id("general")));
        let window = Window {
            messages,
            older: false,
            newer: false,
        };
        let data = serde_json::to_value(ChannelSnapshot { window, read: 0 }).unwrap();
        this.hear(snapshot("chat:general", data));
        this.hear(Server::Ready {
            stream: "chat:general".into(),
            cursor: 1,
        });
        this.client.hints();
        this
    }

    fn room(&self) -> Room {
        Room {
            account: self.account,
            channel: id("general"),
            thread: None,
        }
    }

    fn now(&self) -> Now {
        let mut now = later(self.ticks);
        if self.has_clock {
            now.unix += self.ticks as i64;
        }
        now
    }

    fn settle(&mut self, out: Vec<Do>) {
        let now = self.now();
        self.out.extend(out);
        loop {
            let mut errands = match self.is_slow {
                true => vec![],
                false => std::mem::take(&mut self.held),
            };
            errands.extend(self.client.errands());
            if errands.is_empty() {
                return;
            }
            for errand in errands {
                match errand {
                    Errand::Run {
                        account,
                        work: work @ crate::stores::Work::Services { .. },
                    } if self.is_slow => self.held.push(Errand::Run { account, work }),
                    Errand::Open { account, owner } => {
                        self.errands.push(format!("open {account}"));
                        self.stores.entry(account).or_insert_with(|| {
                            let memory = MemoryBackend::default();
                            let store = Store::open(memory, NoKeys, owner, Default::default());
                            (store.unwrap(), Hands::default())
                        });
                    }
                    Errand::Run { account, work } => {
                        let (store, hands) = self.stores.get_mut(&account).unwrap();
                        let backs = hands.run(store, work);
                        let stored = Stored::Back { account, backs };
                        let out = self.client.stored(stored, now);
                        self.out.extend(out);
                    }
                    Errand::Remember { account, job } => {
                        let (store, _) = self.stores.get_mut(&account).unwrap();
                        if let Some(back) = job.run(store) {
                            let stored = Stored::Remembered(back);
                            let out = self.client.stored(stored, now);
                            self.out.extend(out);
                        }
                    }
                    Errand::Mark(_) => {}
                    Errand::Close(account) => self.errands.push(format!("close {account}")),
                    Errand::Clear(account) => self.errands.push(format!("clear {account}")),
                }
            }
        }
    }

    fn call(&mut self, call: impl FnOnce(&mut Client, Now) -> Vec<Do>) {
        let now = self.now();
        let out = call(&mut self.client, now);
        self.settle(out);
    }

    /// Someone goes to another app. Android can end this one from now on, and says nothing.
    fn is_left(&mut self) {
        self.call(|client, now| client.shown(false, now));
    }

    fn hear(&mut self, frame: Server) {
        let socket = self.socket;
        self.call(|client, now| client.handle(Event::Received { socket, frame }, now));
    }

    fn event(&mut self, seq: i64, message: &Message) {
        self.hear(Server::Event {
            stream: "chat:general".into(),
            seq,
            kind: "message".into(),
            data: Some(serde_json::to_value(message).unwrap()),
        });
    }

    fn act(&mut self, action: &Action) {
        self.call(|client, now| acts(client, action, &Typed::default(), now));
    }

    /// What the next screen says before the phone's own disk has answered, and what after that.
    fn says(&mut self, action: &Action) -> [String; 2] {
        let now = self.now();
        let out = self.client.act(action, &Typed::default(), now);
        let first = status(&mut self.client);
        self.settle(out);
        [first, status(&mut self.client)]
    }

    /// Nothing comes from the server any more.
    fn cut(&mut self) {
        let closed = Event::Closed {
            socket: self.socket,
            refused: None,
        };
        self.call(|client, now| client.handle(closed, now));
    }

    fn does(&mut self, message: &str, does: Does) {
        let action = Action::Message(self.room(), id(message), does);
        self.act(&action);
    }

    /// Someone types, as the field reports it.
    fn write(&mut self, text: &str) {
        let room = self.room();
        self.call(|client, now| client.write(&room, text.into(), now));
    }

    fn send(&mut self) {
        let room = self.room();
        self.call(|client, now| client.send(&room, now));
    }

    fn board(&mut self) -> Board {
        let (room, now) = (self.room(), self.now());
        self.client.board(&room, now).unwrap()
    }

    fn rows(&mut self) -> Vec<Said> {
        let (room, count) = (self.room(), self.board().keys.len());
        let rows = (0..count).map(|at| self.client.said(&room, at).unwrap());
        rows.collect()
    }

    /// The commands of this kind that left, as the server reads them.
    fn left(&mut self, name: &str) -> Vec<Value> {
        let calls = self.out.iter().filter_map(|one| match one {
            Do::Frame { text, .. } => serde_json::from_str::<Value>(text).ok(),
            _ => None,
        });
        calls.filter(|call| call["name"] == name).collect()
    }

    fn done(&mut self, call: &Value, output: Value) {
        let op = id(call["op"].as_str().unwrap());
        self.hear(Server::Done { op, output });
    }

    /// Lets time pass, and does what was to happen meanwhile.
    fn pass(&mut self, time: u64) {
        self.ticks += time;
        self.call(Client::tick);
    }
}

#[test]
fn someone_opens_a_channel_and_writes() {
    let mut phone = Phone::with(vec![message(1, "theo"), message(2, "mira")]);
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.title, "general");
    assert_eq!(shown.shape.room, Some(phone.room()));
    assert_eq!(shown.status, None);
    // Nobody knows yet what to call Theo, and the phone asks.
    let requests = sent(&phone.out);
    let (ticket, _, _) = *requests
        .iter()
        .find(|(_, path, _)| *path == "/v2/query/people.by_id")
        .unwrap();
    let before = phone.board().keys;
    phone.call(|client, now| {
        let theo = person("theo", "Theo Park", None);
        client.handle(reply(ticket, 200, json!([theo])), now)
    });
    // Its row is the same one, and looks different.
    let after = phone.board().keys;
    assert_eq!(before[0].0, after[0].0);
    assert_ne!(before[0].1, after[0].1);
    let rows = phone.rows();
    assert_eq!(rows[0].author, "Theo Park");
    assert_eq!(rows[1].author, "You");
    assert_eq!(rows[1].before, rows[0].at);
    assert_eq!(rows[0].spoken(Some("9:41")), "New. Theo Park, 9:41: text 1");

    phone.write("hello");
    assert_eq!(phone.board().field.fill, None);
    phone.send();
    // The field has to be emptied, and the message waits below the others.
    assert_eq!(phone.board().field.fill.as_deref(), Some(""));
    let hints = phone.client.hints();
    assert!(hints.contains(&Hint::End(phone.room())), "{hints:?}");
    let ticks = hints.iter().filter(|hint| **hint == Hint::Tick);
    assert_eq!(ticks.count(), 1);
    let waiting = phone.rows().pop().unwrap();
    assert_eq!(waiting.text, Text::Message("hello".into()));
    assert_eq!(waiting.state, State::Sending);
    let call = phone.left("chat.send").remove(0);
    assert_eq!(call["args"]["body"], "hello");
    phone.event(
        2,
        &Message {
            body: Some("hello".into()),
            ..message(3, "mira")
        },
    );
    phone.done(&call, json!({"id": "m3", "seq": 3, "at": 0}));
    let rows = phone.rows();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].state, State::Here);
}

#[test]
fn a_message_with_files_needs_no_words() {
    let mut own = message(1, "mira");
    own.attachments = vec![id("a1")];
    let mut phone = Phone::with(vec![own, message(2, "mira")]);
    for (message, can_send) in [("m1", true), ("m2", false)] {
        phone.does(message, Does::Edit);
        phone.board();
        phone.write("");
        assert_eq!(phone.board().field.can_send, can_send);
        phone.write("words");
        assert!(phone.board().field.can_send);
    }
}

#[test]
fn a_field_is_left_alone_while_someone_types() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    // Android fills a new field once, also with nothing.
    assert_eq!(phone.board().field.fill.as_deref(), Some(""));
    assert!(!phone.board().field.can_send);
    phone.write("he");
    assert!(phone.board().field.can_send);
    phone.event(2, &message(2, "theo"));
    assert_eq!(phone.board().field.fill, None);
    phone.write(&"a".repeat(4_001));
    let problem = phone.board().field.problem;
    assert_eq!(problem.as_deref(), Some("This is one character too long."));
    assert!(!phone.board().field.can_send);
    phone.send();
    assert!(phone.left("chat.send").is_empty());
    phone.write("  ");
    assert_eq!(phone.board().field.problem, None);
    assert!(!phone.board().field.can_send);
    phone.client.hints();
    phone.send();
    let said = Hint::Say("Write a message first".into());
    assert_eq!(phone.client.hints(), [said]);
}

#[test]
fn a_message_can_be_answered_changed_and_deleted() {
    let mut phone = Phone::with(vec![message(1, "theo"), message(2, "mira")]);
    phone.does("m1", Does::Choose);
    let of_theo = titles(&mut phone.client);
    assert!(of_theo.contains(&"Reply".into()) && !of_theo.contains(&"Edit".into()));
    phone.does("m1", Does::Reply);
    // The list of what to do is gone, and the field says what it is for.
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert_eq!(
        phone.board().field.cue.as_deref(),
        Some("Replying to …: text 1")
    );
    phone.write("yes");
    phone.send();
    let call = phone.left("chat.send").remove(0);
    assert_eq!(call["args"]["replyTo"], "m1");
    assert_eq!(phone.board().field.cue, None);

    phone.write("later");
    phone.does("m2", Does::Edit);
    let field = phone.board().field;
    assert!(field.is_edit);
    assert_eq!(field.fill.as_deref(), Some("text 2"));
    phone.write("text two");
    phone.send();
    let call = phone.left("chat.edit").remove(0);
    assert_eq!(
        call["args"],
        json!({"message": "m2", "body": "text two", "seen": 0})
    );
    // What was there before the edit is back.
    let field = phone.board().field;
    assert!(!field.is_edit);
    assert_eq!(field.fill.as_deref(), Some("later"));

    phone.does("m2", Does::Delete);
    assert_eq!(view(&mut phone.client).shape.title, "Delete this message?");
    assert!(phone.left("chat.delete").is_empty());
    phone.act(&Action::Continue);
    assert_eq!(phone.left("chat.delete").len(), 1);
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
}

#[test]
fn a_word_is_found_and_its_message_opened() {
    let mut phone = Phone::with(vec![message(1, "theo"), message(2, "mira")]);
    let account = phone.account;
    phone.act(&Action::Back);
    phone.act(&Action::OpenSearch(account));
    assert!(status(&mut phone.client).starts_with("Type a word"));
    phone.call(|client, now| client.search("text", now));
    assert!(status(&mut phone.client).starts_with("Searching"));
    phone.pass(PAUSE);
    let requests = sent(&phone.out);
    let asked = requests
        .iter()
        .find(|(_, path, _)| path.ends_with("chat.messages"));
    let (ticket, _, body) = asked.expect("the server is asked about each hit");
    assert_eq!(body["messages"], json!(["m2", "m1"]));
    let (ticket, found) = (*ticket, json!([message(1, "theo"), message(2, "mira")]));
    phone.call(|client, now| client.handle(reply(ticket, 200, found), now));
    let mut rows = view(&mut phone.client).rows;
    assert_eq!(rows.len(), 3);
    assert_eq!((&*rows[0].title, rows[0].is_heading), ("Messages", true));
    rows.remove(0);
    assert_eq!(rows[0].title, "You · general");
    assert_eq!((&*rows[1].detail, rows[1].at), ("text 1", Some(600_000)));
    let marks = rows[1].marks.iter().map(|mark| (mark.from, mark.to));
    assert_eq!(marks.collect::<Vec<_>>(), [(0, 4)]);

    // The channel was closed a moment ago, so its stream is still there.
    phone.client.hints();
    phone.act(&rows[1].tap.clone().unwrap().0);
    let room = phone.room();
    assert_eq!(view(&mut phone.client).shape.room, Some(room.clone()));
    assert_eq!(phone.client.hints(), [Hint::Show(room, 1)]);
    phone.act(&Action::Back);
    assert_eq!(view(&mut phone.client).rows.len(), 3);
    phone.act(&Action::Back);
    assert!(phone.client.finding.is_empty() && phone.client.ahead.is_empty());
}

#[test]
fn the_index_is_filled_only_with_what_the_phone_can_spare() {
    let mut phone = Phone::new();
    let account = phone.account;
    let reads = |phone: &mut Phone| {
        let out = std::mem::take(&mut phone.out);
        out.iter().any(|one| match one {
            Do::Frame { text, .. } => {
                text.contains(r#""type":"subscribe""#) && text.contains("chat:general")
            }
            _ => false,
        })
    };
    let limits = |phone: &mut Phone, metered: bool, saving: bool| {
        phone.call(|client, now| client.limits(metered, saving, now));
    };
    // Nobody has said yet what the connection costs.
    phone.pass(60_000);
    assert!(!reads(&mut phone));
    for (metered, saving) in [(true, false), (false, true)] {
        limits(&mut phone, metered, saving);
        phone.pass(60_000);
        assert!(!reads(&mut phone));
    }
    limits(&mut phone, false, false);
    phone.pass(SETTLE - 1);
    assert!(!reads(&mut phone));
    phone.pass(1);
    // First it asks what is new. An older server doesn't know that question.
    let ticket = {
        let asked = sent(&phone.out);
        let mut asked = asked.iter();
        let asked = asked.find(|(_, path, _)| *path == "/v2/query/chat.heads");
        asked.expect("the server is asked what is new").0
    };
    let refused = json!({"code": "not_found", "message": "Not here.", "retryAfterMs": null});
    phone.call(|client, now| client.handle(reply(ticket, 404, refused), now));
    assert!(reads(&mut phone));

    // In the background nothing goes on, and nothing begins.
    phone.call(|client, now| client.shown(false, now));
    assert!(phone.client.ahead.is_empty());
    phone.pass(60_000);
    assert!(phone.client.ahead.is_empty() && phone.client.finding_wake().is_none());

    // The server was silent for so long that the app connects anew. Someone who searches then
    // doesn't wait, also where data costs something.
    phone.call(|client, now| client.shown(true, now));
    limits(&mut phone, true, true);
    phone.act(&Action::OpenSearch(account));
    assert!(phone.client.ahead.is_empty());
    phone.socket = socket(&phone.out);
    phone.hear(welcome());
    assert!(phone.client.ahead.contains_key(&account));
    phone.act(&Action::Back);
    assert!(phone.client.ahead.is_empty());
}

#[test]
fn a_name_is_offered_and_completed() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let room = phone.room();
    let caret = |phone: &mut Phone, at: usize| {
        phone.call(|client, now| client.caret(&room, Some(at), now));
    };
    let answer = |phone: &mut Phone, to: &str, body: Value| {
        let requests = sent(&phone.out);
        let last = requests.iter().rev().find(|(_, path, _)| *path == to);
        let ticket = last.unwrap_or_else(|| panic!("nobody asked {to}")).0;
        phone.call(|client, now| client.handle(reply(ticket, 200, body), now));
    };
    phone.write("🌲 @so ok");
    caret(&mut phone, 6);
    assert!(phone.board().field.offers.is_empty());
    answer(
        &mut phone,
        "/v2/query/access.readers",
        json!(["nina", "theo"]),
    );
    // Theo's name was asked for with their message.
    let people = json!([
        person("nina", "Nina Solberg", None),
        person("theo", "Theo Park", None)
    ]);
    answer(&mut phone, "/v2/query/people.by_id", people);
    let offers = phone.board().field.offers;
    let names: Vec<_> = offers.iter().map(|one| (&*one.name, &*one.kind)).collect();
    assert_eq!(names, [("@Nina Solberg", "person")]);

    phone.call(|client, now| client.complete(&room, 0, now));
    let field = phone.board().field;
    assert_eq!(field.fill.as_deref(), Some("🌲 @Nina Solberg ok"));
    // Behind the space after the name. The tree counts as two.
    assert_eq!(field.caret, Some(17));
    assert!(field.offers.is_empty());
    phone.write("🌲 @Nina Solberg ok");
    phone.send();
    let call = phone.left("chat.send").remove(0);
    assert_eq!(call["args"]["mentions"]["users"], json!(["nina"]));

    phone.write("#gen");
    caret(&mut phone, 4);
    let offers = phone.board().field.offers;
    assert_eq!(
        (&*offers[0].name, &*offers[0].kind),
        ("#general", "channel")
    );
    caret(&mut phone, 0);
    assert!(phone.board().field.offers.is_empty());
}

#[test]
fn somebody_who_is_let_in_later_is_offered_too() {
    const READERS: &str = "/v2/query/access.readers";
    const NAMES: &str = "/v2/query/people.by_id";
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let room = phone.room();
    let caret = |phone: &mut Phone, at: usize| {
        phone.call(|client, now| client.caret(&room, Some(at), now));
    };
    let offers = |phone: &mut Phone| {
        let offers = phone.board().field.offers.into_iter();
        offers.map(|one| one.name).collect::<Vec<_>>()
    };
    phone.write("@th");
    caret(&mut phone, 3);
    assert!(phone.answer(READERS, json!(["mira", "theo"])));
    phone.answer(NAMES, json!([person("theo", "Theo Park", None)]));
    assert_eq!(offers(&mut phone), ["@Theo Park"]);
    // Not with every letter.
    caret(&mut phone, 2);
    assert!(!phone.answer(READERS, json!([])));

    phone.pass(aulora_client_chat::mentions::READERS_STAY);
    caret(&mut phone, 3);
    assert_eq!(offers(&mut phone), ["@Theo Park"], "the old answer stays");
    assert!(phone.answer(READERS, json!(["mira", "thea", "theo"])));
    // What she is called is asked for without another letter.
    assert!(phone.answer(NAMES, json!([person("thea", "Thea Holm", None)])));
    assert_eq!(offers(&mut phone), ["@Thea Holm", "@Theo Park"]);
}

#[test]
fn a_link_can_be_opened_from_the_list_too() {
    let body = Some("**Look:** https://a.example/huts.".into());
    let with_link = Message {
        body,
        ..message(1, "theo")
    };
    let mut phone = Phone::with(vec![with_link]);
    let row = phone.rows().remove(0);
    assert_eq!(
        row.text,
        Text::Message("Look: https://a.example/huts.".into())
    );
    assert_eq!(row.marks.len(), 2);
    phone.does("m1", Does::Choose);
    let first = view(&mut phone.client).rows.remove(0);
    assert_eq!(first.title, "Open https://a.example/huts");
    phone.act(&first.tap.unwrap().0);
    let open = Hint::Open("https://a.example/huts".into());
    assert_eq!(phone.client.hints(), [open]);
}

#[test]
fn a_channel_that_a_message_names_can_be_opened() {
    let mut phone = Phone::new();
    let channels = ["general", "plans"].map(|name| {
        let mut channel = channel(name, "text", 0);
        channel["permissions"] = json!(Permissions::ALL);
        channel
    });
    phone.may(&[], &channels);
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    let naming = Message {
        body: Some("See #plans and #general".into()),
        mentions: Mentions {
            // Nobody here knows the last one.
            channels: vec![id("plans"), id("general"), id("secret")],
            ..Mentions::default()
        },
        ..message(1, "theo")
    };
    let window = Window {
        messages: vec![naming],
        older: false,
        newer: false,
    };
    let data = serde_json::to_value(ChannelSnapshot { window, read: 0 }).unwrap();
    phone.hear(snapshot("chat:general", data));
    phone.does("m1", Does::Choose);
    let rows = view(&mut phone.client).rows;
    let opens = rows.iter().filter(|row| row.title.starts_with("Open #"));
    let opens: Vec<_> = opens.collect();
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].title, "Open #plans");
    phone.act(&opens[0].tap.as_ref().unwrap().0);
    let room = view(&mut phone.client).shape.room.unwrap();
    assert_eq!(room.channel, id("plans"));
    // The way back leads to the message, and not to its menu.
    phone.act(&Action::Back);
    let room = view(&mut phone.client).shape.room;
    assert_eq!(room, Some(phone.room()));
}

#[test]
fn only_what_someone_sees_counts_as_read() {
    let mut phone = Phone::with(vec![message(1, "theo"), message(2, "theo")]);
    let room = phone.room();
    let look = |phone: &mut Phone, last: i64| {
        phone.call(|client, now| client.look(&room, Some(last), now));
    };
    look(&mut phone, 1);
    // They go on before anyone could have read it.
    phone.does("m1", Does::Choose);
    phone.pass(1_000);
    assert!(phone.left("chat.mark_read").is_empty());
    // It is covered, so what the list reports then means nothing.
    look(&mut phone, 2);
    phone.pass(1_000);
    assert!(phone.left("chat.mark_read").is_empty());
    phone.act(&Action::Back);
    look(&mut phone, 2);
    phone.call(|client, now| client.shown(false, now));
    phone.pass(1_000);
    assert!(phone.left("chat.mark_read").is_empty());
    phone.call(|client, now| client.shown(true, now));
    look(&mut phone, 2);
    phone.pass(1_000);
    let marks = phone.left("chat.mark_read");
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0]["args"]["seq"], 2);
}

#[test]
fn a_conversation_is_missing_only_once_the_phone_has_looked() {
    let mut phone = Phone::new();
    phone.cut();
    let open = Action::OpenChannel(phone.account, id("general"));
    let [first, then] = phone.says(&open);
    assert_ne!(first, crate::chat::MISSING);
    assert_eq!(then, crate::chat::MISSING);
}

#[test]
fn an_open_channel_is_open_again_in_the_next_run() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.does("m1", Does::Choose);
    let text = serde_json::to_string(&phone.client.place()).unwrap();
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    client.resume(serde_json::from_str::<Option<_>>(&text).unwrap().unwrap());
    let saved = Saved {
        accounts: vec![kept("mira")],
        visit: None,
    };
    client.handle(Event::Recalled(Ok(saved)), NOW);
    let account = client.accounts.all()[0].number;
    // The list of what to do with a message isn't.
    let room = view(&mut client).shape.room.unwrap();
    assert_eq!((room.account, room.channel), (account, id("general")));
}

#[test]
fn words_for_a_conversation_that_is_gone_can_be_copied() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.write("a thought");
    phone.hear(Server::Closed {
        stream: "chat:general".into(),
        error: Failure {
            code: Code::Denied,
            message: "No.".into(),
            retry_after_ms: None,
        },
    });
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.title, "What you wrote");
    assert!(shown.shape.text.unwrap().ends_with("a thought"));
    phone.act(&Action::CopyRescued);
    assert_eq!(phone.client.hints(), [Hint::Copy("a thought".into())]);
    phone.act(&Action::Back);
    let field = phone.board().field;
    assert!(field.refusal.is_some());
    assert!(phone.client.rescued.is_empty());
}

#[test]
fn nobody_writes_where_somebody_signs_out() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, room, now) = (phone.account, phone.room(), phone.now());
    // The phone's disk takes its time, so the account is still there.
    let out = phone
        .client
        .act(&Action::SignOut(account), &Typed::default(), now);
    let is_covered = |phone: &mut Phone| {
        let shown = view(&mut phone.client);
        assert!(phone.client.has(account) && shown.busy);
        assert_eq!(shown.shape.title, "Ridgeline");
        assert!(shown.rows.is_empty() && shown.shape.buttons.is_empty());
        assert!(phone.client.panes.open(&account).is_empty());
    };
    is_covered(&mut phone);
    assert_eq!(status(&mut phone.client), "Signing out…");

    // From a screen that was still there for a moment, from a notice, and from another app.
    phone.call(|client, now| client.write(&room, "a thought".into(), now));
    phone.call(|client, now| client.send(&room, now));
    let talk = phone.client.talk(&room);
    assert!(talk.is_none_or(|talk| talk.draft(&room.slot()).is_empty()));
    assert_eq!(phone.client.attach(&room, "a.jpg".into(), now).0, None);
    let open = Action::OpenChannel(account, id("general"));
    phone.call(|client, now| client.act(&open, &Typed::default(), now));
    is_covered(&mut phone);
    let paper = crate::paper::Paper::People(crate::people::Text::NewChannel);
    phone.put(&paper, 0, "plans");
    let page = phone.client.page(account, &paper, now).unwrap();
    assert!(page.buttons.is_empty(), "{page:?}");
    phone.call(|client, now| client.share(Some("a link".into()), 0, now));
    assert!(!titles(&mut phone.client).contains(&"general".to_owned()));
    phone.client.back();

    // Nobody knows whether the disk has it. The phone tries again, and it stays like that.
    let ticket = |out: &[Do]| {
        out.iter().find_map(|one| match one {
            Do::Keep { ticket, gone, .. } if !gone.is_empty() => Some(*ticket),
            _ => None,
        })
    };
    let saved = |ticket: Option<u64>, gone: Departed| Event::Saved {
        ticket: ticket.expect("somebody leaves"),
        kept: gone == Departed::Gone,
        gone,
    };
    let unsure = saved(ticket(&out), Departed::Unsure);
    phone.call(|client, now| client.handle(unsure, now));
    is_covered(&mut phone);
    let again = phone
        .client
        .handle(Event::Woke(aulora_account::Timer::Leave), now);
    let gone = saved(ticket(&again), Departed::Gone);
    phone.call(|client, now| client.handle(gone, now));
    assert!(!phone.client.has(account));
}

#[test]
fn a_store_goes_with_its_account_and_not_with_a_password() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let account = phone.account;
    phone.act(&Action::SignOut(account));
    let all = [format!("open {account}"), format!("clear {account}")];
    assert_eq!(phone.errands, all);

    let mut phone = Phone::with(vec![message(1, "theo")]);
    let reason = Some(SessionOver::Ended);
    phone.hear(Server::SignInRequired { reason });
    assert_eq!(phone.errands, all);

    // The next sign-in goes on with it.
    for reason in [
        None,
        Some(SessionOver::PasswordChanged),
        Some(SessionOver::RanOut),
    ] {
        let mut phone = Phone::with(vec![message(1, "theo")]);
        phone.hear(Server::SignInRequired { reason });
        assert_eq!(phone.errands, [format!("open {account}")], "{reason:?}");
    }
}
