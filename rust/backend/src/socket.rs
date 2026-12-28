//! One socket for each signed-in device. It carries every subscription.
//!
//! **Revocation.** Each batch is authorized in the snapshot that it was read
//! from, and must be written within [`WRITE`] of the moment before that
//! snapshot was taken. A batch that didn't see a revocation therefore began
//! before it, and its last byte leaves less than `WRITE` after it. A revoking
//! command answers only after the longer [`SETTLE`](crate::SETTLE). This
//! assumes that no process is paused between its deadline check and the write
//! for longer than the difference.
//!
//! That answer waits beside the loop, not in it, so whoever sent the command
//! goes on hearing from everyone else. Answers can therefore overtake each
//! other. Clients match them by the ID of the operation.
//!
//! **Catching up.** A stream sends one batch at a time, and then everything else gets its
//! turn: commands, other streams and answers. So a long absence in one channel holds up
//! nothing. A stream that is too far behind starts over from now.
use crate::{
    Caller, Error, Result, State, View, command, hub::Wake, module::Event, people::Connection,
    usage::Place,
};
use aulora_api::{Client, Code, Id, MAX_LARGE_FRAME, MAX_SERVER_FRAME, Server};
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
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
/// Whoever has missed more events than this gets a snapshot, as if they were gone. Reading
/// them all would take longer, and few of them still say something.
const MAX_REPLAY: i64 = 5_000;
/// So many answers of revoking commands may wait. With more, the socket reads
/// nothing until one has left. Everything else goes on.
const MAX_HELD: usize = 16;
const SIGNALS_PER_SECOND: u32 = 20;

pub(crate) fn upgrade(
    ws: WebSocketUpgrade,
    state: State,
    caller: Caller,
    place: Place,
) -> Response {
    ws.max_message_size(MAX_LARGE_FRAME)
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

struct Batch {
    frames: Vec<Server>,
    cursor: i64,
    more: bool,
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
                    self.heard = Instant::now();
                    match input {
                        Some(Ok(Message::Text(text))) => self.input(&text).await?,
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
                    if let Some(stream) = self.behind.pop_front() {
                        self.pull(&stream).await?;
                    }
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
                    Wake::Stream(_) | Wake::Released(_) | Wake::Signal { .. } => {}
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
            for stream in dirty.streams {
                self.pull(&stream).await?;
            }
        }
        for wake in dirty.signals {
            self.pass_on(&wake).await?;
        }
        Ok(())
    }

    /// Checks the session and every subscription in one transaction. A device follows up to
    /// some hundred streams, and mostly nothing has changed in any of them. Only one that is
    /// refused, or that has news, is asked by itself, and that closes it or sends the news.
    async fn check_all(&mut self) -> anyhow::Result<()> {
        let streams: Vec<String> = self.subscriptions.keys().cloned().collect();
        let proven = Instant::now();
        let found = match Self::examine(&self.state, &self.caller, &streams).await {
            Ok(found) => found,
            Err(e) => {
                // Also without subscriptions, a revoked session must end.
                self.unless_signed_out(e).await?;
                // Something else is wrong, perhaps with only one of them.
                for stream in &streams {
                    self.pull(stream).await?;
                }
                return Ok(());
            }
        };
        for (stream, (is_allowed, head)) in streams.iter().zip(found) {
            let Some(subscription) = self.subscriptions.get_mut(stream) else {
                continue;
            };
            if is_allowed && subscription.cursor == Some(head) {
                subscription.proven = proven;
            } else if !is_allowed || !self.behind.contains(stream) {
                self.pull(stream).await?;
            }
        }
        Ok(())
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
        let heads: Vec<(String, i64)> =
            sqlx::query_as("SELECT stream, head FROM stream_heads WHERE stream = ANY($1)")
                .bind(streams)
                .fetch_all(view.db())
                .await?;
        let heads: HashMap<String, i64> = heads.into_iter().collect();
        let mut kinds: BTreeMap<&str, (Vec<usize>, Vec<String>)> = BTreeMap::new();
        for (at, stream) in streams.iter().enumerate() {
            let (prefix, key) = stream.split_once(':').unwrap_or((stream, ""));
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

    async fn input(&mut self, text: &str) -> anyhow::Result<()> {
        if !command::fits(&self.state, text.as_bytes()) {
            let op = command::head(text.as_bytes()).and_then(|head| Id::new(head["op"].as_str()?));
            return match op {
                Some(op) => self.answer(op, Err(Error::too_large()), None).await,
                None => self.send(&Server::Invalid).await,
            };
        }
        let Ok(frame) = serde_json::from_str::<Client>(text) else {
            return self.send(&Server::Invalid).await;
        };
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
                if self.subscriptions.len() >= MAX_SUBSCRIPTIONS
                    && !self.subscriptions.contains_key(&stream)
                {
                    let error = Error::invalid("Too many subscriptions on one connection.");
                    return self.close(stream, error).await;
                }
                let subscription = Subscription {
                    cursor,
                    proven: Instant::now(),
                    announce: true,
                };
                self.subscriptions.insert(stream.clone(), subscription);
                if !self.place.subscriptions(self.subscriptions.len()) {
                    let error = Error::rate_limited(TICK.as_millis() as u64);
                    return self.close(stream, error).await;
                }
                self.pull(&stream).await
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
        self.unless_signed_out(Error::sign_in()).await.map(drop)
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

    // These two borrow the parts and not the peer, because a socket can't be
    // shared between threads.
    async fn prove(state: &State, caller: &Caller, stream: &str) -> Result<()> {
        let (entry, key) = state.registry().stream(stream)?;
        let mut view = View::open(state, caller).await?;
        (entry.authorize)(&mut view, key).await
    }

    /// Sends the next batch of one stream, and puts it in line if there is more.
    async fn pull(&mut self, stream: &str) -> anyhow::Result<()> {
        let Some(subscription) = self.subscriptions.get(stream) else {
            return Ok(());
        };
        let proven = Instant::now();
        let (cursor, announce) = (subscription.cursor, subscription.announce);
        let batch = match Self::read(&self.state, &self.caller, stream, cursor).await {
            Ok(batch) => batch,
            Err(e) => return self.close(stream.into(), e).await,
        };
        for frame in &batch.frames {
            self.send_by(frame, proven + WRITE).await?;
        }
        if announce && !batch.more {
            let ready = Server::Ready {
                stream: stream.into(),
                cursor: batch.cursor,
            };
            self.send_by(&ready, proven + WRITE).await?;
        }
        let subscription = Subscription {
            cursor: Some(batch.cursor),
            proven,
            announce: announce && batch.more,
        };
        self.subscriptions.insert(stream.into(), subscription);
        if batch.more && !self.behind.iter().any(|one| one == stream) {
            self.behind.push_back(stream.into());
        }
        Ok(())
    }

    async fn read(
        state: &State,
        caller: &Caller,
        stream: &str,
        cursor: Option<i64>,
    ) -> Result<Batch> {
        let (entry, key) = state.registry().stream(stream)?;
        let mut view = View::open(state, caller).await?;
        (entry.authorize)(&mut view, key).await?;
        let head = sqlx::query_scalar::<_, i64>("SELECT head FROM stream_heads WHERE stream = $1")
            .bind(stream)
            .fetch_optional(view.db())
            .await?
            .unwrap_or(0);
        if let Some(after) = cursor.filter(|c| (0..=head).contains(c) && head - c <= MAX_REPLAY)
            && let Some(events) = since(view.db(), stream, after, head).await?
        {
            let data = match events.is_empty() {
                true => Vec::new(),
                false => (entry.hydrate)(&mut view, key, &events).await?,
            };
            let cursor = after + events.len() as i64;
            let frames = events
                .into_iter()
                .zip(data)
                .map(|(event, data)| Server::Event {
                    stream: stream.into(),
                    seq: event.seq,
                    kind: event.kind,
                    data,
                });
            return Ok(Batch {
                frames: frames.collect(),
                cursor,
                more: cursor < head,
            });
        }
        // New here, or part of the history is gone. Start over from now.
        let data = (entry.snapshot)(&mut view, key).await?;
        Ok(Batch {
            frames: vec![Server::Snapshot {
                stream: stream.into(),
                head,
                data,
            }],
            cursor: head,
            more: false,
        })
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
        let failure = error.into_failure();
        if failure.code == Code::SignInRequired {
            self.send(&Server::SignInRequired).await?;
            anyhow::bail!("the session is over");
        }
        Ok(failure)
    }

    async fn send(&mut self, frame: &Server) -> anyhow::Result<()> {
        self.send_by(frame, Instant::now() + WRITE).await
    }

    async fn send_by(&mut self, frame: &Server, deadline: Instant) -> anyhow::Result<()> {
        let text = serde_json::to_string(frame)?;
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
