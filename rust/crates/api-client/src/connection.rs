//! One socket for the page. This decides what to send and when to try again.
//! It holds no socket and no clock: the caller passes in what happened and
//! the time, and carries out the [`Effect`]s in order.
use aulora_api::{Call, Client, Code, EPOCH_MS, Failure, Id, Server};
use serde_json::Value;
use std::collections::BTreeMap;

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
/// How often an operation is sent again while the server says `Unavailable`.
const TRIES: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Not connected, and trying again by itself.
    Offline,
    Connecting,
    Online,
    /// Nothing happens until [`Connection::signed_in`].
    SignedOut,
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
    /// Replaces everything held for the stream.
    Snapshot {
        stream: String,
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
    /// The stream is over. Only [`Code::Denied`] and [`Code::NotFound`] mean
    /// that access is gone: then purge what was held for it. A server that
    /// can't serve it for now is asked again, and nothing is told.
    Closed {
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Open a socket, dropping any earlier one.
    Open,
    Close,
    Send(Client),
    /// Ask over HTTP whether the session is good, because a page can't see
    /// why a socket was refused. Answer with [`Connection::probed`].
    Probe,
    /// Call [`Connection::tick`] after this long. Replaces an earlier one.
    Wake(u64),
    Tell(News),
}

struct Pending {
    call: Call,
    /// When the ID was first sent. Its receipt can be gone some weeks later.
    first: Option<i64>,
    tries: u32,
    /// Send it again at this time.
    after: Option<u64>,
}

/// A stream that someone follows.
#[derive(Default)]
struct Stream {
    /// The last event told. Nothing until its snapshot comes.
    cursor: Option<i64>,
    /// How often in a row the server couldn't serve it.
    tries: u32,
    /// Ask for it again at this time.
    after: Option<u64>,
}

pub struct Connection {
    link: Link,
    epoch: i64,
    welcomed: u64,
    heard: u64,
    asked: Option<u64>,
    failures: u32,
    retry: Option<u64>,
    streams: BTreeMap<String, Stream>,
    pending: Vec<Pending>,
    /// 0 to 1, for jitter.
    random: fn() -> f64,
}

type Effects = Vec<Effect>;

impl Connection {
    pub fn new(random: fn() -> f64) -> Self {
        Self {
            link: Link::Offline,
            epoch: 0,
            welcomed: 0,
            heard: 0,
            asked: None,
            failures: 0,
            retry: None,
            streams: BTreeMap::new(),
            pending: vec![],
            random,
        }
    }

    pub fn link(&self) -> Link {
        self.link
    }

    fn become_link(&mut self, link: Link, out: &mut Effects) {
        if self.link != link {
            self.link = link;
            out.push(Effect::Tell(News::Link(link)));
        }
    }

    /// Checks the session first, so that the sign-in page causes no refused socket.
    pub fn start(&mut self) -> Effects {
        vec![Effect::Probe]
    }

    fn open(&mut self, now: u64) -> Effects {
        let mut out = vec![];
        self.retry = None;
        self.heard = now;
        self.asked = Some(now);
        self.become_link(Link::Connecting, &mut out);
        out.push(Effect::Open);
        self.schedule(now, &mut out);
        out
    }

    /// The network came back or the page was shown again: don't wait.
    pub fn nudge(&mut self, now: u64) -> Effects {
        match self.link {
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

    /// The session's cookie was just set.
    pub fn signed_in(&mut self, now: u64) -> Effects {
        self.failures = 0;
        self.open(now)
    }

    /// The answer to [`Effect::Probe`]. `None` when nothing answered.
    pub fn probed(&mut self, signed_in: Option<bool>, now: u64) -> Effects {
        match (self.link, signed_in) {
            (Link::SignedOut, _) => vec![],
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

    fn sign_out(&mut self) -> Effects {
        // Another account may sign in next. Nothing of this one goes with it.
        self.streams.clear();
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
            Link::Offline | Link::SignedOut => return out,
        };
        self.asked = None;
        self.become_link(Link::Offline, &mut out);
        self.back_off(now, &mut out);
        if refused {
            out.push(Effect::Probe);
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
            Link::SignedOut => None,
            Link::Offline => self.retry,
            Link::Connecting => self.asked.map(|at| at + ANSWER),
            Link::Online => {
                let silence = self.asked.map_or(self.heard + QUIET, |at| at + ANSWER);
                self.pending
                    .iter()
                    .filter_map(|p| p.after)
                    .chain(self.streams.values().filter_map(|s| s.after))
                    .chain([silence])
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
            Link::SignedOut => return out,
            Link::Offline => {
                if self.retry.is_some_and(|at| now >= at) {
                    return self.open(now);
                }
            }
            Link::Connecting | Link::Online => {
                if self.asked.is_some_and(|at| now >= at + ANSWER) {
                    out.push(Effect::Close);
                    out.extend(self.closed(now));
                    return out;
                }
                if self.link == Link::Online {
                    if self.asked.is_none() && now >= self.heard + QUIET {
                        self.ask(now, &mut out);
                    }
                    for (name, stream) in &mut self.streams {
                        if stream.after.is_some_and(|at| now >= at) {
                            stream.after = None;
                            out.push(subscribe(name, stream.cursor));
                        }
                    }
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

    /// Asks for a new snapshot too when the stream is already open, for a
    /// view that joins later.
    pub fn subscribe(&mut self, stream: &str) -> Effects {
        if self.link == Link::SignedOut {
            return vec![];
        }
        let held = self.streams.entry(stream.into()).or_default();
        held.cursor = None;
        held.after = None;
        if self.link == Link::Online {
            vec![subscribe(stream, None)]
        } else {
            vec![]
        }
    }

    pub fn unsubscribe(&mut self, stream: &str) -> Effects {
        let held = self.streams.remove(stream).is_some();
        if held && self.link == Link::Online {
            vec![Effect::Send(Client::Unsubscribe {
                stream: stream.into(),
            })]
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

    /// Sends an operation, now or once online, until it has an answer. It
    /// lives as long as the page. What must survive a reload goes through the
    /// outbox first.
    pub fn command(&mut self, op: Id, name: &str, args: Value, now: u64) -> Effects {
        if self.link == Link::SignedOut {
            return vec![Effect::Tell(News::Failed {
                op,
                error: failure(Code::SignInRequired, "Sign in again to continue."),
            })];
        }
        self.pending.push(Pending {
            call: Call {
                op,
                epoch: 0,
                name: name.into(),
                args,
            },
            first: None,
            tries: 0,
            after: Some(now),
        });
        let mut out = vec![];
        if self.link == Link::Online {
            self.send_due(now, &mut out);
            self.schedule(now, &mut out);
        }
        out
    }

    fn send_due(&mut self, now: u64, out: &mut Effects) {
        let epoch = self.epoch;
        let before = out.len();
        self.pending.retain_mut(|p| {
            if p.after.is_none_or(|at| at > now) {
                return true;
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
        if self.link == Link::SignedOut || self.link == Link::Offline {
            return vec![];
        }
        let mut out = vec![];
        self.heard = now;
        if self.link == Link::Online {
            self.asked = None;
        }
        match frame {
            Server::Welcome { epoch, user, .. } => {
                self.epoch = epoch;
                self.welcomed = now;
                self.asked = None;
                self.become_link(Link::Online, &mut out);
                out.push(Effect::Tell(News::Welcome { epoch, user }));
                for (name, stream) in &mut self.streams {
                    stream.after = None;
                    out.push(subscribe(name, stream.cursor));
                }
                // Whatever had no answer goes again under its own ID.
                for p in &mut self.pending {
                    p.after = Some(now);
                }
                self.send_due(now, &mut out);
            }
            Server::Snapshot { stream, head, data } => {
                if let Some(held) = self.streams.get_mut(&stream) {
                    held.cursor = Some(head);
                    out.push(Effect::Tell(News::Snapshot { stream, data }));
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
                            out.push(Effect::Tell(News::Event {
                                stream,
                                seq,
                                kind,
                                data,
                            }));
                        }
                        // Its snapshot is on the way and includes this.
                        None => {}
                        // Something is missing. Ask again from what is held.
                        at => out.push(subscribe(&stream, at)),
                    }
                }
            }
            Server::Ready { stream, .. } => {
                if let Some(held) = self.streams.get_mut(&stream) {
                    held.tries = 0;
                    out.push(Effect::Tell(News::Ready { stream }));
                }
            }
            Server::Signal { stream, kind, data } => {
                if self.streams.contains_key(&stream) {
                    out.push(Effect::Tell(News::Signal { stream, kind, data }));
                }
            }
            Server::Closed { stream, error } => {
                let busy = matches!(error.code, Code::Unavailable | Code::RateLimited);
                if busy && let Some(held) = self.streams.get_mut(&stream) {
                    // The server asks for at least this long.
                    let least = error.retry_after_ms.unwrap_or(0);
                    held.after = Some(now + pause(held.tries, self.random).max(least));
                    held.tries += 1;
                } else if self.streams.remove(&stream).is_some() {
                    out.push(Effect::Tell(News::Closed { stream, error }));
                }
            }
            Server::Done { op, output } => {
                if self.settle(&op) {
                    out.push(Effect::Tell(News::Done { op, output }));
                }
            }
            Server::Failed { op, error } => self.failed(op, error, now, &mut out),
            // Hearing it was the point.
            Server::Pong => {}
            Server::Absent { .. } | Server::Invalid => {}
            Server::SignInRequired => return self.sign_out(),
        }
        self.schedule(now, &mut out);
        out
    }

    fn failed(&mut self, op: Id, error: Failure, now: u64, out: &mut Effects) {
        let again = matches!(error.code, Code::Unavailable | Code::RateLimited);
        if let Some(p) = self.pending.iter_mut().find(|p| p.call.op == op)
            && again
            && p.tries < TRIES
        {
            let own = FIRST_DELAY << p.tries;
            p.tries += 1;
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
        Server::Welcome {
            epoch,
            user: id("eli"),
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
    /// Online at time 0 under epoch 1000.
    fn online() -> Connection {
        let mut c = Connection::new(|| 1.);
        assert_eq!(c.start(), [Effect::Probe]);
        assert!(c.probed(Some(true), 0).contains(&Effect::Open));
        c.received(welcome(1000), 0);
        assert_eq!(c.link(), Link::Online);
        c
    }

    #[test]
    fn a_missing_session_opens_no_socket() {
        let mut c = Connection::new(|| 0.);
        c.start();
        let out = c.probed(Some(false), 0);
        assert!(!out.contains(&Effect::Open));
        assert_eq!(c.link(), Link::SignedOut);
        assert!(c.tick(1_000_000).is_empty() && c.nudge(1_000_000).is_empty());
        assert!(c.signed_in(5).contains(&Effect::Open));
    }

    #[test]
    fn resumes_each_stream_from_its_last_event() {
        let mut c = online();
        assert_eq!(sent(&c.subscribe("chat:a")).len(), 1);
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
        c.subscribe("chat:a");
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

    #[test]
    fn a_second_view_gets_a_snapshot_of_its_own() {
        let mut c = online();
        c.subscribe("chat:a");
        c.received(snapshot(4), 1);
        let fresh = Client::Subscribe {
            stream: "chat:a".into(),
            cursor: None,
        };
        assert_eq!(sent(&c.subscribe("chat:a")), [fresh]);
        // Sent before the server read the new request.
        assert!(told(&c.received(event(5), 2)).is_empty());
        assert_eq!(told(&c.received(snapshot(5), 3)).len(), 1);
        assert_eq!(told(&c.received(event(6), 4)).len(), 1);
    }

    #[test]
    fn a_closed_stream_is_not_resumed() {
        let mut c = online();
        c.subscribe("chat:a");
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
        c.subscribe("chat:a");
        c.received(snapshot(4), 0);
        // Nobody hears of it, because it says nothing about access.
        let out = c.received(closed(Code::Unavailable, None), 0);
        assert!(told(&out).is_empty());
        assert_eq!(wake(&out), FIRST_DELAY);
        assert!(sent(&c.tick(FIRST_DELAY - 1)).is_empty());
        assert_eq!(sent(&c.tick(FIRST_DELAY)), [again.clone()]);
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
    fn work_queued_offline_goes_out_once_online() {
        let mut c = Connection::new(|| 0.);
        c.start();
        assert!(sent(&c.command(id("op-1"), "a.b", json!({}), 0)).is_empty());
        c.probed(Some(true), 0);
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
                out.contains(&Effect::Probe),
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
        c.subscribe("chat:a");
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
        c.received(Server::SignInRequired, 8);
        assert!(c.offline(9).is_empty());
    }

    #[test]
    fn a_socket_that_never_opens_is_given_up_on() {
        let mut c = Connection::new(|| 0.);
        c.start();
        assert_eq!(wake(&c.probed(Some(true), 0)), ANSWER);
        assert_eq!(c.tick(ANSWER)[0], Effect::Close);
        assert_eq!(c.link(), Link::Offline);
    }

    #[test]
    fn signing_out_forgets_the_account() {
        let mut c = online();
        c.subscribe("chat:a");
        c.command(id("op-1"), "a.b", json!({}), 0);
        let out = c.received(Server::SignInRequired, 1);
        assert_eq!(out[0], Effect::Close);
        assert!(told(&out).contains(&News::Link(Link::SignedOut)));
        c.signed_in(2);
        assert!(sent(&c.received(welcome(9), 3)).is_empty());
    }

    #[test]
    fn a_late_frame_after_the_end_changes_nothing() {
        let mut c = online();
        c.subscribe("chat:a");
        c.closed(1);
        assert!(c.received(snapshot(9), 2).is_empty());
        assert!(c.signal("chat:a", "typing", json!({})).is_empty());
    }
}
