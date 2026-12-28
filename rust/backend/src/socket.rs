//! One socket for each signed-in device. It carries every subscription.
//!
//! **Revocation.** Each batch is authorized in the snapshot that it was read
//! from, and must be written within [`WRITE`] of the moment before that
//! snapshot was taken. A batch that didn't see a revocation therefore began
//! before it, and its last byte leaves less than `WRITE` after it. A revoking
//! command answers only after the longer [`SETTLE`](crate::SETTLE). This
//! assumes that no process is paused between its deadline check and the write
//! for longer than the difference. Waiting for a connection to the database comes
//! before that moment, so it takes nothing from the time for writing.
//!
//! That answer waits beside the loop, not in it, so whoever sent the command
//! goes on hearing from everyone else. Answers can therefore overtake each
//! other. Clients match them by the ID of the operation.
//!
//! **Catching up.** A stream sends one batch at a time, and then everything else gets its
//! turn: commands, other streams and answers. So a long absence in one channel holds up
//! nothing. A stream that is too far behind starts over from now.
//!
//! **Opening.** A device that connects again asks for up to some hundred streams at once. All
//! questions that have arrived are answered together: first those about what somebody looks at,
//! and then the counts [`BESIDE`](crate::Stream::BESIDE) it. As many as a moment allows share
//! one transaction, which authorizes each. After an update of the server, all devices do this
//! at the same time.
use crate::{
    Caller, Error, Result, State, View, command,
    hub::Wake,
    module::{Event, StreamEntry},
    people::Connection,
    usage::Place,
};
use aulora_api::{Client, Code, Id, MAX_LARGE_FRAME, MAX_SERVER_FRAME, Server};
use axum::{
    extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    response::Response,
};
use futures_util::FutureExt;
use serde_json::Value;
use sqlx::PgConnection;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::Arc,
    task::Poll,
};
use tokio::{
    sync::broadcast::{
        Receiver,
        error::{RecvError, TryRecvError},
    },
    time::{Duration, Instant, MissedTickBehavior, interval_at, sleep_until, timeout_at},
};

/// How long one batch may take from before its check to its last byte.
pub const WRITE: Duration = Duration::from_secs(2);
/// A quiet socket checks its access and looks for missed wakes this often.
const TICK: Duration = Duration::from_secs(30);
/// A client that answers no ping for this long is gone.
const SILENCE: Duration = Duration::from_secs(75);
const MAX_SUBSCRIPTIONS: usize = 256;
const BATCH: i64 = 100;
/// So many streams are read together at most.
const TOGETHER: usize = 100;
/// After so many bytes, or so long, the others wait for the next transaction. All that was read
/// in one has to be written within [`WRITE`], also to a phone with a poor connection.
const ENOUGH: usize = 64 * 1024;
const MOMENT: Duration = Duration::from_millis(500);
/// Whoever has missed more events than this gets a snapshot, as if they were gone. Reading
/// them all would take longer, and few of them still say something.
const MAX_REPLAY: i64 = 5_000;
/// So many answers of revoking commands may wait. With more, the socket reads
/// nothing until one has left. Everything else goes on.
const MAX_HELD: usize = 16;
const SIGNALS_PER_SECOND: u32 = 20;
/// What a socket reads at once. The library holds this memory for as long as the socket is open,
/// and by itself it would take 128 KiB. Nearly every frame of a client is shorter.
const READ: usize = 8 * 1024;

pub(crate) fn upgrade(
    ws: WebSocketUpgrade,
    state: State,
    caller: Caller,
    place: Place,
) -> Response {
    ws.read_buffer_size(READ)
        .max_message_size(MAX_LARGE_FRAME)
        .max_frame_size(MAX_LARGE_FRAME)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_SERVER_FRAME + 1024)
        .on_upgrade(move |ws| async move {
            // An error here only means that the socket closed.
            let _ = Peer::new(ws, state, caller, place).run().await;
        })
}

struct Subscription {
    cursor: Option<i64>,
    /// Just before the snapshot that last proved access.
    proven: Instant,
    /// The client waits to hear that it has everything.
    announce: bool,
}

/// The answer of a committed command that takes access away. If the socket
/// closes first, it is dropped, and the receipt still knows it.
struct Held {
    at: Instant,
    op: Id,
    output: Value,
}

struct Peer {
    ws: WebSocket,
    state: State,
    caller: Caller,
    subscriptions: BTreeMap<String, Subscription>,
    /// Streams with more to send, in turn, and each once.
    behind: VecDeque<String>,
    place: Place,
    /// The oldest first, which is also the first that is due.
    held: VecDeque<Held>,
    heard: Instant,
    signals: (Instant, u32),
    connection: Connection,
}

/// A stream, and the last of its events that the client has.
type Wanted = (String, Option<i64>);

struct Batch {
    /// Ready to be sent.
    frames: Vec<String>,
    cursor: i64,
    more: bool,
}

impl Batch {
    /// Everything from now, for whoever is new here or has missed too much.
    fn anew(stream: &str, head: i64, data: Value) -> Result<Self> {
        let snapshot = Server::Snapshot {
            stream: stream.into(),
            head,
            data,
        };
        Ok(Self {
            frames: vec![serde_json::to_string(&snapshot)?],
            cursor: head,
            more: false,
        })
    }

    fn size(&self) -> usize {
        self.frames.iter().map(String::len).sum()
    }
}

/// What a round of wakes asks for.
#[derive(Default)]
struct Dirty {
    all: bool,
    streams: BTreeSet<String>,
    signals: Vec<Arc<Wake>>,
}

impl Peer {
    fn new(ws: WebSocket, state: State, caller: Caller, place: Place) -> Self {
        let now = Instant::now();
        Self {
            connection: Connection::new(&state, &caller),
            ws,
            state,
            caller,
            subscriptions: BTreeMap::new(),
            behind: VecDeque::new(),
            place,
            held: VecDeque::new(),
            heard: now,
            signals: (now, 0),
        }
    }

    async fn run(mut self) -> anyhow::Result<()> {
        // Before anything is read, so that no change falls in between.
        let mut wakes = self.state.hub().subscribe();
        let welcome = Server::Welcome {
            epoch: self.state.now(),
            user: self.caller.user.clone(),
            session: self.caller.session.clone(),
        };
        self.send(&welcome).await?;
        self.connection.open().await;
        let mut tick = interval_at(Instant::now() + TICK, TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let due = self.held.front().map(|held| held.at);
            tokio::select! {
                input = self.ws.recv(), if self.held.len() < MAX_HELD => {
                    // The end of the connection is no sign of life, unless the client says it.
                    if matches!(input, Some(Ok(_))) {
                        self.heard = Instant::now();
                        self.connection.heard();
                    }
                    match input {
                        Some(Ok(Message::Text(text))) => {
                            if !self.take(text).await? {
                                return Ok(());
                            }
                        }
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                        _ => return Ok(()),
                    }
                }
                wake = wakes.recv() => {
                    let dirty = self.gather(wake, &mut wakes)?;
                    self.refresh(dirty).await?;
                }
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    self.release().await?;
                }
                // The others are asked as often, because one of all that are ready is taken.
                () = std::future::ready(()), if !self.behind.is_empty() => {
                    let next = self.behind.pop_front();
                    self.pull(next.into_iter().collect()).await?;
                }
                _ = tick.tick() => {
                    if self.heard.elapsed() > SILENCE {
                        return Ok(());
                    }
                    self.write(Message::Ping(Vec::new().into()), Instant::now() + WRITE).await?;
                    self.refresh(Dirty { all: true, ..Dirty::default() }).await?;
                }
            }
        }
    }

    /// Takes every wake that is waiting, so that a burst becomes one read.
    fn gather(
        &self,
        first: std::result::Result<Arc<Wake>, RecvError>,
        wakes: &mut Receiver<Arc<Wake>>,
    ) -> anyhow::Result<Dirty> {
        let mut dirty = Dirty::default();
        let mut next = match first {
            Ok(wake) => Some(wake),
            Err(RecvError::Lagged(_)) => {
                dirty.all = true;
                None
            }
            Err(RecvError::Closed) => anyhow::bail!("the server is stopping"),
        };
        loop {
            if let Some(wake) = next.take() {
                match &*wake {
                    Wake::Resync => dirty.all = true,
                    Wake::Access(user) => {
                        dirty.all |= user.as_ref().is_none_or(|u| *u == self.caller.user);
                    }
                    Wake::Stream(name) if self.subscriptions.contains_key(name) => {
                        dirty.streams.insert(name.clone());
                    }
                    Wake::Signal { stream, from, .. }
                        if *from != self.caller.user && self.subscriptions.contains_key(stream) =>
                    {
                        dirty.signals.push(wake.clone());
                    }
                    Wake::Stream(_) | Wake::Released(_) | Wake::Guests(_) | Wake::Signal { .. } => {
                    }
                }
            }
            match wakes.try_recv() {
                Ok(wake) => next = Some(wake),
                Err(TryRecvError::Lagged(_)) => dirty.all = true,
                Err(_) => return Ok(dirty),
            }
        }
    }

    async fn refresh(&mut self, dirty: Dirty) -> anyhow::Result<()> {
        if dirty.all {
            self.connection.look_again();
            self.check_all().await?;
        } else {
            self.pull(dirty.streams.into_iter().collect()).await?;
        }
        for wake in dirty.signals {
            self.pass_on(&wake).await?;
        }
        Ok(())
    }

    /// Checks the session and every subscription in one transaction. A device follows up to
    /// some hundred streams, and mostly nothing has changed in any of them. Only those that are
    /// refused, or that have news, are read, and that closes them or sends the news.
    async fn check_all(&mut self) -> anyhow::Result<()> {
        let streams: Vec<String> = self.subscriptions.keys().cloned().collect();
        let proven = Instant::now();
        let found = match Self::examine(&self.state, &self.caller, &streams).await {
            Ok(found) => found,
            Err(e) => {
                // Also without subscriptions, a revoked session must end.
                self.unless_signed_out(e).await?;
                // Something else is wrong, perhaps with only one of them.
                return self.pull(streams).await;
            }
        };
        let mut wanted = Vec::new();
        for (stream, (is_allowed, head)) in streams.into_iter().zip(found) {
            let Some(subscription) = self.subscriptions.get_mut(&stream) else {
                continue;
            };
            if is_allowed && subscription.cursor == Some(head) {
                subscription.proven = proven;
            } else if !is_allowed || !self.behind.contains(&stream) {
                wanted.push(stream);
            }
        }
        self.pull(wanted).await
    }

    /// For each of these streams, whether it may still be followed, and its last event.
    async fn examine(
        state: &State,
        caller: &Caller,
        streams: &[String],
    ) -> Result<Vec<(bool, i64)>> {
        let mut view = View::open(state, caller).await?;
        if streams.is_empty() {
            return Ok(Vec::new());
        }
        let heads = heads(view.db(), streams.iter().map(String::as_str).collect()).await?;
        let mut kinds: BTreeMap<&str, (Vec<usize>, Vec<String>)> = BTreeMap::new();
        for (at, stream) in streams.iter().enumerate() {
            let (prefix, key) = split(stream);
            let (places, keys) = kinds.entry(prefix).or_default();
            places.push(at);
            keys.push(key.to_owned());
        }
        let mut found: Vec<(bool, i64)> = streams
            .iter()
            .map(|stream| (false, heads.get(stream).copied().unwrap_or(0)))
            .collect();
        for (prefix, (places, keys)) in kinds {
            let (entry, _) = state.registry().stream(prefix)?;
            let allowed = (entry.allowed)(&mut view, &keys).await?;
            for (at, is_allowed) in places.into_iter().zip(allowed) {
                found[at].0 = is_allowed;
            }
        }
        Ok(found)
    }

    /// What a frame says. The error is the operation that was too large, if it was that.
    fn parse(&self, text: &str) -> std::result::Result<Client, Option<Id>> {
        if !command::fits(&self.state, text.as_bytes()) {
            let head = command::head(text.as_bytes());
            return Err(head.and_then(|head| Id::new(head["op"].as_str()?)));
        }
        serde_json::from_str(text).map_err(|_| None)
    }

    /// Takes a frame, and with it every further `Subscribe` that is here already, so that they
    /// are answered together. Everything else is answered after what was asked before it.
    /// Returns false once the client has closed the socket.
    async fn take(&mut self, first: Utf8Bytes) -> anyhow::Result<bool> {
        let (mut asked, mut text) = (Vec::new(), first);
        // Whoever never stops asking leaves the rest of the loop its turn.
        for left in (0..MAX_SUBSCRIPTIONS).rev() {
            match self.parse(&text) {
                Ok(Client::Subscribe { stream, cursor }) => {
                    // Whoever asks twice gets two answers.
                    if asked.contains(&stream) {
                        self.pull(std::mem::take(&mut asked)).await?;
                    }
                    if self.follow(&stream, cursor).await? {
                        asked.push(stream);
                    }
                }
                Ok(other) => {
                    self.pull(asked).await?;
                    self.input(other).await?;
                    return Ok(true);
                }
                Err(op) => {
                    self.pull(asked).await?;
                    match op {
                        Some(op) => self.answer(op, Err(Error::too_large()), None).await?,
                        None => self.send(&Server::Invalid).await?,
                    }
                    return Ok(true);
                }
            }
            if left == 0 {
                break;
            }
            let next = loop {
                match self.ws.recv().now_or_never() {
                    Some(Some(Ok(Message::Text(next)))) => break Some(next),
                    Some(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                    Some(_) => return Ok(false),
                    None => break None,
                }
            };
            match next {
                Some(next) => text = next,
                None => break,
            }
        }
        self.pull(asked).await?;
        Ok(true)
    }

    /// Notes a subscription, and returns whether there is room for it.
    async fn follow(&mut self, stream: &str, cursor: Option<i64>) -> anyhow::Result<bool> {
        let known = self.subscriptions.contains_key(stream);
        if self.subscriptions.len() >= MAX_SUBSCRIPTIONS && !known {
            let error = Error::invalid("Too many subscriptions on one connection.");
            self.close(stream.into(), error).await?;
            return Ok(false);
        }
        let subscription = Subscription {
            cursor,
            proven: Instant::now(),
            announce: true,
        };
        self.subscriptions.insert(stream.into(), subscription);
        if !self.place.subscriptions(self.subscriptions.len()) {
            let error = Error::rate_limited(TICK.as_millis() as u64);
            self.close(stream.into(), error).await?;
            return Ok(false);
        }
        Ok(true)
    }

    async fn input(&mut self, frame: Client) -> anyhow::Result<()> {
        match frame {
            Client::Command(call) => {
                match command::perform(&self.state, &self.caller, &call).await {
                    Ok(done) => {
                        let output = Ok(Some(done.output));
                        self.answer(call.op, output, done.not_before).await?;
                        if done.last {
                            return self.farewell().await;
                        }
                        Ok(())
                    }
                    Err(e) => self.answer(call.op, Err(e), None).await,
                }
            }
            Client::Check(call) => {
                let result = command::check(&self.state, &self.caller, &call).await;
                // Otherwise asking would tell of a change before its answer does.
                let not_before = command::not_before(&self.state, &call.name);
                self.answer(call.op, result, not_before).await
            }
            Client::Subscribe { stream, cursor } => {
                if self.follow(&stream, cursor).await? {
                    self.pull(vec![stream]).await?;
                }
                Ok(())
            }
            Client::Unsubscribe { stream } => {
                self.subscriptions.remove(&stream);
                self.place.subscriptions(self.subscriptions.len());
                Ok(())
            }
            Client::Signal { stream, kind, data } => self.signal(stream, kind, data).await,
            Client::Activity { active } => {
                // Without a limit, or the last one of many could be lost.
                self.connection.active(active);
                Ok(())
            }
            Client::Ping => self.send(&Server::Pong).await,
        }
    }

    /// Answers an operation. An output waits until `not_before`. That nothing
    /// was committed, or why, tells of no change and goes out at once.
    async fn answer(
        &mut self,
        op: Id,
        result: Result<Option<Value>>,
        not_before: Option<Instant>,
    ) -> anyhow::Result<()> {
        let reply = match result {
            Ok(Some(output)) => match not_before {
                Some(at) => {
                    self.held.push_back(Held { at, op, output });
                    return Ok(());
                }
                None => Server::Done { op, output },
            },
            Ok(None) => Server::Absent { op },
            Err(e) => Server::Failed {
                op,
                error: self.unless_signed_out(e).await?,
            },
        };
        self.send(&reply).await
    }

    /// Sends the answers that have waited long enough. The session can have
    /// ended meanwhile, so it is checked again as for every other delivery.
    async fn release(&mut self) -> anyhow::Result<()> {
        while let Some(held) = self.held.pop_front_if(|held| held.at <= Instant::now()) {
            let proven = Instant::now();
            let Held { op, output, .. } = held;
            let reply = match View::open(&self.state, &self.caller).await.map(drop) {
                Ok(()) => Server::Done { op, output },
                Err(e) => Server::Failed {
                    op,
                    error: self.unless_signed_out(e).await?,
                },
            };
            self.send_by(&reply, proven + WRITE).await?;
        }
        Ok(())
    }

    /// After a command that ended this very session. The device still learns
    /// that its own commands are done, and nothing else: nothing is read or
    /// delivered any more.
    async fn farewell(&mut self) -> anyhow::Result<()> {
        self.subscriptions.clear();
        self.behind.clear();
        while let Some(Held { at, op, output }) = self.held.pop_front() {
            sleep_until(at).await;
            self.send(&Server::Done { op, output }).await?;
        }
        // It also says why. If that can't be read now, the session is over all the same.
        let over = match View::open(&self.state, &self.caller).await.map(drop) {
            Err(e) if e.code() == Code::SignInRequired => e,
            _ => Error::sign_in(),
        };
        self.unless_signed_out(over).await.map(drop)
    }

    async fn signal(&mut self, stream: String, kind: String, data: Value) -> anyhow::Result<()> {
        if !self.subscriptions.contains_key(&stream) || !self.may_signal() {
            return Ok(());
        }
        let Err(e) = self.publish(stream.clone(), kind, data).await else {
            return Ok(());
        };
        match e.code() {
            Code::Denied | Code::NotFound => self.close(stream, e).await,
            // A signal has no answer, and the next one is on its way.
            _ => self.unless_signed_out(e).await.map(drop),
        }
    }

    fn may_signal(&mut self) -> bool {
        if self.signals.0.elapsed() >= Duration::from_secs(1) {
            self.signals = (Instant::now(), 0);
        }
        self.signals.1 += 1;
        self.signals.1 <= SIGNALS_PER_SECOND
    }

    async fn publish(&mut self, stream: String, kind: String, data: Value) -> Result<()> {
        let (entry, key) = self.state.registry().stream(&stream)?;
        let mut view = View::open(&self.state, &self.caller).await?;
        (entry.authorize)(&mut view, key).await?;
        let data = (entry.signal)(&mut view, key, &kind, data).await?;
        drop(view);
        let wake = Wake::Signal {
            stream,
            kind,
            data,
            from: self.caller.user.clone(),
        };
        let mut db = self.state.pool().acquire().await?;
        crate::hub::notify(&mut db, &wake).await
    }

    async fn pass_on(&mut self, wake: &Wake) -> anyhow::Result<()> {
        let Wake::Signal {
            stream, kind, data, ..
        } = wake
        else {
            return Ok(());
        };
        let Some(subscription) = self.subscriptions.get(stream) else {
            return Ok(());
        };
        // Reuse a recent proof. Typing in a busy channel must not cost every
        // reader a query for every key.
        let mut proven = subscription.proven;
        if proven.elapsed() > WRITE / 2 {
            proven = Instant::now();
            if let Err(e) = Self::prove(&self.state, &self.caller, stream).await {
                return self.close(stream.clone(), e).await;
            }
            if let Some(subscription) = self.subscriptions.get_mut(stream) {
                subscription.proven = proven;
            }
        }
        let frame = Server::Signal {
            stream: stream.clone(),
            kind: kind.clone(),
            data: data.clone(),
        };
        self.send_by(&frame, proven + WRITE).await
    }

    // This one and those that read borrow the parts and not the peer, because a socket can't
    // be shared between threads.
    async fn prove(state: &State, caller: &Caller, stream: &str) -> Result<()> {
        let (entry, key) = state.registry().stream(stream)?;
        let mut view = View::open(state, caller).await?;
        (entry.authorize)(&mut view, key).await
    }

    /// Sends the next batch of each of these streams, and puts in line what has more. Those
    /// that somebody looks at come first.
    async fn pull(&mut self, streams: Vec<String>) -> anyhow::Result<()> {
        let registry = self.state.registry();
        let is_beside = |name: &String| registry.stream(name).is_ok_and(|(entry, _)| entry.beside);
        let (beside, first): (Vec<_>, Vec<_>) = streams.into_iter().partition(is_beside);
        let mut waiting: VecDeque<String> = first.into_iter().chain(beside).collect();
        loop {
            waiting.retain(|stream| self.subscriptions.contains_key(stream));
            let next = waiting.iter().take(TOGETHER).map(|stream| {
                let own = self.subscriptions.get(stream);
                (stream.clone(), own.and_then(|own| own.cursor))
            });
            let wanted: Vec<Wanted> = next.collect();
            if wanted.is_empty() {
                return Ok(());
            }
            let (proven, found) = match Self::read(&self.state, &self.caller, &wanted).await {
                Ok(read) => read,
                Err(e) => {
                    let failure = self.unless_signed_out(e).await?;
                    let each = wanted.iter();
                    let each = each.map(|_| Err(Error::Failure(failure.clone().into())));
                    (Instant::now(), each.collect())
                }
            };
            for (batch, (stream, _)) in found.into_iter().zip(wanted) {
                waiting.pop_front();
                match batch {
                    Ok(batch) => self.deliver(stream, batch, proven).await?,
                    Err(e) => self.close(stream, e).await?,
                }
            }
        }
    }

    /// `proven` is just before the snapshot that the batch was read from.
    async fn deliver(
        &mut self,
        stream: String,
        batch: Batch,
        proven: Instant,
    ) -> anyhow::Result<()> {
        let own = self.subscriptions.get(&stream);
        let announce = own.is_some_and(|own| own.announce);
        for text in batch.frames {
            self.send_text(text, proven + WRITE).await?;
        }
        if announce && !batch.more {
            let ready = Server::Ready {
                stream: stream.clone(),
                cursor: batch.cursor,
            };
            self.send_by(&ready, proven + WRITE).await?;
        }
        if batch.more && !self.behind.contains(&stream) {
            self.behind.push_back(stream.clone());
        }
        let subscription = Subscription {
            cursor: Some(batch.cursor),
            proven,
            announce: announce && batch.more,
        };
        self.subscriptions.insert(stream, subscription);
        Ok(())
    }

    /// Reads the next batch of these streams in one transaction, in their order, and authorizes
    /// each in it. It stops when a moment is over, so the answer can be shorter, but never
    /// empty. The time is just before the snapshot that all of it is from.
    async fn read(
        state: &State,
        caller: &Caller,
        wanted: &[Wanted],
    ) -> Result<(Instant, Vec<Result<Batch>>)> {
        let mut view = View::open(state, caller).await?;
        let began = view.began;
        let names = wanted.iter().map(|(stream, _)| stream.as_str()).collect();
        let heads = heads(view.db(), names).await?;
        let mut found: Vec<Result<Batch>> = Vec::with_capacity(wanted.len());
        let mut size = 0;
        while let Some((stream, cursor)) = wanted.get(found.len()) {
            if !found.is_empty() && (size >= ENOUGH || began.elapsed() >= MOMENT) {
                break;
            }
            let (entry, key) = match state.registry().stream(stream) {
                Ok(known) => known,
                Err(e) => {
                    found.push(Err(e));
                    continue;
                }
            };
            if entry.beside {
                let kind = split(stream).0;
                let rest = &wanted[found.len()..];
                let same = rest.iter().take_while(|(name, _)| split(name).0 == kind);
                let own = &rest[..same.count()];
                match Self::read_beside(&mut view, &entry, own, &heads, size).await {
                    Ok(batches) => {
                        for batch in batches {
                            size += batch.as_ref().map_or(0, Batch::size);
                            found.push(batch);
                        }
                    }
                    Err(e) if found.is_empty() => return Err(e),
                    // The next transaction begins with these.
                    Err(_) => break,
                }
                continue;
            }
            let head = heads.get(stream).copied().unwrap_or(0);
            let batch = Self::read_one(&mut view, &entry, stream, key, *cursor, head).await;
            size += batch.as_ref().map_or(0, Batch::size);
            // Nothing more can be read in a transaction that has failed.
            let has_failed = batch
                .as_ref()
                .is_err_and(|e| !matches!(e, Error::Failure(_)));
            found.push(batch);
            if has_failed {
                break;
            }
        }
        Ok((began, found))
    }

    async fn read_one(
        view: &mut View,
        entry: &StreamEntry,
        stream: &str,
        key: &str,
        cursor: Option<i64>,
        head: i64,
    ) -> Result<Batch> {
        (entry.authorize)(view, key).await?;
        if let Some(batch) = Self::catch_up(view, entry, stream, key, cursor, head).await? {
            return Ok(batch);
        }
        let data = (entry.snapshot)(view, key).await?;
        Batch::anew(stream, head, data)
    }

    /// Many streams of one kind that is [`BESIDE`](crate::Stream::BESIDE) the others. As in
    /// `read`, whose answer has `size` bytes already, these can be fewer than were wanted, but
    /// never none.
    async fn read_beside(
        view: &mut View,
        entry: &StreamEntry,
        wanted: &[Wanted],
        heads: &HashMap<String, i64>,
        mut size: usize,
    ) -> Result<Vec<Result<Batch>>> {
        let keys = wanted.iter().map(|(stream, _)| split(stream).1.to_owned());
        let keys: Vec<String> = keys.collect();
        let allowed = (entry.allowed)(view, &keys).await?;
        let head = |stream: &String| heads.get(stream).copied().unwrap_or(0);
        let mut found: Vec<Option<Result<Batch>>> = Vec::with_capacity(wanted.len());
        for (((stream, cursor), key), is_allowed) in wanted.iter().zip(&keys).zip(allowed) {
            // Whoever was away for long has much to catch up on in each of them.
            if !found.is_empty() && (size >= ENOUGH || view.began.elapsed() >= MOMENT) {
                break;
            }
            if is_allowed {
                let head = head(stream);
                let batch = Self::catch_up(view, entry, stream, key, *cursor, head).await?;
                size += batch.as_ref().map_or(0, Batch::size);
                found.push(batch.map(Ok));
                continue;
            }
            // Only this says why.
            found.push(Some(Err(match (entry.authorize)(view, key).await {
                Err(why @ Error::Failure(_)) => why,
                Err(e) => return Err(e),
                Ok(()) => Error::not_found(),
            })));
        }
        let anew: Vec<usize> = (0..found.len()).filter(|at| found[*at].is_none()).collect();
        if !anew.is_empty() {
            let keys: Vec<String> = anew.iter().map(|at| keys[*at].clone()).collect();
            let all = (entry.snapshots)(view, &keys).await?;
            for (at, data) in anew.into_iter().zip(all) {
                let stream = &wanted[at].0;
                found[at] = Some(Batch::anew(stream, head(stream), data));
            }
        }
        Ok(found.into_iter().flatten().collect())
    }

    /// The events after the last one that the client has. `None` if it is new here, or if part
    /// of the history is gone. Then it starts over from now.
    async fn catch_up(
        view: &mut View,
        entry: &StreamEntry,
        stream: &str,
        key: &str,
        cursor: Option<i64>,
        head: i64,
    ) -> Result<Option<Batch>> {
        let after = cursor.filter(|c| (0..=head).contains(c) && head - c <= MAX_REPLAY);
        let Some(after) = after else {
            return Ok(None);
        };
        let events = match after == head {
            true => Vec::new(),
            false => match since(view.db(), stream, after, head).await? {
                Some(events) => events,
                None => return Ok(None),
            },
        };
        let data = match events.is_empty() {
            true => Vec::new(),
            false => (entry.hydrate)(view, key, &events).await?,
        };
        let cursor = after + events.len() as i64;
        let mut frames = Vec::with_capacity(events.len());
        for (event, data) in events.into_iter().zip(data) {
            frames.push(serde_json::to_string(&Server::Event {
                stream: stream.into(),
                seq: event.seq,
                kind: event.kind,
                data,
            })?);
        }
        Ok(Some(Batch {
            frames,
            cursor,
            more: cursor < head,
        }))
    }

    async fn close(&mut self, stream: String, error: Error) -> anyhow::Result<()> {
        self.subscriptions.remove(&stream);
        self.place.subscriptions(self.subscriptions.len());
        let error = self.unless_signed_out(error).await?;
        self.send(&Server::Closed { stream, error }).await
    }

    /// Ends the connection if the session is over. Otherwise it is a failure
    /// to report.
    async fn unless_signed_out(&mut self, error: Error) -> anyhow::Result<aulora_api::Failure> {
        let reason = error.over();
        let failure = error.into_failure();
        if failure.code == Code::SignInRequired {
            self.send(&Server::SignInRequired { reason }).await?;
            anyhow::bail!("the session is over");
        }
        Ok(failure)
    }

    async fn send(&mut self, frame: &Server) -> anyhow::Result<()> {
        self.send_by(frame, Instant::now() + WRITE).await
    }

    async fn send_by(&mut self, frame: &Server, deadline: Instant) -> anyhow::Result<()> {
        self.send_text(serde_json::to_string(frame)?, deadline)
            .await
    }

    async fn send_text(&mut self, text: String, deadline: Instant) -> anyhow::Result<()> {
        anyhow::ensure!(
            text.len() <= MAX_SERVER_FRAME,
            "a frame is too large to send"
        );
        self.write(Message::Text(text.into()), deadline).await
    }

    async fn write(&mut self, message: Message, deadline: Instant) -> anyhow::Result<()> {
        let mut write = std::pin::pin!(self.ws.send(message));
        // `timeout_at` alone polls the write once more even after the deadline.
        let guarded = std::future::poll_fn(|cx| {
            if Instant::now() >= deadline {
                return Poll::Ready(Err(anyhow::anyhow!("the write took too long")));
            }
            write.as_mut().poll(cx).map_err(anyhow::Error::from)
        });
        timeout_at(deadline, guarded).await?
    }
}

/// The prefix and the key of a stream.
fn split(stream: &str) -> (&str, &str) {
    stream.split_once(':').unwrap_or((stream, ""))
}

/// The last event of each of these streams. One without events isn't among them.
async fn heads(db: &mut PgConnection, streams: Vec<&str>) -> Result<HashMap<String, i64>> {
    let heads: Vec<(String, i64)> =
        sqlx::query_as("SELECT stream, head FROM stream_heads WHERE stream = ANY($1)")
            .bind(streams)
            .fetch_all(db)
            .await?;
    Ok(heads.into_iter().collect())
}

/// The next events, or `None` if any of them is gone.
async fn since(
    db: &mut PgConnection,
    stream: &str,
    after: i64,
    head: i64,
) -> Result<Option<Vec<Event>>> {
    let rows = sqlx::query_as::<_, (i64, String, Value)>(
        "SELECT seq, kind, data FROM stream_events WHERE stream = $1 AND seq > $2
         ORDER BY seq LIMIT $3",
    )
    .bind(stream)
    .bind(after)
    .bind(BATCH)
    .fetch_all(db)
    .await?;
    let whole = rows.len() as i64 == (head - after).min(BATCH)
        && rows.iter().zip(after + 1..).all(|(row, seq)| row.0 == seq);
    let events = rows
        .into_iter()
        .map(|(seq, kind, data)| Event { seq, kind, data });
    Ok(whole.then(|| events.collect()))
}
