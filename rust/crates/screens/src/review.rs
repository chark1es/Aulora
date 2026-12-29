//! A workspace without a server, for whoever reviews the app for a store. Someone who enters
//! [`ADDRESS`] gets the same screens as everybody else, because this answers the real client in
//! the way a server does. `.example` is reserved, so no real server can have this address.
//!
//! Nothing here reaches the network. What someone writes lasts until the app ends.

mod made;

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Ask, Bytes, Do, Event, Now};
use aulora_api::{
    API_VERSION, Call, Client as Frame, Code, Command, Config, Failure, Id, QUERY, Query, Server,
    access::{Page, Permission, Permissions},
    attachments::{Attachment, Get, GetLimits, Limits},
    chat::{
        Anchor, Archive, ArchivePage, ChannelSnapshot, Delete, Edit, FollowThread, GetThread,
        History, Locate, Located, MarkRead, Mentions, Message, MessagesById, Pin, Pins, Quote,
        React, Reaction, Reactors, Replies, SendMessage, Sent, ThreadView, Unread, UnreadCounts,
        Window,
    },
    identity::{Device, Session, Sessions, path},
    people::PeopleById,
};
use aulora_api_client::{Gate, Origin, Reply};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// The same as in 1.x.
pub const ADDRESS: &str = "https://demo.aulora.example";

const ME: &str = "me";
const PEOPLE: [(&str, &str); 3] = [
    (ME, "Alex Rivera"),
    ("sam", "Sam Chen"),
    ("jordan", "Jordan Ellis"),
];
const NOTES: &str = "review-notes";
const FILM: &str = "review-film";
const SOUND: &str = "review-sound";
const NOTES_TEXT: &str = "This file stays in the offline demo, like everything else here.\n";
const FILES: &str = "/v2/attachments/content/";
const NOT_HERE: &str = "The offline demo doesn’t have this.";
/// Half a page, on each side of a message.
const HALF: usize = 25;

/// A file of the demo.
struct File {
    id: &'static str,
    name: &'static str,
    mime: &'static str,
    bytes: Vec<u8>,
}

impl File {
    fn named(id: &str) -> Option<Self> {
        let (id, name, mime, bytes) = match id {
            NOTES => (NOTES, "review-notes.txt", "text/plain", NOTES_TEXT.into()),
            FILM => (FILM, "Sunrise.mp4", "video/mp4", made::film()),
            SOUND => (SOUND, "Waves.wav", "audio/wav", made::sound()),
            _ => return None,
        };
        Some(Self {
            id,
            name,
            mime,
            bytes,
        })
    }
}

/// Everything that a server would keep.
#[derive(Default)]
pub(crate) struct Review {
    socket: Option<u64>,
    /// The time of the first connection, from which the first messages count back.
    began: i64,
    /// In the order of all channels together.
    messages: Vec<Message>,
    streams: BTreeSet<String>,
    /// The number of the last event of each stream.
    heads: BTreeMap<String, i64>,
    read: BTreeMap<Id, i64>,
    /// The threads that someone doesn't follow any more.
    left: BTreeSet<Id>,
}

fn id(text: &str) -> Id {
    Id::new(text).expect("the demo's own names are good")
}

fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

fn wire(value: &impl Serialize) -> Value {
    // Plain data, which always has a JSON form.
    serde_json::to_value(value).unwrap_or_default()
}

fn args<T: DeserializeOwned>(args: Value) -> Result<T, Failure> {
    serde_json::from_value(args).map_err(|_| failure(Code::Invalid, NOT_HERE))
}

fn missing() -> Failure {
    failure(Code::NotFound, "That isn’t here any more.")
}

fn is_ours(origin: &Origin) -> bool {
    origin.as_str() == ADDRESS
}

fn channel(name: &str, kind: &str, position: i32, people: &[&str]) -> Value {
    let may = Permissions::of(&[
        Permission::ViewChannel,
        Permission::ReadHistory,
        Permission::SendMessages,
        Permission::SendInThreads,
        Permission::CreateThreads,
        Permission::AddReactions,
        Permission::PinMessages,
    ]);
    let is_direct = !people.is_empty();
    json!({
        "id": name, "kind": kind, "category": null, "name": (!is_direct).then_some(name),
        "topic": null, "position": position, "private": is_direct, "archived": false,
        "joined": true, "permissions": may.bits().to_string(), "people": people,
    })
}

fn person(user: &str, name: &str) -> Value {
    json!({
        "user": user, "name": name, "avatar": null,
        "member": {"user": user, "owner": user == "sam", "bot": false, "nickname": null,
            "roles": [], "joinedAt": 0, "timeoutUntil": null},
        "presence": {"user": user, "status": "online", "text": null, "version": 1},
    })
}

impl Review {
    /// Whether this is for the demo. Then nobody else may carry it out.
    pub fn takes(&self, todo: &Do) -> bool {
        match todo {
            Do::Check { origin, .. }
            | Do::Send { origin, .. }
            | Do::Put { origin, .. }
            | Do::Fetch { origin, .. }
            | Do::Open { origin, .. } => is_ours(origin),
            Do::Frame { socket, .. } | Do::Close { socket } => self.socket == Some(*socket),
            _ => false,
        }
    }

    /// What comes back at once.
    pub fn carry_out(&mut self, todo: Do, now: Now) -> Vec<Event> {
        match todo {
            Do::Check { ticket, .. } => {
                let config = Config {
                    api_version: API_VERSION,
                    version: "2.0.0".into(),
                    min_client_version: "2.0.0".into(),
                    recommended_client_version: None,
                    capabilities: vec![],
                };
                vec![Event::Checked {
                    ticket,
                    gate: Gate::Open(Box::new(config)),
                    refused: None,
                }]
            }
            Do::Send { ticket, ask, .. } => {
                let (status, body) = match self.answer(&ask, now) {
                    Ok(body) => (200, body),
                    Err(failure) => (400, wire(&failure)),
                };
                let reply = Reply {
                    status,
                    body: body.to_string(),
                };
                vec![Event::Replied {
                    ticket,
                    reply: Some(reply),
                    refused: None,
                }]
            }
            Do::Put { ticket, .. } => vec![Event::Replied {
                ticket,
                reply: None,
                refused: None,
            }],
            Do::Fetch {
                ticket,
                path,
                range,
                ..
            } => {
                let file = path.strip_prefix(FILES).and_then(File::named);
                let bytes = file.map(|file| match range {
                    Some(range) => {
                        let all = file.bytes.len();
                        let at = |at: u64| usize::try_from(at).unwrap_or(all).min(all);
                        let part = file.bytes.get(at(range.start)..at(range.end));
                        part.unwrap_or_default().to_vec()
                    }
                    None => file.bytes,
                });
                vec![Event::Fetched {
                    ticket,
                    status: if bytes.is_some() { 200 } else { 404 },
                    bytes: bytes.map(Bytes),
                }]
            }
            Do::Open { socket, .. } => {
                self.socket = Some(socket);
                self.streams.clear();
                if self.messages.is_empty() {
                    self.begin(now.unix);
                }
                let welcome = Server::Welcome {
                    epoch: now.unix,
                    user: id(ME),
                    session: id("review"),
                };
                vec![Event::Received {
                    socket,
                    frame: welcome,
                }]
            }
            Do::Frame { socket, text } => {
                let frames = serde_json::from_str::<Frame>(&text);
                let frames = frames.map(|frame| self.hear(frame, now.unix));
                let events = frames.unwrap_or_default().into_iter();
                events
                    .map(|frame| Event::Received { socket, frame })
                    .collect()
            }
            Do::Close { .. } => {
                self.socket = None;
                vec![]
            }
            _ => vec![],
        }
    }

    /// The messages that are there at first. Nothing in them is about anybody real.
    fn begin(&mut self, now: i64) {
        self.began = now;
        let mut say = |name: &str, channel: &str, author: &str, ago: i64, body: &str| {
            // Every start counts from a higher number. Otherwise the phone's store would take
            // what comes for older than what it has from the last run.
            let seq = now + self.messages.len() as i64;
            self.messages.push(Message {
                id: id(name),
                channel: id(channel),
                seq,
                author: id(author),
                at: now - ago * 60_000,
                body: Some(body.into()),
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
            });
        };
        say(
            "welcome",
            "general",
            "sam",
            35,
            "Welcome to Acme Studio. This workspace is an offline demo. Nothing that you send \
             leaves this phone.",
        );
        say(
            "explore",
            "general",
            "jordan",
            30,
            "Try sending a message, adding a reaction, or opening this thread. You can also look \
             at #design and at our direct messages.",
        );
        say(
            "reply",
            "general",
            ME,
            25,
            "Messages work here as in every other workspace, without an account or a server.",
        );
        say(
            "notes",
            "general",
            "sam",
            22,
            "Here are the notes for the review.",
        );
        say(
            "design",
            "design",
            "jordan",
            20,
            "The **ember** accent and the warm canvas are ready for the launch.",
        );
        say(
            "looks",
            "design",
            ME,
            15,
            "Looks good in light and dark mode.",
        );
        say(
            "media",
            "design",
            "sam",
            12,
            "A film and a sound for the start page.",
        );
        say(
            "news",
            "announcements",
            "sam",
            10,
            "**Aulora 2** is here. Real workspaces use the address of your own server.",
        );
        say(
            "direct",
            "sam-and-me",
            "sam",
            8,
            "Could you look through the launch notes?",
        );
        say(
            "crew",
            "launch-crew",
            "jordan",
            5,
            "Let’s plan the launch in this conversation.",
        );
        for name in ["reply", "notes"] {
            self.change(&id(name), |message| message.thread = Some(id("explore")));
        }
        self.change(&id("notes"), |message| {
            message.attachments = vec![id(NOTES)]
        });
        self.change(&id("media"), |message| {
            message.attachments = vec![id(FILM), id(SOUND)];
        });
        self.change(&id("welcome"), |message| {
            message.pinned_at = Some(message.at)
        });
        self.change(&id("design"), |message| {
            message.reactions = vec![Reaction {
                emoji: "👍".into(),
                count: 1,
                mine: false,
                users: vec![id("sam")],
            }];
        });
        self.count_replies(&id("explore"));
    }

    fn change(&mut self, name: &Id, change: impl FnOnce(&mut Message)) -> Option<Message> {
        let found = self.messages.iter_mut().find(|own| own.id == *name)?;
        change(found);
        Some(found.clone())
    }

    fn get(&self, name: &Id) -> Result<&Message, Failure> {
        let found = self.messages.iter().find(|own| own.id == *name);
        found.ok_or_else(missing)
    }

    /// The first message of a thread says how many there are.
    fn count_replies(&mut self, root: &Id) -> Option<Message> {
        let is_reply =
            |own: &&Message| own.thread.as_ref() == Some(root) && own.deleted_at.is_none();
        let replies: Vec<&Message> = self.messages.iter().filter(is_reply).collect();
        let last_at = replies.last().map(|last| last.at);
        let mut people: Vec<Id> = vec![];
        for reply in replies.iter().rev() {
            if !people.contains(&reply.author) {
                people.push(reply.author.clone());
            }
        }
        let count = replies.len() as u32;
        self.change(root, |message| {
            message.replies = last_at.map(|last_at| Replies {
                count,
                last_at,
                people,
            });
        })
    }

    /// A window over the messages of a channel, or over the replies of a thread.
    fn window(&self, channel: &Id, thread: Option<&Id>, from: Anchor) -> Window {
        let own = self.messages.iter();
        let own: Vec<&Message> = own
            .filter(|own| own.channel == *channel && own.thread.as_ref() == thread)
            .collect();
        let at = |seq: i64| own.partition_point(|own| own.seq < seq);
        let (start, end) = match from {
            Anchor::Oldest => (0, 2 * HALF),
            Anchor::Newest => (own.len().saturating_sub(2 * HALF), own.len()),
            Anchor::Before(seq) => (at(seq).saturating_sub(2 * HALF), at(seq)),
            Anchor::After(seq) => (at(seq + 1), at(seq + 1) + 2 * HALF),
            Anchor::Around(seq) => (at(seq).saturating_sub(HALF), at(seq) + HALF),
        };
        let end = end.min(own.len());
        let start = start.min(end);
        Window {
            messages: own[start..end].iter().map(|&own| own.clone()).collect(),
            older: start > 0,
            newer: end < own.len(),
        }
    }

    fn unread(&self, channel: &Id) -> Unread {
        let read = self.read.get(channel).copied().unwrap_or_default();
        let own = self.messages.iter();
        let own = own.filter(|own| own.channel == *channel && own.thread.is_none());
        let own: Vec<&Message> = own.collect();
        let new = own.iter().filter(|own| own.seq > read);
        let new = new.filter(|own| own.author.as_str() != ME && own.deleted_at.is_none());
        let last = own.last();
        Unread {
            channel: channel.clone(),
            read,
            unread: new.count() as u32,
            mentions: 0,
            mass_mentions: 0,
            threads: 0,
            last_at: last.map(|last| last.at),
            last_seq: last.map(|last| last.seq),
            last_author: last.map(|last| last.author.clone()),
            cursor: self.head(&format!("activity:{channel}")),
        }
    }

    fn head(&self, stream: &str) -> i64 {
        self.heads.get(stream).copied().unwrap_or(self.began)
    }

    fn answer(&self, ask: &Ask, now: Now) -> Result<Value, Failure> {
        let given = ask.body.as_ref().map_or("null", |body| body.expose());
        let given: Value = serde_json::from_str(given).unwrap_or_default();
        match ask.path.as_str() {
            path::SETUP => return Ok(json!({"claimed": true, "complete": true})),
            path::METHODS => {
                return Ok(
                    json!({"local": true, "register": false, "minPasswordLength": 1,
                    "providers": []}),
                );
            }
            // Any name and any password will do.
            path::SIGN_IN => {
                return Ok(json!({"type": "session", "user": ME, "session": "review",
                    "token": "review"}));
            }
            path::SIGN_OUT => return Ok(Value::Null),
            _ => {}
        }
        let name = ask.path.strip_prefix(QUERY);
        let name = name.and_then(|rest| rest.strip_prefix('/'));
        let name = name.ok_or_else(|| failure(Code::NotFound, NOT_HERE))?;
        self.query(name, given, now)
    }

    fn query(&self, name: &str, given: Value, now: Now) -> Result<Value, Failure> {
        Ok(match name {
            PeopleById::NAME => {
                let PeopleById { users } = args(given)?;
                let known = PEOPLE.iter().filter(|(user, _)| users.contains(&id(user)));
                known.map(|(user, name)| person(user, name)).collect()
            }
            Sessions::NAME => wire(&[Session {
                id: id("review"),
                device: Device {
                    name: "This demo".into(),
                    platform: "demo".into(),
                },
                created_at: self.began,
                seen_at: now.unix,
                current: true,
            }]),
            UnreadCounts::NAME => {
                let UnreadCounts { channels } = args(given)?;
                let all = channels.iter().map(|channel| self.unread(channel));
                wire(&all.collect::<Vec<_>>())
            }
            History::NAME => {
                let History { channel, from, .. } = args(given)?;
                wire(&self.window(&channel, None, from))
            }
            GetThread::NAME => {
                let GetThread { thread, from, .. } = args(given)?;
                let root = self.get(&thread)?.clone();
                let replies = self.window(&root.channel, Some(&thread), from);
                let following = !self.left.contains(&thread);
                wire(&ThreadView {
                    root,
                    replies,
                    following,
                })
            }
            Locate::NAME => {
                let Locate { message } = args(given)?;
                let message = self.get(&message)?.clone();
                let root = message.thread.as_ref().map(|root| self.get(root));
                let root = root.transpose()?.cloned();
                let around = root.as_ref().map_or(message.seq, |root| root.seq);
                wire(&Located {
                    window: self.window(&message.channel, None, Anchor::Around(around)),
                    message,
                    root,
                })
            }
            MessagesById::NAME => {
                let MessagesById { messages } = args(given)?;
                let all = self.messages.iter();
                let found: Vec<_> = all.filter(|own| messages.contains(&own.id)).collect();
                wire(&found)
            }
            Archive::NAME => {
                let Archive { channel, .. } = args(given)?;
                let all = self.messages.iter().rev();
                let messages = all.filter(|own| own.channel == channel).cloned();
                wire(&ArchivePage {
                    messages: messages.collect(),
                    before: None,
                })
            }
            Pins::NAME => {
                let Pins { channel, .. } = args(given)?;
                let all = self.messages.iter().rev();
                let pins = all.filter(|own| own.channel == channel && own.pinned_at.is_some());
                wire(&Page {
                    items: pins.cloned().collect::<Vec<_>>(),
                    next: None,
                })
            }
            Reactors::NAME => {
                let Reactors { message, emoji, .. } = args(given)?;
                let mut all = self.get(&message)?.reactions.iter();
                let found = all.find(|own| own.emoji == emoji);
                wire(&Page {
                    items: found.map_or_else(Vec::new, |found| found.users.clone()),
                    next: None,
                })
            }
            Get::NAME => {
                let Get { ids } = args(given)?;
                let files = ids.iter().filter_map(|id| File::named(id.as_str()));
                let files = files.map(|file| Attachment {
                    id: id(file.id),
                    uploader: id("sam"),
                    size: file.bytes.len() as u64,
                    name: Some(file.name.into()),
                    mime: Some(file.mime.into()),
                    dimensions: None,
                    blurhash: None,
                    created_at: self.began,
                    url: format!("{FILES}{}", file.id),
                    thumbnail_url: None,
                });
                wire(&files.collect::<Vec<_>>())
            }
            // Nobody may add one: see the permissions of the channels.
            GetLimits::NAME => wire(&Limits {
                max_bytes: 1,
                part_size: 1,
                max_thumbnail: 1,
            }),
            _ => return Err(failure(Code::NotFound, NOT_HERE)),
        })
    }

    /// What a stream begins with. Nothing if the demo doesn't have it.
    fn snapshot(&self, stream: &str) -> Option<Value> {
        let shown = [
            channel("general", "text", 0, &[]),
            channel("design", "text", 1, &[]),
            channel("announcements", "announcement", 2, &[]),
        ];
        let directs = [
            channel("sam-and-me", "dm", 0, &[ME, "sam"]),
            channel("launch-crew", "group_dm", 0, &[ME, "sam", "jordan"]),
        ];
        let (kind, of) = stream.split_once(':').unwrap_or((stream, ""));
        Some(match kind {
            "user" => json!({"member": true, "directs": directs, "more": false,
                "preferences": []}),
            "workspace" => json!({
                "workspace": {"id": "review", "name": "Acme Studio",
                    "description": "An offline demo", "iconSeed": "review", "logo": null,
                    "owners": ["sam"], "inviteOnly": true, "voiceEnabled": false,
                    "videoEnabled": false, "screenShareEnabled": false,
                    "maxCallParticipants": 1, "addons": []},
                "roles": [], "categories": [],
                "access": {
                    "me": {"user": ME, "owner": false, "nickname": null, "roles": [],
                        "timeoutUntil": null, "permissions": "0", "sections": []},
                    "channels": shown, "more": false,
                },
            }),
            "people" => Value::Null,
            "chat" => {
                let channel = Id::new(of)?;
                wire(&ChannelSnapshot {
                    window: self.window(&channel, None, Anchor::Newest),
                    read: self.read.get(&channel).copied().unwrap_or_default(),
                })
            }
            "activity" => wire(&self.unread(&Id::new(of)?)),
            _ => return None,
        })
    }

    fn hear(&mut self, frame: Frame, now: i64) -> Vec<Server> {
        match frame {
            Frame::Subscribe { stream, .. } => {
                let Some(data) = self.snapshot(&stream) else {
                    let error = failure(Code::NotFound, NOT_HERE);
                    return vec![Server::Closed { stream, error }];
                };
                let head = self.head(&stream);
                self.streams.insert(stream.clone());
                vec![
                    Server::Snapshot {
                        stream: stream.clone(),
                        head,
                        data,
                    },
                    Server::Ready {
                        stream,
                        cursor: head,
                    },
                ]
            }
            Frame::Unsubscribe { stream } => {
                self.streams.remove(&stream);
                vec![]
            }
            Frame::Command(Call { op, name, args, .. }) => {
                let mut out = vec![];
                match self.command(&op, &name, args, now, &mut out) {
                    Ok(output) => out.push(Server::Done { op, output }),
                    Err(error) => out.push(Server::Failed { op, error }),
                }
                out
            }
            // Nothing is ever on its way here.
            Frame::Check(call) => vec![Server::Absent { op: call.op }],
            Frame::Ping => vec![Server::Pong],
            Frame::Signal { .. } | Frame::Activity { .. } => vec![],
        }
    }

    /// Says something on a stream, to whoever follows it.
    fn tell(&mut self, stream: String, kind: &str, data: Value, out: &mut Vec<Server>) {
        let seq = self.head(&stream) + 1;
        self.heads.insert(stream.clone(), seq);
        if self.streams.contains(&stream) {
            out.push(Server::Event {
                stream,
                seq,
                kind: kind.into(),
                data: Some(data),
            });
        }
    }

    fn tell_message(&mut self, message: Option<Message>, out: &mut Vec<Server>) {
        let Some(message) = message else { return };
        let stream = format!("chat:{}", message.channel);
        self.tell(stream, "message", wire(&message), out);
    }

    fn command(
        &mut self,
        op: &Id,
        name: &str,
        given: Value,
        now: i64,
        out: &mut Vec<Server>,
    ) -> Result<Value, Failure> {
        match name {
            SendMessage::NAME => {
                let sent = self.send(op, args(given)?, now, out)?;
                return Ok(wire(&sent));
            }
            Edit::NAME => {
                let Edit { message, body } = args(given)?;
                let changed = self.change(&message, |own| {
                    own.body = Some(body);
                    own.edited_at = Some(now);
                });
                self.tell_message(changed, out);
            }
            Delete::NAME => {
                let Delete { message } = args(given)?;
                let changed = self.change(&message, |own| {
                    own.body = None;
                    own.attachments.clear();
                    own.reactions.clear();
                    own.pinned_at = None;
                    own.deleted_at = Some(now);
                });
                let root = changed.as_ref().and_then(|own| own.thread.clone());
                self.tell_message(changed, out);
                let root = root.and_then(|root| self.count_replies(&root));
                self.tell_message(root, out);
            }
            Pin::NAME => {
                let Pin { message, pinned } = args(given)?;
                let changed = self.change(&message, |own| own.pinned_at = pinned.then_some(now));
                self.tell_message(changed, out);
            }
            React::NAME => {
                let React { message, emoji, on } = args(given)?;
                let changed = self.change(&message, |own| react(own, emoji, on));
                self.tell_message(changed, out);
            }
            FollowThread::NAME => {
                let FollowThread { thread, following } = args(given)?;
                if following {
                    self.left.remove(&thread);
                } else {
                    self.left.insert(thread);
                }
            }
            MarkRead::NAME => {
                let MarkRead { channel, seq } = args(given)?;
                let read = self.read.entry(channel.clone()).or_default();
                *read = seq.max(*read);
                let data = wire(&self.unread(&channel));
                self.tell(format!("activity:{channel}"), "activity", data, out);
            }
            _ => return Err(failure(Code::Denied, NOT_HERE)),
        }
        Ok(Value::Null)
    }

    fn send(
        &mut self,
        op: &Id,
        send: SendMessage,
        now: i64,
        out: &mut Vec<Server>,
    ) -> Result<Sent, Failure> {
        let quote = send.reply_to.as_ref().map(|quoted| self.get(quoted));
        let reply_to = quote.transpose()?.map(|quoted| Quote {
            id: quoted.id.clone(),
            author: quoted.author.clone(),
            excerpt: quoted.body.clone(),
        });
        let sent = Sent {
            // The operation's own name is one that nobody else has.
            id: op.clone(),
            seq: self.messages.last().map_or(0, |last| last.seq) + 1,
            at: now,
        };
        let message = Message {
            id: sent.id.clone(),
            channel: send.channel,
            seq: sent.seq,
            author: id(ME),
            at: now,
            body: Some(send.body),
            thread: send.thread.clone(),
            reply_to,
            attachments: vec![],
            mentions: send.mentions,
            mentions_me: false,
            reactions: vec![],
            replies: None,
            edited_at: None,
            deleted_at: None,
            pinned_at: None,
            system: None,
        };
        self.messages.push(message.clone());
        self.tell_message(Some(message), out);
        // Whoever writes in a thread follows it again.
        self.left.retain(|left| send.thread.as_ref() != Some(left));
        let root = send.thread.and_then(|root| self.count_replies(&root));
        self.tell_message(root, out);
        Ok(sent)
    }
}

/// Repeating it changes nothing.
fn react(message: &mut Message, emoji: String, on: bool) {
    let me = id(ME);
    let at = message.reactions.iter().position(|own| own.emoji == emoji);
    match at.map(|at| &mut message.reactions[at]) {
        Some(own) if on && !own.mine => {
            own.mine = true;
            own.count += 1;
            own.users.push(me);
        }
        Some(own) if !on && own.mine => {
            own.mine = false;
            own.count -= 1;
            own.users.retain(|user| *user != me);
        }
        None if on => message.reactions.push(Reaction {
            emoji,
            count: 1,
            mine: true,
            users: vec![me],
        }),
        _ => {}
    }
    message.reactions.retain(|own| own.count > 0);
}
