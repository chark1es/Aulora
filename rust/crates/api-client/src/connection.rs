//! One socket for one account on one server. This decides what to send and when
//! to try again. It holds no socket and no clock: the caller passes in what
//! happened and the time, and carries out the [`Effect`]s in order.
use aulora_api::{
    Call, Client, Code, EPOCH_MS, Failure, Id, MAX_CLIENT_FRAME, MAX_LARGE_FRAME, Server,
};
use serde_json::Value;
use std::{collections::BTreeMap, mem};

const FIRST_DELAY: u64 = 500;
const LONGEST_DELAY: u64 = 30_000;
/// A connection that lasted this long starts the delays over.
const STABLE: u64 = 10_000;
/// The server's pings are invisible to a page, and a browser can take minutes
/// to notice that a socket is dead. After this silence, send one of our own.
const QUIET: u64 = 25_000;
/// Without any frame for this long after a question or a command, the
/// connection counts as lost. Sending a command again is safe.
const ANSWER: u64 = 10_000;
/// An operation without its own answer for this long is sent again, whatever
/// else arrives. The slowest commands answer after a few seconds.
const PATIENCE: u64 = 30_000;
/// The server drops a client that it hasn't heard for this long. A device that
/// slept so long has no connection left, whatever its system says.
const GONE: u64 = 75_000;
/// A connection is replaced after this long, although it works. The server
/// refuses new operations under an epoch of two weeks, and only a new
/// connection brings a new one. A device's store also closes two weeks after
/// the last [`News::Welcome`], so this keeps it open for whoever stays online.
const REFRESH: u64 = 12 * 60 * 60 * 1000;
/// How long a stream stays open after its last reader, for a quick return.
const GRACE: u64 = 20_000;
/// How many operations wait for an answer at once. The server works on them one
/// after the other, so more would only make every reconnect a burst.
pub const WINDOW: usize = 8;
/// What [`Connection::command`] keeps at most, sent or not: as many operations,
/// and as many bytes. That is four whole documents of the largest size, such as
/// notes that were changed without a connection.
pub const MAX_WAITING: usize = 100;
pub const MAX_WAITING_BYTES: usize = 4 * MAX_LARGE_FRAME;
/// How often an operation is sent again while the server says `Unavailable` or
/// nothing at all.
const TRIES: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Not connected, and trying again by itself.
    Offline,
    Connecting,
    Online,
    /// Nothing happens until [`Connection::signed_in`].
    SignedOut,
    /// The server takes this device for another account now, such as after a
    /// sign-in in another tab. See [`News::OtherAccount`].
    Suspended,
}

/// What subscribers and callers learn.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Link(Link),
    /// Operations saved elsewhere are bound to this epoch before they are sent.
    Welcome {
        epoch: i64,
        user: Id,
    },
    /// The session belongs to this account, and the connection's work to another.
    /// Nothing was sent. The work is kept for its own account, and
    /// [`Connection::signed_in`] goes on with whoever has the session.
    OtherAccount {
        user: Id,
    },
    /// Replaces everything held for the stream, up to and with event `head`.
    Snapshot {
        stream: String,
        head: i64,
        data: Value,
    },
    Event {
        stream: String,
        seq: i64,
        kind: String,
        data: Option<Value>,
    },
    /// The stream is caught up.
    Ready {
        stream: String,
    },
    Signal {
        stream: String,
        kind: String,
        data: Value,
    },
    /// Access to the stream is gone for certain, and it is over: `error` is
    /// [`Code::Denied`] or [`Code::NotFound`]. Purge what was held for it.
    Closed {
        stream: String,
        error: Failure,
    },
    /// The server couldn't serve the stream, for any other reason. This says
    /// nothing about access, so keep everything. The connection asks again by
    /// itself, from the last event, until `Ready` or `Closed`.
    Delayed {
        stream: String,
        error: Failure,
    },
    Done {
        op: Id,
        output: Value,
    },
    Failed {
        op: Id,
        error: Failure,
    },
    /// The answer to [`Connection::check`]: nothing was committed under this
    /// ID, and nothing older can be any more.
    Absent {
        op: Id,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Open a socket, dropping any earlier one.
    Open,
    Close,
    Send(Client),
    /// Ask over HTTP whether the session is good, because a page can't see
    /// why a socket was refused. Answer with [`Connection::probed`] and this
    /// number. A [native](Connection::native) client never gets this.
    Probe(u64),
    /// Call [`Connection::tick`] after this long. Replaces an earlier one.
    Wake(u64),
    Tell(News),
}

struct Pending {
    /// Whose it is. Nobody's yet before the first `Welcome`, which then says it.
    of: Option<Id>,
    call: Call,
    /// When the ID was first sent. Its receipt can be gone some weeks later.
    first: Option<i64>,
    tries: u32,
    /// Send it again at this time.
    after: Option<u64>,
    /// When it was sent on this socket, while its answer is due.
    sent: Option<u64>,
    /// Bytes of its frame.
    size: usize,
}

impl Pending {
    /// When something has to happen to it.
    fn due(&self) -> Option<u64> {
        self.after.or(self.sent.map(|at| at + PATIENCE))
    }
}

/// One view's hold on a stream. The stream stays open until each of its readers
/// has gone to [`Connection::unsubscribe`] or [`Connection::end`].
#[derive(Debug, PartialEq, Eq)]
#[must_use = "the stream stays open until this is given back"]
pub struct Reader {
    stream: String,
    id: u64,
}

/// A stream that someone follows.
#[derive(Default)]
struct Stream {
    /// Whose subscription it is, as for [`Pending`].
    of: Option<Id>,
    /// Each once. There are few, and a set would be more code than all of this in a web page.
    readers: Vec<u64>,
    /// Nobody reads it any more. Let it go at this time.
    leave: Option<u64>,
    /// Closed at the server until a window is shown again.
    resting: bool,
    /// The last event told. Nothing until its snapshot comes.
    cursor: Option<i64>,
    /// Something was missing and is asked for.
    repairing: bool,
    /// Everything is here, and a reader that comes now has to hear so.
    caught_up: bool,
    /// How often in a row the server couldn't serve it.
    tries: u32,
    /// Ask for it again at this time.
    after: Option<u64>,
    /// The server named that time, so nothing may be quicker.
    firm: bool,
}

impl Stream {
    /// Whether the server wants to be left alone about it for now.
    fn has_to_wait(&self) -> bool {
        self.firm && self.after.is_some()
    }

    /// Whether this was a reader, and the last one.
    fn loses(&mut self, reader: &Reader) -> bool {
        let before = self.readers.len();
        self.readers.retain(|id| *id != reader.id);
        self.readers.len() < before && self.readers.is_empty()
    }
}

pub struct Connection {
    link: Link,
    /// Whose connection this is. No other account's work goes over it.
    user: Option<Id>,
    epoch: i64,
    welcomed: u64,
    heard: u64,
    asked: Option<u64>,
    failures: u32,
    retry: Option<u64>,
    streams: BTreeMap<String, Stream>,
    last_reader: u64,
    pending: Vec<Pending>,
    /// The operations of others whose answers are due on this socket, and when
    /// they were sent. Each frame gets one answer.
    relayed: Vec<(Id, u64)>,
    /// The server's time less ours.
    ahead: Option<i64>,
    /// Nobody is at this device now.
    away: bool,
    /// It can't see why the server refused a socket.
    page: bool,
    /// The probe whose answer still counts.
    probe: u64,
    /// Changes with every sign-in and sign-out.
    session: u64,
    /// 0 to 1, for jitter.
    random: fn() -> f64,
}

type Effects = Vec<Effect>;

impl Connection {
    /// For a page in a browser. `random` gives 0 to 1.
    pub fn new(random: fn() -> f64) -> Self {
        Self {
            link: Link::Offline,
            user: None,
            epoch: 0,
            welcomed: 0,
            heard: 0,
            asked: None,
            failures: 0,
            retry: None,
            streams: BTreeMap::new(),
            last_reader: 0,
            pending: vec![],
            relayed: vec![],
            ahead: None,
            away: false,
            page: true,
            probe: 0,
            session: 0,
            random,
        }
    }

    /// For a client that sends its token with the socket's request, and so
    /// sees the answer. Begin with [`Connection::signed_in`].
    pub fn native(random: fn() -> f64) -> Self {
        Self {
            page: false,
            ..Self::new(random)
        }
    }

    /// That of the last [`News::Welcome`], while it holds. For whoever begins to listen later.
    pub fn epoch(&self) -> Option<i64> {
        (self.link() == Link::Online).then_some(self.epoch)
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// The server's time in Unix milliseconds, as of the last `Welcome`. Use it
    /// for what the server dates, such as the end of a typing notice.
    pub fn server_time(&self, now: u64) -> Option<i64> {
        self.ahead.map(|ahead| now as i64 + ahead)
    }

    fn become_link(&mut self, link: Link, out: &mut Effects) {
        if self.link != link {
            self.link = link;
            out.push(Effect::Tell(News::Link(link)));
        }
    }

    /// For a page. Checks the session first, so that the sign-in page causes no
    /// refused socket.
    pub fn start(&mut self) -> Effects {
        vec![self.ask_session()]
    }

    fn ask_session(&mut self) -> Effect {
        self.probe += 1;
        Effect::Probe(self.probe)
    }

    /// Another session counts from here on, so what is still asked about the
    /// last one says nothing.
    fn change_session(&mut self) {
        self.session += 1;
        self.probe += 1;
    }

    /// Remember this with every request that carries the session, for
    /// [`Connection::expired`].
    pub fn session(&self) -> u64 {
        self.session
    }

    /// A request found that the session is over. `session` is the one that it
    /// was sent with, so that a late answer can't end a newer session.
    pub fn expired(&mut self, session: u64) -> Effects {
        if session == self.session && self.link != Link::Suspended {
            self.sign_out()
        } else {
            vec![]
        }
    }

    fn open(&mut self, now: u64) -> Effects {
        let mut out = vec![];
        // Whatever the last socket still owed never comes.
        self.relayed.clear();
        self.unsend();
        self.retry = None;
        self.heard = now;
        self.asked = Some(now);
        self.become_link(Link::Connecting, &mut out);
        out.push(Effect::Open);
        self.schedule(now, &mut out);
        out
    }

    /// How many operations have no answer yet on this socket.
    fn on_the_way(&self) -> usize {
        let own = self.pending.iter().filter(|p| p.sent.is_some());
        own.count() + self.relayed.len()
    }

    fn unsend(&mut self) {
        for p in &mut self.pending {
            p.sent = None;
        }
    }

    /// Whether the socket can't be alive any more.
    fn dead(&self, now: u64) -> bool {
        self.asked.is_some_and(|at| now >= at + ANSWER) || now >= self.heard + GONE
    }

    /// The network came back, the device woke up or a window was shown again:
    /// don't wait.
    pub fn nudge(&mut self, now: u64) -> Effects {
        match self.link {
            Link::Online | Link::Connecting if self.dead(now) => {
                let mut out = vec![Effect::Close];
                out.extend(self.closed(now));
                out.extend(self.open(now));
                out
            }
            Link::Offline if self.retry.is_some() => self.open(now),
            Link::Online if self.asked.is_none() => {
                let mut out = vec![];
                self.ask(now, &mut out);
                self.schedule(now, &mut out);
                out
            }
            _ => vec![],
        }
    }

    /// The browser says that the network is gone. Its sockets may not.
    pub fn offline(&mut self, now: u64) -> Effects {
        if !matches!(self.link, Link::Online | Link::Connecting) {
            return vec![];
        }
        let mut out = vec![Effect::Close];
        out.extend(self.closed(now));
        out
    }

    /// Whose connection this is, if the app knows it before the server says so,
    /// such as from what it stored.
    pub fn belongs_to(&mut self, user: Id) {
        self.user = Some(user);
    }

    /// There is a session: its cookie was just set, or a native client has its
    /// token. After [`News::OtherAccount`] this goes on with that account.
    pub fn signed_in(&mut self, now: u64) -> Effects {
        if self.link == Link::Suspended {
            self.user = None;
        }
        self.change_session();
        self.failures = 0;
        self.open(now)
    }

    /// The answer to the [`Effect::Probe`] with this number. `None` when nothing
    /// answered. One that comes too late changes nothing.
    pub fn probed(&mut self, probe: u64, signed_in: Option<bool>, now: u64) -> Effects {
        if probe != self.probe {
            return vec![];
        }
        match (self.link, signed_in) {
            (Link::SignedOut | Link::Suspended, _) => vec![],
            (_, Some(false)) => self.sign_out(),
            (Link::Offline, Some(true)) if self.failures == 0 => self.open(now),
            (Link::Offline, _) => {
                let mut out = vec![];
                if self.retry.is_none() {
                    self.back_off(now, &mut out);
                }
                out
            }
            _ => vec![],
        }
    }

    /// The server answered the socket's request with 401. Any other refusal is
    /// [`Connection::closed`].
    pub fn refused(&mut self) -> Effects {
        if self.link == Link::Connecting {
            self.sign_out()
        } else {
            vec![]
        }
    }

    /// The server knows someone else here. Their session must not carry this
    /// account's work, not even once.
    fn suspend(&mut self, user: Id) -> Effects {
        self.change_session();
        self.relayed.clear();
        self.unsend();
        self.retry = None;
        self.asked = None;
        for stream in self.streams.values_mut() {
            stream.cursor = None;
            stream.after = None;
            stream.repairing = false;
        }
        let mut out = vec![Effect::Close];
        self.become_link(Link::Suspended, &mut out);
        out.push(Effect::Tell(News::OtherAccount { user }));
        out
    }

    /// From here on everything belongs to `user`. What belongs to someone else
    /// stays for them, except subscriptions, which are made anew.
    fn adopt(&mut self, user: &Id, now: u64) {
        self.streams.retain(|_, stream| {
            let own = stream.of.get_or_insert_with(|| user.clone()) == user;
            own && stream.leave.is_none_or(|at| at > now)
        });
        for p in &mut self.pending {
            p.of.get_or_insert_with(|| user.clone());
        }
        self.user = Some(user.clone());
    }

    /// Someone signs out on this device. Call it before the stored data goes and
    /// before the server is asked, whether or not that works: from here on
    /// nothing is sent, tried again or taken in until [`Connection::signed_in`].
    /// Everything that waits, also for other accounts, fails now.
    pub fn sign_out(&mut self) -> Effects {
        // Another account may sign in next. Nothing of this one goes with it.
        self.change_session();
        self.user = None;
        self.streams.clear();
        self.relayed.clear();
        self.retry = None;
        self.asked = None;
        let mut out = vec![Effect::Close];
        for gone in self.pending.drain(..) {
            out.push(Effect::Tell(News::Failed {
                op: gone.call.op,
                error: failure(Code::SignInRequired, "Sign in again to continue."),
            }));
        }
        self.become_link(Link::SignedOut, &mut out);
        out
    }

    /// The socket closed or never opened.
    pub fn closed(&mut self, now: u64) -> Effects {
        let mut out = vec![];
        let refused = match self.link {
            Link::Online => {
                if now.saturating_sub(self.welcomed) >= STABLE {
                    self.failures = 0;
                }
                false
            }
            Link::Connecting => true,
            Link::Offline | Link::SignedOut | Link::Suspended => return out,
        };
        self.asked = None;
        self.relayed.clear();
        self.unsend();
        self.become_link(Link::Offline, &mut out);
        self.back_off(now, &mut out);
        if refused && self.page {
            out.push(self.ask_session());
        }
        out
    }

    fn back_off(&mut self, now: u64, out: &mut Effects) {
        self.retry = Some(now + pause(self.failures, self.random));
        self.failures += 1;
        self.schedule(now, out);
    }

    fn schedule(&self, now: u64, out: &mut Effects) {
        let next = match self.link {
            Link::SignedOut | Link::Suspended => None,
            Link::Offline => self.retry,
            Link::Connecting => self.asked.map(|at| at + ANSWER),
            Link::Online => {
                let silence = self.asked.map_or(self.heard + QUIET, |at| at + ANSWER);
                // Without room, the next answer makes some.
                let room = self.on_the_way() < WINDOW;
                self.pending
                    .iter()
                    .filter(|p| p.of == self.user && (room || p.sent.is_some()))
                    .filter_map(Pending::due)
                    .chain(self.relayed.iter().map(|(_, sent)| sent + PATIENCE))
                    .chain(
                        self.streams
                            .values()
                            .flat_map(|s| [s.after, s.leave])
                            .flatten(),
                    )
                    .chain([silence, self.welcomed + REFRESH])
                    .min()
            }
        };
        if let Some(at) = next {
            out.push(Effect::Wake(at.saturating_sub(now)));
        }
    }

    pub fn tick(&mut self, now: u64) -> Effects {
        let mut out = vec![];
        match self.link {
            Link::SignedOut | Link::Suspended => return out,
            Link::Offline => {
                if self.retry.is_some_and(|at| now >= at) {
                    return self.open(now);
                }
            }
            Link::Connecting | Link::Online => {
                if self.dead(now) {
                    out.push(Effect::Close);
                    out.extend(self.closed(now));
                    return out;
                }
                if self.link == Link::Online {
                    if now >= self.welcomed + REFRESH {
                        out.push(Effect::Close);
                        out.extend(self.closed(now));
                        out.extend(self.open(now));
                        return out;
                    }
                    if self.asked.is_none() && now >= self.heard + QUIET {
                        self.ask(now, &mut out);
                    }
                    self.streams.retain(|name, stream| {
                        let keep = stream.leave.is_none_or(|at| at > now);
                        if !keep && !stream.resting {
                            out.push(unsubscribe(name));
                        }
                        keep
                    });
                    for (name, stream) in &mut self.streams {
                        if stream.after.is_some_and(|at| now >= at) {
                            stream.after = None;
                            stream.firm = false;
                            if !stream.resting {
                                out.push(subscribe(name, stream.cursor));
                            }
                        }
                    }
                    // Whoever keeps the operation sends it again.
                    self.relayed.retain(|(_, sent)| now < sent + PATIENCE);
                    self.send_due(now, &mut out);
                }
            }
        }
        self.schedule(now, &mut out);
        out
    }

    fn ask(&mut self, now: u64, out: &mut Effects) {
        out.push(Effect::Send(Client::Ping));
        self.asked = Some(now);
    }

    /// Follows a stream from the last event that the caller holds. Without one,
    /// it asks for a new snapshot, also when the stream is already open, for a
    /// view that joins later. Whoever follows the same stream hears everything
    /// that is sent again, so skip events that you have.
    pub fn subscribe(&mut self, stream: &str, from: Option<i64>) -> (Reader, Effects) {
        self.last_reader += 1;
        let reader = Reader {
            stream: stream.into(),
            id: self.last_reader,
        };
        if self.link == Link::SignedOut {
            return (reader, vec![]);
        }
        // Another account's views have nothing to do with this one's.
        if self.streams.get(stream).is_some_and(|s| s.of != self.user) {
            self.streams.remove(stream);
        }
        let open = self.streams.contains_key(stream);
        let held = self.streams.entry(stream.into()).or_default();
        held.of.clone_from(&self.user);
        held.readers.push(reader.id);
        held.leave = None;
        let rested = mem::take(&mut held.resting);
        let covered = |from: i64| held.cursor.is_none_or(|at| at <= from);
        if open && from.is_some_and(covered) {
            if !rested {
                // Everything after it is on its way already, or was here before.
                let ready = held.caught_up && self.link == Link::Online;
                let stream = stream.to_owned();
                let ready = ready.then_some(Effect::Tell(News::Ready { stream }));
                return (reader, ready.into_iter().collect());
            }
        } else {
            held.cursor = from;
        }
        held.caught_up = false;
        let mut out = vec![];
        // Otherwise it is asked for with everyone else's.
        if !held.has_to_wait() {
            held.after = None;
            if self.link == Link::Online {
                out.push(subscribe(stream, held.cursor));
            }
        }
        (reader, out)
    }

    /// A view is done with its stream. Without another reader, the stream goes
    /// too, after a while.
    pub fn unsubscribe(&mut self, reader: Reader, now: u64) -> Effects {
        let mut out = vec![];
        let Some(held) = self.streams.get_mut(&reader.stream) else {
            return out;
        };
        if held.loses(&reader) {
            held.leave = Some(now + GRACE);
            if self.link == Link::Online {
                self.schedule(now, &mut out);
            }
        }
        out
    }

    /// The same at once, for whoever needs the room: the server allows only so many streams on one
    /// connection, and counts each until it hears that it is over.
    pub fn end(&mut self, reader: Reader) -> Effects {
        let Some(held) = self.streams.get_mut(&reader.stream) else {
            return vec![];
        };
        if !held.loses(&reader) {
            return vec![];
        }
        let is_open = self.link == Link::Online && !held.resting;
        self.streams.remove(&reader.stream);
        let over = is_open.then(|| unsubscribe(&reader.stream));
        over.into_iter().collect()
    }

    /// No window is shown any more. The streams in `keep` go on, such as the
    /// account's own. The others rest, and their readers stay. A stream that is
    /// subscribed to meanwhile doesn't rest.
    pub fn background(&mut self, keep: &[&str]) -> Effects {
        let mut out = vec![];
        let online = self.link == Link::Online;
        self.streams.retain(|name, stream| {
            if keep.contains(&name.as_str()) {
                return true;
            }
            if online && !stream.resting {
                out.push(unsubscribe(name));
            }
            stream.resting = true;
            if !stream.has_to_wait() {
                stream.after = None;
            }
            stream.leave.is_none()
        });
        out
    }

    /// A window is shown again. Every stream goes on from its last event.
    pub fn foreground(&mut self, now: u64) -> Effects {
        let mut out = self.nudge(now);
        for (name, stream) in &mut self.streams {
            let rested = mem::take(&mut stream.resting);
            if rested && self.link == Link::Online && !stream.has_to_wait() {
                out.push(subscribe(name, stream.cursor));
            }
        }
        out
    }

    /// Whether someone is at this device: it was touched in the last five
    /// minutes, and a window is shown. Call it whenever you know, because only
    /// a change is sent. It decides about presence and about whether the
    /// person's phone rings.
    pub fn activity(&mut self, active: bool) -> Effects {
        if self.away != active {
            return vec![];
        }
        self.away = !active;
        if self.link == Link::Online {
            vec![Effect::Send(Client::Activity { active })]
        } else {
            vec![]
        }
    }

    /// Typing and the like. Dropped while offline, because it would be stale.
    pub fn signal(&mut self, stream: &str, kind: &str, data: Value) -> Effects {
        if self.link != Link::Online || !self.streams.contains_key(stream) {
            return vec![];
        }
        vec![Effect::Send(Client::Signal {
            stream: stream.into(),
            kind: kind.into(),
            data,
        })]
    }

    /// Sends an operation that is kept elsewhere, such as in the outbox, just
    /// as it is and once. Without any effect it wasn't sent: the connection isn't
    /// online, or [`WINDOW`] operations have no answer yet. Try again after the
    /// next answer. The answer is told as
    /// `Done` or `Failed`, whatever the reason. If the connection ends first,
    /// nothing is told, and whoever keeps the operation sends it again.
    pub fn transmit(&mut self, call: Call, now: u64) -> Effects {
        self.relay(call.op.clone(), Client::Command(call), now)
    }

    /// Asks what became of an operation, under the same rules as
    /// [`Connection::transmit`]. The answer can also be `Absent`.
    pub fn check(&mut self, call: Call, now: u64) -> Effects {
        self.relay(call.op.clone(), Client::Check(call), now)
    }

    fn relay(&mut self, op: Id, frame: Client, now: u64) -> Effects {
        if self.link != Link::Online || self.on_the_way() >= WINDOW {
            return vec![];
        }
        self.relayed.push((op, now));
        self.asked.get_or_insert(now);
        let mut out = vec![Effect::Send(frame)];
        self.schedule(now, &mut out);
        out
    }

    /// Whether this answers something that [`Connection::relay`] sent.
    fn relayed(&mut self, op: &Id) -> bool {
        let found = self.relayed.iter().position(|(own, _)| own == op);
        found.map(|at| self.relayed.remove(at)).is_some()
    }

    /// Sends an operation, now or once online, until it has an answer. It
    /// lives as long as this connection. What must survive a restart goes
    /// through the outbox first, and then to [`Connection::transmit`]. It fails at
    /// once if it is larger than a frame may be, or if too much waits already:
    /// see [`MAX_WAITING`] and [`MAX_WAITING_BYTES`].
    pub fn command(&mut self, op: Id, name: &str, args: Value, now: u64) -> Effects {
        self.queue(op, name, args, MAX_CLIENT_FRAME, now)
    }

    /// The same for a command that carries a whole document, such as a long note. The
    /// server takes a larger frame for those: see [`aulora_api::Command::LARGE`].
    pub fn large_command(&mut self, op: Id, name: &str, args: Value, now: u64) -> Effects {
        self.queue(op, name, args, MAX_LARGE_FRAME, now)
    }

    fn queue(&mut self, op: Id, name: &str, args: Value, limit: usize, now: u64) -> Effects {
        if self.link == Link::SignedOut {
            return vec![Effect::Tell(News::Failed {
                op,
                error: failure(Code::SignInRequired, "Sign in again to continue."),
            })];
        }
        let call = Call {
            op,
            // As long as a real one, for the size.
            epoch: i64::MAX,
            name: name.into(),
            args,
        };
        let frame = Client::Command(call.clone());
        let size = serde_json::to_string(&frame).map_or(usize::MAX, |text| text.len());
        let waiting: usize = self.pending.iter().map(|p| p.size).sum();
        let refused = if size > limit {
            Some(failure(Code::Invalid, "This is too large to send."))
        } else if self.pending.len() >= MAX_WAITING || waiting + size > MAX_WAITING_BYTES {
            Some(failure(
                Code::Unavailable,
                "Too much is waiting to be sent. Try again once you're connected.",
            ))
        } else {
            None
        };
        if let Some(error) = refused {
            let op = call.op;
            return vec![Effect::Tell(News::Failed { op, error })];
        }
        self.pending.push(Pending {
            of: self.user.clone(),
            call,
            size,
            first: None,
            tries: 0,
            after: Some(now),
            sent: None,
        });
        let mut out = vec![];
        if self.link == Link::Online {
            self.send_due(now, &mut out);
            self.schedule(now, &mut out);
        }
        out
    }

    /// On a new connection, whatever had no answer goes again under its own ID. What waits for
    /// its time goes on waiting. The connection may have ended because of such a command, so
    /// this isn't done for ever.
    fn send_again(&mut self, now: u64, out: &mut Effects) {
        let user = &self.user;
        self.pending.retain_mut(|p| {
            if p.after.is_some() {
                return true;
            }
            let own = p.of == *user;
            if own && p.tries >= TRIES {
                out.push(unanswered(&p.call.op));
                return false;
            }
            p.tries += u32::from(own);
            p.after = Some(now);
            true
        });
    }

    fn send_due(&mut self, now: u64, out: &mut Effects) {
        let mut on_the_way = self.on_the_way();
        let (epoch, user) = (self.epoch, &self.user);
        let before = out.len();
        self.pending.retain_mut(|p| {
            if p.of != *user || p.due().is_none_or(|at| at > now) {
                return true;
            }
            if p.sent.is_none() {
                if on_the_way >= WINDOW {
                    return true;
                }
                on_the_way += 1;
            }
            if p.after.is_none() {
                // Its answer is overdue. Sending it again is safe.
                if p.tries >= TRIES {
                    out.push(unanswered(&p.call.op));
                    return false;
                }
                p.tries += 1;
            }
            if p.first.is_some_and(|first| epoch - first >= EPOCH_MS) {
                // The receipt may be gone, so sending it could repeat it.
                out.push(Effect::Tell(News::Failed {
                    op: p.call.op.clone(),
                    error: failure(
                        Code::Expired,
                        "This is too old to send again. Check whether it went through.",
                    ),
                }));
                return false;
            }
            p.first.get_or_insert(epoch);
            p.after = None;
            p.sent = Some(now);
            p.call.epoch = epoch;
            out.push(Effect::Send(Client::Command(p.call.clone())));
            true
        });
        let sent = out[before..].iter().any(|e| matches!(e, Effect::Send(_)));
        if sent && self.asked.is_none() {
            self.asked = Some(now);
        }
    }

    fn settle(&mut self, op: &Id) -> bool {
        let before = self.pending.len();
        self.pending.retain(|p| p.call.op != *op);
        before != self.pending.len()
    }

    pub fn received(&mut self, frame: Server, now: u64) -> Effects {
        if !matches!(self.link, Link::Connecting | Link::Online) {
            return vec![];
        }
        let mut out = vec![];
        self.heard = now;
        if self.link == Link::Online {
            self.asked = None;
        }
        match frame {
            Server::Welcome { user, .. } if self.user.as_ref().is_some_and(|own| *own != user) => {
                return self.suspend(user);
            }
            Server::Welcome { epoch, user, .. } => {
                // Better proof of the session than any probe on its way.
                self.probe += 1;
                self.adopt(&user, now);
                self.epoch = epoch;
                self.ahead = Some(epoch - now as i64);
                self.welcomed = now;
                self.asked = None;
                self.become_link(Link::Online, &mut out);
                out.push(Effect::Tell(News::Welcome { epoch, user }));
                // The server takes a new connection for an active one.
                if self.away {
                    out.push(Effect::Send(Client::Activity { active: false }));
                }
                for (name, stream) in &mut self.streams {
                    // A new connection is no reason to ask sooner than the
                    // server said.
                    if stream.has_to_wait() && stream.after > Some(now) {
                        continue;
                    }
                    stream.after = None;
                    stream.firm = false;
                    stream.repairing = false;
                    stream.caught_up = false;
                    if !stream.resting {
                        out.push(subscribe(name, stream.cursor));
                    }
                }
                self.send_again(now, &mut out);
            }
            Server::Snapshot { stream, head, data } => {
                if let Some(held) = self.streams.get_mut(&stream) {
                    held.cursor = Some(head);
                    held.repairing = false;
                    out.push(Effect::Tell(News::Snapshot { stream, head, data }));
                }
            }
            Server::Event {
                stream,
                seq,
                kind,
                data,
            } => {
                if let Some(held) = self.streams.get_mut(&stream) {
                    match held.cursor {
                        Some(at) if seq <= at => {}
                        Some(at) if seq == at + 1 => {
                            held.cursor = Some(seq);
                            held.repairing = false;
                            out.push(Effect::Tell(News::Event {
                                stream,
                                seq,
                                kind,
                                data,
                            }));
                        }
                        // Its snapshot is on the way and includes this.
                        None => {}
                        // What follows a gap was sent before the server read the
                        // question. All of it comes again.
                        _ if held.resting || held.repairing => {}
                        // Something is missing. Ask again from what is held.
                        at => {
                            held.repairing = true;
                            held.caught_up = false;
                            out.push(subscribe(&stream, at));
                        }
                    }
                }
            }
            Server::Ready { stream, cursor } => {
                // Not while something is missing. The answer to the question
                // about it ends with a `Ready` of its own.
                if let Some(held) = self.streams.get_mut(&stream)
                    && held.cursor.is_some_and(|at| at >= cursor)
                {
                    held.tries = 0;
                    held.repairing = false;
                    held.caught_up = true;
                    out.push(Effect::Tell(News::Ready { stream }));
                }
            }
            Server::Signal { stream, kind, data } => {
                if self.streams.contains_key(&stream) {
                    out.push(Effect::Tell(News::Signal { stream, kind, data }));
                }
            }
            Server::Closed { stream, error } => {
                if matches!(error.code, Code::Denied | Code::NotFound) {
                    if self.streams.remove(&stream).is_some() {
                        out.push(Effect::Tell(News::Closed { stream, error }));
                    }
                } else if let Some(held) = self.streams.get_mut(&stream) {
                    // The server asks for at least this long.
                    let least = error.retry_after_ms;
                    if !held.resting || least.is_some() {
                        let own = pause(held.tries, self.random);
                        held.after = Some(now + own.max(least.unwrap_or(0)));
                        held.firm = least.is_some();
                        held.tries += 1;
                    }
                    out.push(Effect::Tell(News::Delayed { stream, error }));
                }
            }
            Server::Done { op, output } => {
                if self.relayed(&op) || self.settle(&op) {
                    out.push(Effect::Tell(News::Done { op, output }));
                }
            }
            Server::Failed { op, error } => self.failed(op, error, now, &mut out),
            // Hearing it was the point.
            Server::Pong => {}
            Server::Absent { op } => {
                if self.relayed(&op) {
                    out.push(Effect::Tell(News::Absent { op }));
                }
            }
            Server::Invalid => {
                // It names nothing. It can be about the oldest operation, about a
                // newer one, because some answers wait for seconds, or about a
                // frame that has no answer. If the oldest gets no other answer,
                // sending it again is no use.
                let waiting = self.pending.iter_mut().filter(|p| p.sent.is_some());
                if let Some(oldest) = waiting.min_by_key(|p| p.sent) {
                    oldest.tries = TRIES;
                }
            }
            Server::SignInRequired { .. } => return self.sign_out(),
        }
        // An answer makes room for the next operation.
        if self.link == Link::Online {
            self.send_due(now, &mut out);
        }
        self.schedule(now, &mut out);
        out
    }

    fn failed(&mut self, op: Id, error: Failure, now: u64, out: &mut Effects) {
        if self.relayed(&op) {
            out.push(Effect::Tell(News::Failed { op, error }));
            return;
        }
        let again = matches!(error.code, Code::Unavailable | Code::RateLimited);
        if let Some(p) = self.pending.iter_mut().find(|p| p.call.op == op)
            && again
            && p.tries < TRIES
        {
            let own = FIRST_DELAY << p.tries;
            p.tries += 1;
            p.sent = None;
            p.after = Some(now + error.retry_after_ms.unwrap_or(own));
            return;
        }
        if self.settle(&op) {
            out.push(Effect::Tell(News::Failed { op, error }));
        }
    }
}

/// How long to wait after this many failures. Half of it is random, so that
/// clients don't return together.
fn pause(failures: u32, random: fn() -> f64) -> u64 {
    let ceiling = (FIRST_DELAY << failures.min(10)).min(LONGEST_DELAY);
    ceiling / 2 + (ceiling as f64 / 2. * random()) as u64
}

fn subscribe(stream: &str, cursor: Option<i64>) -> Effect {
    Effect::Send(Client::Subscribe {
        stream: stream.into(),
        cursor,
    })
}

fn unsubscribe(stream: &str) -> Effect {
    Effect::Send(Client::Unsubscribe {
        stream: stream.into(),
    })
}

/// The server got it often enough and never said anything about it.
fn unanswered(op: &Id) -> Effect {
    Effect::Tell(News::Failed {
        op: op.clone(),
        error: failure(
            Code::Unavailable,
            "The server didn't answer. Check whether it went through.",
        ),
    })
}

fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn welcome(epoch: i64) -> Server {
        welcome_as("eli", epoch)
    }
    fn welcome_as(user: &str, epoch: i64) -> Server {
        Server::Welcome {
            epoch,
            user: id(user),
            session: id("s"),
        }
    }
    fn sent(effects: &[Effect]) -> Vec<Client> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send(frame) => Some(frame.clone()),
                _ => None,
            })
            .collect()
    }
    /// The operations that are sent, by ID. Unlike a count, a ping can't pass
    /// for one of them.
    fn commands(effects: &[Effect]) -> Vec<String> {
        let command = |frame: Client| match frame {
            Client::Command(call) => Some(call.op.to_string()),
            _ => None,
        };
        sent(effects).into_iter().filter_map(command).collect()
    }
    fn told(effects: &[Effect]) -> Vec<News> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Tell(news) => Some(news.clone()),
                _ => None,
            })
            .collect()
    }
    fn wake(effects: &[Effect]) -> u64 {
        effects
            .iter()
            .rev()
            .find_map(|e| match e {
                Effect::Wake(ms) => Some(*ms),
                _ => None,
            })
            .expect("a timer")
    }
    fn event(seq: i64) -> Server {
        Server::Event {
            stream: "chat:a".into(),
            seq,
            kind: "posted".into(),
            data: Some(json!({"id": seq})),
        }
    }
    fn snapshot(head: i64) -> Server {
        Server::Snapshot {
            stream: "chat:a".into(),
            head,
            data: json!([]),
        }
    }
    fn follow(c: &mut Connection, from: Option<i64>) -> Effects {
        c.subscribe("chat:a", from).1
    }
    fn asks(cursor: Option<i64>) -> Client {
        Client::Subscribe {
            stream: "chat:a".into(),
            cursor,
        }
    }
    fn leaves() -> Client {
        Client::Unsubscribe {
            stream: "chat:a".into(),
        }
    }
    /// Online at time 0 under epoch 1000.
    fn online() -> Connection {
        let mut c = Connection::new(|| 1.);
        assert_eq!(c.start(), [Effect::Probe(1)]);
        assert!(c.probed(1, Some(true), 0).contains(&Effect::Open));
        c.received(welcome(1000), 0);
        assert_eq!(c.link(), Link::Online);
        c
    }

    #[test]
    fn a_missing_session_opens_no_socket() {
        let mut c = Connection::new(|| 0.);
        c.start();
        let out = c.probed(1, Some(false), 0);
        assert!(!out.contains(&Effect::Open));
        assert_eq!(c.link(), Link::SignedOut);
        assert!(c.tick(1_000_000).is_empty() && c.nudge(1_000_000).is_empty());
        assert!(c.signed_in(5).contains(&Effect::Open));
    }

    #[test]
    fn a_late_answer_about_a_session_cant_end_a_newer_one() {
        let probe = |out: &[Effect]| {
            let found = out.iter().find_map(|e| match e {
                Effect::Probe(number) => Some(*number),
                _ => None,
            });
            found.expect("a probe")
        };
        // Asked while nobody was signed in, and answered after a sign-in.
        let mut c = Connection::new(|| 0.);
        let first = probe(&c.start());
        c.signed_in(1);
        assert!(c.probed(first, Some(false), 2).is_empty());
        // The refused socket is asked about. Then another one works.
        let second = probe(&c.closed(3));
        c.tick(1000);
        c.received(welcome(1), 1001);
        assert!(c.probed(second, Some(false), 1002).is_empty());
        assert_eq!(c.link(), Link::Online);

        // The same for any other request.
        let session = c.session();
        c.sign_out();
        c.signed_in(1003);
        assert!(c.expired(session).is_empty());
        assert_eq!(c.link(), Link::Connecting);
        c.expired(c.session());
        assert_eq!(c.link(), Link::SignedOut);
    }

    #[test]
    fn resumes_each_stream_from_its_last_event() {
        let mut c = online();
        assert_eq!(sent(&follow(&mut c, None)).len(), 1);
        c.received(snapshot(4), 1);
        c.received(event(5), 2);
        c.closed(3);
        c.nudge(4);
        let resumed = Client::Subscribe {
            stream: "chat:a".into(),
            cursor: Some(5),
        };
        assert_eq!(sent(&c.received(welcome(2000), 5)), [resumed]);
    }

    #[test]
    fn repeats_are_dropped_and_gaps_are_asked_for() {
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 1);
        assert!(told(&c.received(event(4), 2)).is_empty());
        assert_eq!(told(&c.received(event(5), 2)).len(), 1);
        let out = c.received(event(7), 3);
        assert!(told(&out).is_empty());
        let again = Client::Subscribe {
            stream: "chat:a".into(),
            cursor: Some(5),
        };
        assert_eq!(sent(&out), [again]);
        assert_eq!(told(&c.received(event(6), 4)).len(), 1);
    }

    /// It would otherwise wait for something that has happened already.
    #[test]
    fn a_reader_that_comes_back_hears_that_everything_is_here() {
        let caught_up = News::Ready {
            stream: "chat:a".into(),
        };
        let ready = Server::Ready {
            stream: "chat:a".into(),
            cursor: 4,
        };
        let mut c = online();
        let (first, _) = c.subscribe("chat:a", None);
        c.received(snapshot(4), 1);
        // The server is about to say so.
        let (second, out) = c.subscribe("chat:a", Some(4));
        assert!(out.is_empty());
        c.received(ready, 2);
        c.unsubscribe(first, 3);
        c.unsubscribe(second, 3);
        let (_, out) = c.subscribe("chat:a", Some(4));
        assert!(sent(&out).is_empty());
        assert_eq!(told(&out), [caught_up]);
        // Not while there is no connection.
        c.closed(5);
        assert!(told(&c.subscribe("chat:a", Some(4)).1).is_empty());
    }

    #[test]
    fn a_stream_that_makes_room_ends_at_once() {
        let mut c = online();
        let (first, _) = c.subscribe("chat:a", None);
        let (second, _) = c.subscribe("chat:a", None);
        c.received(snapshot(4), 1);
        // Someone else still reads it.
        assert!(c.end(first).is_empty());
        assert_eq!(told(&c.received(event(5), 2)).len(), 1);
        assert_eq!(sent(&c.end(second)), [leaves()]);
        // This was on its way.
        assert!(told(&c.received(event(6), 3)).is_empty());
        // Whoever follows it again goes on from what they have.
        assert_eq!(sent(&follow(&mut c, Some(5))), [asks(Some(5))]);
    }

    #[test]
    fn a_gap_is_asked_about_once_and_not_called_caught_up() {
        let ready = |cursor| Server::Ready {
            stream: "chat:a".into(),
            cursor,
        };
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 1);
        assert_eq!(sent(&c.received(event(6), 2)), [asks(Some(4))]);
        // The rest of the burst, and its end.
        for seq in 7..20 {
            assert!(
                c.received(event(seq), 3)
                    .iter()
                    .all(|e| matches!(e, Effect::Wake(_)))
            );
        }
        assert!(told(&c.received(ready(19), 4)).is_empty());
        // The answer brings everything, in order.
        for seq in 5..20 {
            assert_eq!(told(&c.received(event(seq), 5)).len(), 1, "{seq}");
        }
        let caught_up = News::Ready {
            stream: "chat:a".into(),
        };
        assert_eq!(told(&c.received(ready(19), 6)), [caught_up]);
        // A later gap is a question of its own.
        assert_eq!(sent(&c.received(event(21), 7)), [asks(Some(19))]);

        // Nor is a view caught up before its own snapshot is there.
        follow(&mut c, None);
        assert!(told(&c.received(ready(19), 8)).is_empty());
    }

    #[test]
    fn a_second_view_gets_a_snapshot_of_its_own() {
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 1);
        let fresh = Client::Subscribe {
            stream: "chat:a".into(),
            cursor: None,
        };
        assert_eq!(sent(&follow(&mut c, None)), [fresh]);
        // Sent before the server read the new request.
        assert!(told(&c.received(event(5), 2)).is_empty());
        assert_eq!(told(&c.received(snapshot(5), 3)).len(), 1);
        assert_eq!(told(&c.received(event(6), 4)).len(), 1);
    }

    #[test]
    fn a_closed_stream_is_not_resumed() {
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 1);
        let closed = Server::Closed {
            stream: "chat:a".into(),
            error: failure(Code::NotFound, "gone"),
        };
        assert_eq!(told(&c.received(closed, 2)).len(), 1);
        assert!(told(&c.received(event(5), 3)).is_empty());
        c.closed(4);
        c.nudge(5);
        assert!(sent(&c.received(welcome(2), 6)).is_empty());
    }

    #[test]
    fn a_stream_that_the_server_cant_serve_for_now_is_asked_for_again() {
        let closed = |code, retry_after_ms| Server::Closed {
            stream: "chat:a".into(),
            error: Failure {
                retry_after_ms,
                ..failure(code, "")
            },
        };
        let again = Client::Subscribe {
            stream: "chat:a".into(),
            cursor: Some(4),
        };
        let ready = Server::Ready {
            stream: "chat:a".into(),
            cursor: 4,
        };
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 0);
        // It is said for what it is, and not as the end of access.
        let out = c.received(closed(Code::Unavailable, None), 0);
        assert!(matches!(told(&out)[..], [News::Delayed { .. }]));
        assert_eq!(wake(&out), FIRST_DELAY);
        assert!(sent(&c.tick(FIRST_DELAY - 1)).is_empty());
        assert_eq!(sent(&c.tick(FIRST_DELAY)), std::slice::from_ref(&again));
        assert!(sent(&c.tick(FIRST_DELAY)).is_empty());
        // The pauses grow, are never shorter than the server asks for, and
        // start over once it works.
        let out = c.received(closed(Code::Unavailable, None), 1000);
        assert_eq!(wake(&out), 2 * FIRST_DELAY);
        let out = c.received(closed(Code::RateLimited, Some(9000)), 1000);
        assert_eq!(wake(&out), 9000);
        c.received(ready, 1000);
        let out = c.received(closed(Code::Unavailable, None), 1000);
        assert_eq!(wake(&out), FIRST_DELAY);
        // A new connection asks at once, and only once.
        c.closed(1001);
        c.nudge(1002);
        assert_eq!(sent(&c.received(welcome(2000), 1003)), [again]);
        assert!(sent(&c.tick(3000)).is_empty());
        // A refusal is still the end.
        let out = c.received(closed(Code::Denied, None), 3000);
        assert!(matches!(told(&out)[..], [News::Closed { .. }]));
        assert!(sent(&c.tick(20_000)).is_empty());
    }

    #[test]
    fn only_two_reasons_end_a_stream() {
        for code in [
            Code::Invalid,
            Code::SignInRequired,
            Code::Denied,
            Code::ConfirmRequired,
            Code::NotFound,
            Code::Conflict,
            Code::Expired,
            Code::RateLimited,
            Code::Unavailable,
        ] {
            let mut c = online();
            follow(&mut c, None);
            c.received(snapshot(4), 0);
            let error = failure(code, "why");
            let stream = "chat:a".to_owned();
            let closed = Server::Closed {
                stream: stream.clone(),
                error: error.clone(),
            };
            let out = c.received(closed, 0);
            let over = matches!(code, Code::Denied | Code::NotFound);
            let news = if over {
                News::Closed { stream, error }
            } else {
                News::Delayed { stream, error }
            };
            assert_eq!(told(&out), [news]);
            let again = sent(&c.tick(FIRST_DELAY));
            assert_eq!(again.is_empty(), over, "{code:?}");
            // The view that is open still counts, and hears the rest.
            assert_eq!(told(&c.received(event(5), 600)).len(), usize::from(!over));
        }
    }

    #[test]
    fn an_unanswered_operation_keeps_its_id_and_takes_the_new_epoch() {
        let mut c = online();
        let first = sent(&c.command(id("op-1"), "chat.send", json!({"body": "hi"}), 1));
        let [Client::Command(first)] = &first[..] else {
            panic!("{first:?}")
        };
        c.closed(2);
        c.nudge(3);
        let again = sent(&c.received(welcome(5000), 4));
        let [Client::Command(again)] = &again[..] else {
            panic!("{again:?}")
        };
        assert_eq!((first.epoch, again.epoch), (1000, 5000));
        assert_eq!((&first.op, &first.args), (&again.op, &again.args));
        let done = Server::Done {
            op: id("op-1"),
            output: json!(1),
        };
        assert_eq!(told(&c.received(done.clone(), 5)).len(), 1);
        assert!(told(&c.received(done, 6)).is_empty());
    }

    #[test]
    fn an_operation_older_than_its_receipt_is_never_sent_again() {
        let mut c = online();
        c.command(id("op-1"), "chat.send", json!({}), 1);
        c.closed(2);
        c.nudge(3);
        let out = c.received(welcome(1000 + EPOCH_MS), 4);
        assert!(sent(&out).is_empty());
        let failed = told(&out).into_iter().find_map(|n| match n {
            News::Failed { error, .. } => Some(error.code),
            _ => None,
        });
        assert_eq!(failed, Some(Code::Expired));
    }

    #[test]
    fn a_stored_operation_goes_out_as_it_is_and_only_once() {
        let call = |op: &str| Call {
            op: id(op),
            epoch: 7,
            name: "chat.send".into(),
            args: json!({"body": "hi"}),
        };
        let done = |op: &str| Server::Done {
            op: id(op),
            output: json!(9),
        };
        let mut c = Connection::new(|| 0.);
        c.start();
        assert!(c.transmit(call("op-1"), 0).is_empty());
        let mut c = online();
        let out = c.transmit(call("op-1"), 0);
        assert_eq!(sent(&out), [Client::Command(call("op-1"))]);
        // A dead socket is noticed as for every other operation.
        assert_eq!(wake(&out), ANSWER);
        // Whoever keeps it decides about another try.
        let busy = Server::Failed {
            op: id("op-1"),
            error: failure(Code::Unavailable, ""),
        };
        assert!(matches!(
            told(&c.received(busy, 1))[..],
            [News::Failed { .. }]
        ));
        assert!(commands(&c.tick(5000)).is_empty());

        assert_eq!(
            sent(&c.check(call("op-1"), 5000)),
            [Client::Check(call("op-1"))]
        );
        c.transmit(call("op-1"), 5000);
        // Each of the two has an answer of its own, and there is no third.
        let absent = Server::Absent { op: id("op-1") };
        let news = News::Absent { op: id("op-1") };
        assert_eq!(told(&c.received(absent.clone(), 5001)), [news]);
        assert_eq!(told(&c.received(done("op-1"), 5002)).len(), 1);
        assert!(told(&c.received(done("op-1"), 5003)).is_empty());
        assert!(told(&c.received(absent, 5003)).is_empty());

        // A new connection neither repeats it nor expects its answer.
        c.transmit(call("op-2"), 6000);
        c.closed(6001);
        c.nudge(6002);
        assert!(commands(&c.received(welcome(2000), 6003)).is_empty());
        assert!(told(&c.received(done("op-2"), 6004)).is_empty());
    }

    #[test]
    fn what_waits_is_limited_and_goes_out_a_few_at_a_time() {
        let done = |op: &str| Server::Done {
            op: id(op),
            output: Value::Null,
        };
        let mut c = online();
        c.closed(1);
        for number in 0..MAX_WAITING {
            let op = id(&format!("op-{number}"));
            assert!(c.command(op, "a.b", json!({}), 1).is_empty());
        }
        let refused = |out: &[Effect]| match &told(out)[..] {
            [News::Failed { error, .. }] => Some(error.code),
            _ => None,
        };
        let more = c.command(id("more"), "a.b", json!({}), 1);
        assert_eq!(refused(&more), Some(Code::Unavailable));

        c.nudge(2);
        let first = commands(&c.received(welcome(2000), 3));
        assert_eq!(first.len(), WINDOW);
        assert_eq!((&first[0][..], &first[7][..]), ("op-0", "op-7"));
        // The outbox shares the room.
        let call = Call {
            op: id("stored"),
            epoch: 7,
            name: "chat.send".into(),
            args: json!({}),
        };
        assert!(c.transmit(call.clone(), 4).is_empty());
        assert_eq!(commands(&c.received(done("op-0"), 5)), ["op-8"]);
        // Everything gets its turn, in order, and the timer never spins.
        for number in 1..MAX_WAITING {
            let out = c.received(done(&format!("op-{number}")), 6);
            assert!(wake(&out) > 0);
            let next = number + WINDOW;
            let expected = (next < MAX_WAITING).then(|| format!("op-{next}"));
            assert_eq!(commands(&out), expected.into_iter().collect::<Vec<_>>());
        }
        assert_eq!(commands(&c.transmit(call, 7)), ["stored"]);

        // By size too.
        let big = json!("x".repeat(MAX_LARGE_FRAME - 1000));
        c.closed(8);
        let fit = (0..10).take_while(|n| {
            c.large_command(id(&format!("big-{n}")), "a.b", big.clone(), 8)
                .is_empty()
        });
        assert_eq!(fit.count(), 4);
        let huge = json!("x".repeat(MAX_CLIENT_FRAME));
        let out = c.command(id("huge"), "a.b", huge, 8);
        assert_eq!(refused(&out), Some(Code::Invalid));
    }

    /// 100,000 characters that take three bytes each, as in Japanese.
    #[test]
    fn a_whole_document_may_be_larger() {
        let refused = |out: &[Effect]| match &told(out)[..] {
            [News::Failed { error, .. }] => Some(error.code),
            _ => None,
        };
        let mut c = online();
        let long = json!({"body": "あ".repeat(100_000)});
        let out = c.command(id("small"), "a.b", long.clone(), 1);
        assert_eq!(refused(&out), Some(Code::Invalid));
        let out = c.large_command(id("large"), "a.b", long, 1);
        assert_eq!(commands(&out), ["large"]);
        let huge = json!("x".repeat(MAX_LARGE_FRAME));
        let out = c.large_command(id("huge"), "a.b", huge, 1);
        assert_eq!(refused(&out), Some(Code::Invalid));
        // Two of the largest that there are wait for a connection beside the first one.
        c.closed(2);
        let long = json!({"body": "🌲".repeat(225_000)});
        for op in ["one", "two"] {
            assert!(c.large_command(id(op), "a.b", long.clone(), 3).is_empty());
        }
        c.nudge(4);
        let out = c.received(welcome(2000), 5);
        assert_eq!(commands(&out), ["large", "one", "two"]);
    }

    #[test]
    fn a_stored_stream_goes_on_from_its_last_event() {
        let from = |cursor| Client::Subscribe {
            stream: "chat:a".into(),
            cursor,
        };
        let mut c = online();
        assert_eq!(sent(&follow(&mut c, Some(4))), [from(Some(4))]);
        assert_eq!(told(&c.received(event(5), 1)).len(), 1);
        assert_eq!(told(&c.received(event(6), 1)).len(), 1);
        // The second one has as much, or less.
        assert!(follow(&mut c, Some(6)).is_empty());
        assert_eq!(sent(&follow(&mut c, Some(5))), [from(Some(5))]);
        assert_eq!(told(&c.received(event(6), 2)).len(), 1);
        // The snapshot that is on its way will do for a later one.
        assert_eq!(sent(&follow(&mut c, None)), [from(None)]);
        assert!(follow(&mut c, Some(2)).is_empty());
        let news = told(&c.received(snapshot(8), 3));
        assert!(matches!(news[..], [News::Snapshot { head: 8, .. }]));
    }

    #[test]
    fn a_stream_stays_open_until_its_last_reader_has_gone() {
        let mut c = online();
        let (first, _) = c.subscribe("chat:a", None);
        let (second, _) = c.subscribe("chat:a", None);
        c.received(snapshot(4), 0);
        assert!(c.unsubscribe(first, 100).is_empty());
        assert_eq!(wake(&c.unsubscribe(second, 200)), GRACE);
        // Someone who comes back in time finds it open.
        let (third, out) = c.subscribe("chat:a", Some(4));
        assert!(out.is_empty());
        assert!(sent(&c.tick(200 + GRACE)).is_empty());
        c.unsubscribe(third, 21_000);
        assert_eq!(told(&c.received(event(5), 40_000)).len(), 1);
        assert!(sent(&c.tick(20_999 + GRACE)).is_empty());
        assert_eq!(sent(&c.tick(21_000 + GRACE)), [leaves()]);
        assert!(told(&c.received(event(6), 41_001)).is_empty());
    }

    #[test]
    fn a_reader_of_a_stream_that_ended_ends_nothing_else() {
        let mut c = online();
        let (old, _) = c.subscribe("chat:a", None);
        let closed = Server::Closed {
            stream: "chat:a".into(),
            error: failure(Code::Denied, ""),
        };
        c.received(closed, 1);
        // Access came back, and a new view opened.
        follow(&mut c, None);
        assert!(c.unsubscribe(old, 2).is_empty());
        assert!(sent(&c.tick(3 + GRACE)).is_empty());
    }

    #[test]
    fn a_stream_that_was_left_offline_is_not_resumed() {
        let mut c = online();
        let (reader, _) = c.subscribe("chat:a", None);
        c.closed(1);
        assert!(c.unsubscribe(reader, 2).is_empty());
        c.nudge(2 + GRACE);
        assert!(sent(&c.received(welcome(2000), 3 + GRACE)).is_empty());
    }

    #[test]
    fn channels_rest_in_the_background_and_go_on_afterwards() {
        let mut c = online();
        let (_account, _) = c.subscribe("user:eli", None);
        follow(&mut c, None);
        c.received(snapshot(4), 0);
        assert_eq!(sent(&c.background(&["user:eli"])), [leaves()]);
        assert!(c.background(&["user:eli"]).is_empty());
        // One that was on its way still counts.
        assert_eq!(told(&c.received(event(5), 1)).len(), 1);
        // Only the account's own stream comes back with the connection.
        c.closed(2);
        c.nudge(3);
        let account = Client::Subscribe {
            stream: "user:eli".into(),
            cursor: None,
        };
        assert_eq!(sent(&c.received(welcome(2000), 4)), [account]);
        assert_eq!(sent(&c.foreground(5)), [Client::Ping, asks(Some(5))]);
        assert!(c.foreground(6).is_empty());
        // A new view needn't wait for the window.
        c.background(&["user:eli"]);
        assert_eq!(sent(&follow(&mut c, Some(9))), [asks(Some(5))]);
    }

    #[test]
    fn a_sign_out_elsewhere_ends_everything_without_a_window() {
        let mut c = online();
        follow(&mut c, None);
        c.background(&[]);
        let out = c.received(Server::SignInRequired { reason: None }, 1);
        assert_eq!(told(&out), [News::Link(Link::SignedOut)]);
        c.signed_in(2);
        c.received(welcome(2000), 3);
        assert!(sent(&c.foreground(4)).iter().all(|f| *f == Client::Ping));
    }

    #[test]
    fn a_device_that_slept_connects_again_at_once() {
        // The system says nothing about the socket, which the server gave up.
        let mut c = online();
        let out = c.nudge(GONE);
        assert_eq!(out[0], Effect::Close);
        assert!(out.contains(&Effect::Open));
        assert_eq!(c.link(), Link::Connecting);
        // The timer can come first.
        let mut c = online();
        assert_eq!(c.tick(GONE)[0], Effect::Close);
        assert!(c.nudge(GONE + 1).contains(&Effect::Open));
        // After a nap, asking is enough.
        let mut c = online();
        assert_eq!(sent(&c.nudge(GONE - 1)), [Client::Ping]);
    }

    #[test]
    fn a_native_client_needs_no_second_question() {
        let mut c = Connection::native(|| 1.);
        assert!(c.signed_in(0).contains(&Effect::Open));
        let out = c.closed(1);
        assert!(!out.iter().any(|e| matches!(e, Effect::Probe(_))));
        assert_eq!(wake(&out), FIRST_DELAY);
        c.tick(1 + FIRST_DELAY);
        assert_eq!(c.link(), Link::Connecting);
        assert!(told(&c.refused()).contains(&News::Link(Link::SignedOut)));
        assert!(c.refused().is_empty());
        assert!(c.tick(1_000_000).is_empty());
    }

    #[test]
    fn the_servers_time_goes_on_between_connections() {
        let mut c = Connection::new(|| 0.);
        assert_eq!(c.server_time(5), None);
        c.signed_in(100);
        c.received(welcome(1_800_000_000_000), 100);
        assert_eq!(c.server_time(350), Some(1_800_000_000_250));
        c.closed(400);
        assert_eq!(c.server_time(500), Some(1_800_000_000_400));
    }

    #[test]
    fn work_queued_offline_goes_out_once_online() {
        let mut c = Connection::new(|| 0.);
        c.start();
        assert!(sent(&c.command(id("op-1"), "a.b", json!({}), 0)).is_empty());
        c.probed(1, Some(true), 0);
        assert_eq!(commands(&c.received(welcome(1), 1)), ["op-1"]);
    }

    #[test]
    fn a_busy_server_is_asked_again_and_then_given_up_on() {
        let mut c = online();
        c.command(id("op-1"), "a.b", json!({}), 0);
        let busy = || Server::Failed {
            op: id("op-1"),
            error: Failure {
                code: Code::RateLimited,
                message: String::new(),
                retry_after_ms: Some(700),
            },
        };
        let mut now = 0;
        for _ in 0..TRIES {
            let out = c.received(busy(), now);
            assert!(told(&out).is_empty());
            assert_eq!(wake(&out), 700);
            assert!(sent(&c.tick(now + 699)).is_empty());
            now += 700;
            assert_eq!(commands(&c.tick(now)), ["op-1"]);
        }
        assert_eq!(told(&c.received(busy(), now)).len(), 1);
    }

    /// Lets time pass on a connection that hears something all along.
    fn busy(c: &mut Connection, from: u64, to: u64) -> Vec<Effect> {
        let mut out = vec![];
        for now in (from..=to).step_by(1000) {
            out.extend(c.received(Server::Pong, now));
            out.extend(c.tick(now));
        }
        out
    }

    #[test]
    fn a_lost_operation_is_noticed_while_other_things_arrive() {
        let mut c = online();
        assert_eq!(
            commands(&c.command(id("op-1"), "a.b", json!({}), 0)),
            ["op-1"]
        );
        assert!(commands(&busy(&mut c, 1000, PATIENCE - 1000)).is_empty());
        assert_eq!(commands(&busy(&mut c, PATIENCE, PATIENCE)), ["op-1"]);
        // It isn't tried for ever.
        let out = busy(&mut c, PATIENCE + 1000, 20 * PATIENCE);
        assert_eq!(commands(&out).len(), TRIES as usize - 1);
        let failed = told(&out);
        assert!(
            matches!(&failed[..], [News::Failed { error, .. }] if error.code == Code::Unavailable)
        );
        assert_eq!(c.link(), Link::Online);
    }

    /// Each time, the server welcomes the client and says nothing more once it has the command.
    #[test]
    fn a_new_connection_is_no_new_chance_for_ever() {
        let mut c = online();
        let mut sent = commands(&c.command(id("op-1"), "a.b", json!({}), 0)).len();
        let mut now = 0;
        let failed = loop {
            now += ANSWER;
            assert_eq!(c.tick(now)[0], Effect::Close);
            now += LONGEST_DELAY;
            assert!(c.tick(now).contains(&Effect::Open));
            let out = c.received(welcome(1000), now);
            let count = commands(&out).len();
            if count == 0 {
                break told(&out);
            }
            sent += count;
        };
        assert_eq!(sent, 1 + TRIES as usize);
        let is_unknown = |news: &News| matches!(news, News::Failed { error, .. } if error.code == Code::Unavailable);
        assert!(failed.iter().any(is_unknown), "{failed:?}");
        // What waits for its first chance isn't meant.
        assert_eq!(c.link(), Link::Online);
        c.command(id("op-2"), "a.b", json!({}), now);
        let done = Server::Done {
            op: id("op-2"),
            output: json!(1),
        };
        assert_eq!(told(&c.received(done, now)).len(), 1);
    }

    /// The server holds back the answer to a command that takes access away, and
    /// goes on with everything else, also with what that command changed.
    #[test]
    fn an_answer_may_come_after_later_answers_and_its_own_events() {
        let done = |op: &str| Server::Done {
            op: id(op),
            output: json!(op),
        };
        let news = |op: &str| News::Done {
            op: id(op),
            output: json!(op),
        };
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(0), 0);
        c.command(id("kick"), "a.b", json!({}), 1);
        let kept = Call {
            op: id("kept"),
            epoch: 1000,
            name: "a.b".into(),
            args: json!({}),
        };
        c.transmit(kept.clone(), 2);
        c.check(kept, 3);
        c.command(id("later"), "a.b", json!({}), 4);
        let mut out = c.received(event(1), 5);
        out.extend(c.received(done("later"), 6));
        out.extend(c.received(event(2), 7));
        assert_eq!(told(&out).len(), 3);
        assert_eq!(told(&out)[1], news("later"));
        assert!(commands(&out).is_empty());
        // Other things arrive all the time, so nothing is sent again.
        for at in [1000, 2000, 3000] {
            assert!(commands(&c.tick(at)).is_empty());
            assert!(told(&c.received(Server::Pong, at)).is_empty());
        }
        assert_eq!(told(&c.received(done("kick"), 3001)), [news("kick")]);
        // Sent and asked about: each has its own answer.
        for at in [3002, 3003] {
            assert_eq!(told(&c.received(done("kept"), at)), [news("kept")]);
        }
        for op in ["kick", "kept", "later"] {
            assert!(told(&c.received(done(op), 3004)).is_empty());
        }
        let out = busy(&mut c, 4000, 2 * PATIENCE);
        assert!(commands(&out).is_empty());
    }

    #[test]
    fn what_the_server_cant_read_is_not_sent_over_and_over() {
        let mut c = online();
        c.command(id("op-1"), "a.b", json!({}), 0);
        c.command(id("op-2"), "a.b", json!({}), 1);
        c.received(Server::Invalid, 2);
        let done = Server::Done {
            op: id("op-2"),
            output: json!(1),
        };
        assert_eq!(told(&c.received(done, 3)).len(), 1);
        let out = busy(&mut c, 1000, 3 * PATIENCE);
        assert!(commands(&out).is_empty());
        assert!(matches!(&told(&out)[..], [News::Failed { op, .. }] if *op == id("op-1")));

        // It was about something else if the answer still comes.
        c.command(id("op-3"), "a.b", json!({}), 4 * PATIENCE);
        c.received(Server::Invalid, 4 * PATIENCE);
        let done = Server::Done {
            op: id("op-3"),
            output: json!(1),
        };
        assert_eq!(told(&c.received(done, 4 * PATIENCE + 1)).len(), 1);
    }

    #[test]
    fn a_new_connection_doesnt_shorten_the_pause_that_the_server_asked_for() {
        let limited = || Failure {
            code: Code::RateLimited,
            message: String::new(),
            retry_after_ms: Some(60_000),
        };
        let mut c = online();
        c.command(id("op-1"), "a.b", json!({}), 0);
        follow(&mut c, None);
        c.received(snapshot(4), 0);
        let op = id("op-1");
        c.received(
            Server::Failed {
                op,
                error: limited(),
            },
            0,
        );
        let stream = "chat:a".to_owned();
        c.received(
            Server::Closed {
                stream,
                error: limited(),
            },
            0,
        );
        // Neither a connection, nor a view, nor a window makes it sooner.
        c.closed(1000);
        c.nudge(2000);
        let mut out = c.received(welcome(2000), 3000);
        out.extend(follow(&mut c, Some(4)));
        c.background(&[]);
        out.extend(c.foreground(4000));
        out.extend(busy(&mut c, 5000, 59_000));
        out.retain(|e| *e != Effect::Send(Client::Ping));
        assert!(sent(&out).is_empty(), "{out:?}");
        let out = busy(&mut c, 60_000, 60_000);
        assert_eq!(commands(&out), ["op-1"]);
        assert!(sent(&out).contains(&asks(Some(4))));
    }

    #[test]
    fn a_connection_that_lasts_for_weeks_still_sends() {
        let mut c = online();
        let weeks = EPOCH_MS as u64 + 60_000;
        let (mut now, mut epoch) = (0, 1000);
        while now < weeks {
            now += 20_000;
            let mut out = c.received(Server::Pong, now);
            out.extend(c.tick(now));
            if out.contains(&Effect::Open) {
                epoch = 1000 + now as i64;
                c.received(welcome(epoch), now);
            }
        }
        let out = sent(&c.command(id("op-1"), "a.b", json!({}), now));
        let [Client::Command(call)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(call.epoch, epoch);
        // What the server compares it with.
        assert!(1000 + now as i64 - call.epoch < EPOCH_MS);
    }

    #[test]
    fn a_refusal_is_final() {
        let mut c = online();
        c.command(id("op-1"), "a.b", json!({}), 0);
        let denied = Server::Failed {
            op: id("op-1"),
            error: failure(Code::Denied, "no"),
        };
        assert_eq!(told(&c.received(denied, 1)).len(), 1);
        // A living server, for as long as twenty quiet periods.
        let mut pings = 0;
        for now in (0..=20 * QUIET).step_by(1000) {
            for frame in sent(&c.tick(now)) {
                assert_eq!(frame, Client::Ping, "at {now}");
                pings += 1;
                c.received(Server::Pong, now);
            }
        }
        assert!((18..=20).contains(&pings), "{pings} pings");
        assert_eq!(c.link(), Link::Online);
        // Nor does a new connection bring it back.
        c.closed(21 * QUIET);
        c.nudge(21 * QUIET);
        assert!(commands(&c.received(welcome(2), 21 * QUIET)).is_empty());
    }

    #[test]
    fn delays_grow_to_a_limit_and_start_over_after_a_stable_connection() {
        let mut c = online();
        let mut now = 1;
        let mut delays = vec![];
        c.closed(now);
        for _ in 0..9 {
            now += LONGEST_DELAY;
            assert!(c.tick(now).contains(&Effect::Open));
            let out = c.closed(now);
            assert!(
                out.iter().any(|e| matches!(e, Effect::Probe(_))),
                "a refused socket is explained"
            );
            delays.push(wake(&out));
        }
        assert!(delays.is_sorted(), "{delays:?}");
        assert_eq!((delays[0], delays[8]), (1000, LONGEST_DELAY));
        now += LONGEST_DELAY;
        c.tick(now);
        c.received(welcome(2), now);
        now += STABLE;
        assert_eq!(wake(&c.closed(now)), FIRST_DELAY);
    }

    #[test]
    fn a_connection_that_flaps_still_backs_off() {
        let mut c = online();
        let mut last = 0;
        for i in 1..5 {
            let now = i * 100_000;
            let delay = wake(&c.closed(now));
            assert!(delay > last);
            last = delay;
            c.tick(now + delay);
            c.received(welcome(1), now + delay);
            // Closed again within STABLE.
            c.welcomed = now + 100_000 - 1;
        }
    }

    #[test]
    fn a_silent_server_is_asked_and_then_dropped() {
        let mut c = online();
        assert_eq!(sent(&c.tick(QUIET)), [Client::Ping]);
        assert!(told(&c.received(Server::Pong, QUIET + 10)).is_empty());
        assert_eq!(c.link(), Link::Online);
        let asked = 2 * QUIET + 10;
        assert_eq!(sent(&c.tick(asked)), [Client::Ping]);
        let out = c.tick(asked + ANSWER);
        assert_eq!(out[0], Effect::Close);
        assert_eq!(c.link(), Link::Offline);
    }

    #[test]
    fn a_command_into_a_dead_socket_is_noticed_and_sent_again() {
        let mut c = online();
        let out = c.command(id("op-1"), "a.b", json!({}), 1000);
        assert_eq!(wake(&out), ANSWER);
        assert_eq!(c.tick(1000 + ANSWER)[0], Effect::Close);
        assert_eq!(c.link(), Link::Offline);
        c.nudge(1000 + ANSWER);
        assert_eq!(commands(&c.received(welcome(2), 1000 + ANSWER)), ["op-1"]);
    }

    #[test]
    fn any_frame_proves_that_the_connection_works() {
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 0);
        c.command(id("op-1"), "a.b", json!({}), 1000);
        c.received(event(5), 2000);
        c.tick(1000 + ANSWER);
        assert_eq!(c.link(), Link::Online);
    }

    #[test]
    fn a_lost_network_is_believed_at_once() {
        let mut c = online();
        let out = c.offline(5);
        assert_eq!(out[0], Effect::Close);
        assert!(told(&out).contains(&News::Link(Link::Offline)));
        assert!(c.offline(6).is_empty());
        assert!(c.nudge(7).contains(&Effect::Open));
        c.received(Server::SignInRequired { reason: None }, 8);
        assert!(c.offline(9).is_empty());
    }

    #[test]
    fn a_socket_that_never_opens_is_given_up_on() {
        let mut c = Connection::new(|| 0.);
        c.start();
        assert_eq!(wake(&c.probed(1, Some(true), 0)), ANSWER);
        assert_eq!(c.tick(ANSWER)[0], Effect::Close);
        assert_eq!(c.link(), Link::Offline);
    }

    #[test]
    fn nothing_of_one_account_is_ever_sent_as_another() {
        let mut c = online();
        follow(&mut c, None);
        c.received(snapshot(4), 0);
        c.command(id("op-1"), "chat.send", json!({"body": "from Eli"}), 0);
        c.closed(1);
        c.nudge(2);
        // Someone signed in as Mira in another tab.
        let mira = News::OtherAccount { user: id("mira") };
        let out = c.received(welcome_as("mira", 2000), 3);
        assert!(sent(&out).is_empty(), "{out:?}");
        assert_eq!(out[0], Effect::Close);
        assert_eq!(told(&out), [News::Link(Link::Suspended), mira]);
        // By itself it stays that way.
        assert!(c.tick(1_000_000).is_empty() && c.nudge(1_000_000).is_empty());
        assert!(c.probed(1, Some(true), 1_000_000).is_empty());
        assert!(c.closed(1_000_000).is_empty());
        assert!(sent(&c.command(id("op-2"), "a.b", json!({}), 4)).is_empty());

        // The app goes on as Mira, whose view follows the same channel.
        assert!(c.signed_in(5).contains(&Effect::Open));
        follow(&mut c, None);
        let out = c.received(welcome_as("mira", 3000), 6);
        assert_eq!(sent(&out), [asks(None)]);
        assert_eq!(
            commands(&c.command(id("op-3"), "a.b", json!({}), 7)),
            ["op-3"]
        );
        assert!(commands(&c.tick(8)).is_empty());

        // Eli's work waited for Eli, and nothing of Mira's goes with it.
        c.closed(9);
        c.nudge(10);
        c.received(welcome(4000), 11);
        c.signed_in(12);
        let out = c.received(welcome(4000), 13);
        assert_eq!(commands(&out), ["op-1", "op-2"]);
        assert_eq!(sent(&out).len(), 2, "{out:?}");
    }

    #[test]
    fn an_account_that_the_app_knows_counts_from_the_first_connection() {
        let mut c = Connection::new(|| 0.);
        c.belongs_to(id("eli"));
        c.start();
        c.command(id("op-1"), "a.b", json!({}), 0);
        c.probed(1, Some(true), 0);
        assert!(sent(&c.received(welcome_as("mira", 1), 1)).is_empty());
        assert_eq!(c.link(), Link::Suspended);
    }

    #[test]
    fn a_local_sign_out_is_final_even_without_a_network() {
        for connected in [true, false] {
            let mut c = online();
            follow(&mut c, None);
            c.command(id("op-1"), "a.b", json!({}), 0);
            if !connected {
                c.closed(1);
            }
            let out = c.sign_out();
            assert_eq!(out[0], Effect::Close);
            assert!(matches!(
                told(&out)[..],
                [News::Failed { .. }, News::Link(Link::SignedOut)]
            ));
            // Whatever was on its way, and every reason to try again.
            let late = [
                c.tick(1_000_000),
                c.nudge(1_000_000),
                c.foreground(1_000_000),
                c.probed(1, Some(true), 1_000_000),
                c.closed(1_000_000),
                c.received(welcome(2000), 1_000_000),
                follow(&mut c, None),
                c.sign_out(),
            ];
            for out in late {
                assert!(out.iter().all(|e| *e == Effect::Close), "{out:?}");
            }
            assert_eq!(c.link(), Link::SignedOut);
            // Only a new sign-in opens it, for whoever that is.
            assert!(c.signed_in(2_000_000).contains(&Effect::Open));
            let out = c.received(welcome_as("mira", 3000), 2_000_001);
            assert_eq!(c.link(), Link::Online);
            assert!(sent(&out).is_empty());
        }
    }

    #[test]
    fn signing_out_forgets_the_account() {
        let mut c = online();
        follow(&mut c, None);
        c.command(id("op-1"), "a.b", json!({}), 0);
        let out = c.received(Server::SignInRequired { reason: None }, 1);
        assert_eq!(out[0], Effect::Close);
        assert!(told(&out).contains(&News::Link(Link::SignedOut)));
        c.signed_in(2);
        assert!(sent(&c.received(welcome(9), 3)).is_empty());
    }

    #[test]
    fn a_change_of_activity_is_sent_once_and_after_each_connection() {
        let mut c = online();
        assert!(c.activity(true).is_empty());
        let away = Client::Activity { active: false };
        assert_eq!(sent(&c.activity(false)), std::slice::from_ref(&away));
        assert!(c.activity(false).is_empty());
        c.closed(1);
        c.nudge(2);
        assert_eq!(sent(&c.received(welcome(2000), 3)), [away]);
        let back = Client::Activity { active: true };
        assert_eq!(sent(&c.activity(true)), [back]);
        c.closed(4);
        // While offline, only the state on the next connection counts.
        assert!(c.activity(false).is_empty() && c.activity(true).is_empty());
        c.nudge(5);
        assert!(sent(&c.received(welcome(3000), 6)).is_empty());
    }

    #[test]
    fn a_late_frame_after_the_end_changes_nothing() {
        let mut c = online();
        follow(&mut c, None);
        c.closed(1);
        assert!(c.received(snapshot(9), 2).is_empty());
        assert!(c.signal("chat:a", "typing", json!({})).is_empty());
    }
}
