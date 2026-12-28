//! Sends the person's own voice to the transcriber, which returns text to the
//! server. The server itself never gets the sound.
//!
//! The engine decides when: it makes a [`Dictation`] only once the notice has
//! stood and while the person hasn't kept themselves out, and opens it only while
//! their microphone is on. The protocol is that of 1.x: a ticket first, then
//! 100 ms frames of 16 kHz PCM once the transcriber is ready.

use std::{
    collections::VecDeque,
    hash::{BuildHasher, Hasher, RandomState},
    io,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::Notify,
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{
        Bytes, Message,
        http::Uri,
        protocol::{CloseFrame, WebSocketConfig},
    },
};

use crate::{
    audio::AudioSink,
    control::{AudioTicket, Refusal},
};

/// 100 ms at 16 kHz, two bytes a sample.
const FRAME_BYTES: usize = 3_200;
/// How many frames wait for a connection, two seconds of sound. Older ones are
/// dropped.
const WAITING: usize = 20;
const END: &str = r#"{"type":"end"}"#;
/// How long a ticket and a connection may take together, or one frame.
const ATTEMPT: Duration = Duration::from_secs(10);
const GOODBYE: Duration = Duration::from_secs(2);
/// A connection that lasted this long forgives the failures before it.
const HEALTHY: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(10);
/// Without any answer for this long, the connection is gone.
const SILENCE: Duration = Duration::from_secs(30);
const MAX_FAILURES: u32 = 8;
const MAX_CONFLICTS: u32 = 4;

/// What becomes of the person's own voice while their call is transcribed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranscriberState {
    /// Nothing is sent: there is no transcript, or its notice hasn't stood yet.
    #[default]
    Off,
    /// The person keeps their voice out of it.
    KeptOut,
    Connecting,
    /// What they say is sent while their microphone is on.
    Ready,
    /// What they say now gets lost, but for the last two seconds.
    Reconnecting,
    /// Nothing is sent until they ask for it again.
    Stopped(StoppedBecause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedBecause {
    /// Their voice comes from another device. Turning the microphone on takes it
    /// back.
    Elsewhere,
    /// The transcriber has no speech model.
    NoModel,
    /// The transcriber doesn't understand what we send.
    Rejected,
    Unreachable,
    /// This app can't, because the system has the microphone, as on phones.
    Unsupported,
}

/// Bytes to the transcriber and back.
pub trait Pipe: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Pipe for T {}

pub trait Dial: Send + Sync {
    /// Connects to the host of `url`. TLS and everything above it come later.
    fn dial(&self, url: &str) -> BoxFuture<'static, io::Result<Box<dyn Pipe>>>;
}

/// Over the network, without a proxy, as the calls themselves.
pub struct Direct;

impl Dial for Direct {
    fn dial(&self, url: &str) -> BoxFuture<'static, io::Result<Box<dyn Pipe>>> {
        let url = url.parse::<Uri>();
        Box::pin(async move {
            let url = url.map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
            let host = url.host().unwrap_or_default().trim_matches(['[', ']']);
            let usual = match url.scheme_str() {
                Some("wss") => 443,
                _ => 80,
            };
            let port = url.port_u16().unwrap_or(usual);
            let stream = TcpStream::connect((host, port)).await?;
            // Frames are small and shouldn't wait for each other.
            stream.set_nodelay(true)?;
            Ok(Box::new(stream) as Box<dyn Pipe>)
        })
    }
}

#[derive(Default)]
struct Waiting {
    /// The microphone is on. While it isn't, nothing gets in, and what waited is
    /// thrown away.
    open: bool,
    over: bool,
    /// The person asked for another attempt.
    again: bool,
    /// Counts how often the microphone was turned on.
    turns: u64,
    partial: Vec<u8>,
    frames: VecDeque<Vec<u8>>,
}

impl Waiting {
    fn forget(&mut self) {
        self.partial.clear();
        self.frames.clear();
    }
}

/// Sound between the microphone's thread and the connection. A frame leaves it
/// once, so nothing can be sent twice.
#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    changed: Notify,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Waiting)) {
        change(&mut self.lock());
        self.changed.notify_waiters();
    }

    async fn wait<T>(&self, mut look: impl FnMut(&mut Waiting) -> Option<T>) -> T {
        loop {
            // Made before looking, so that no change in between is missed.
            let changed = self.changed.notified();
            let found = look(&mut self.lock());
            if let Some(found) = found {
                return found;
            }
            changed.await;
        }
    }

    async fn over(&self) {
        self.wait(|waiting| waiting.over.then_some(())).await;
    }

    async fn frame(&self) -> Vec<u8> {
        self.wait(|waiting| waiting.frames.pop_front()).await
    }

    /// Waits until the microphone is on. `false` if it is over.
    async fn open(&self) -> bool {
        self.wait(|waiting| (waiting.over || waiting.open).then_some(!waiting.over))
            .await
    }

    /// Waits until the person wants another attempt. `false` if it is over.
    async fn again(&self, by_microphone: bool) -> bool {
        let turns = {
            let mut waiting = self.lock();
            waiting.again = false;
            waiting.turns
        };
        self.wait(|waiting| {
            let asked = waiting.again || by_microphone && waiting.turns != turns;
            if asked {
                // From while nobody was listening.
                waiting.forget();
            }
            (waiting.over || asked).then_some(!waiting.over)
        })
        .await
    }
}

/// Takes the microphone's 10 ms frames at 48 kHz.
impl AudioSink for Queue {
    fn push(&self, frame: &[i16]) {
        let mut waiting = self.lock();
        if waiting.over || !waiting.open {
            return;
        }
        // The mean of three samples, as in 1.x.
        for three in frame.as_chunks::<3>().0 {
            let sum: i32 = three.iter().map(|sample| i32::from(*sample)).sum();
            let mean = (sum / 3) as i16;
            waiting.partial.extend_from_slice(&mean.to_le_bytes());
        }
        if waiting.partial.len() < FRAME_BYTES {
            return;
        }
        let full = std::mem::take(&mut waiting.partial);
        waiting.frames.push_back(full);
        if waiting.frames.len() > WAITING {
            waiting.frames.pop_front();
        }
        drop(waiting);
        self.changed.notify_waiters();
    }
}

/// One transcript's stream of the person's voice. It starts closed. Dropping it
/// throws away what waits, says goodbye and never sends again.
pub struct Dictation(Arc<Queue>);

impl Dictation {
    /// `ticket` is asked for each connection, and `tell` hears every change.
    pub fn start(
        dial: Arc<dyn Dial>,
        ticket: impl Fn() -> Ticket + Send + Sync + 'static,
        tell: impl Fn(TranscriberState) + Send + Sync + 'static,
    ) -> Self {
        let queue = Arc::new(Queue::default());
        let line = Line {
            queue: Arc::clone(&queue),
            dial,
            ticket: Box::new(ticket),
            tell: Box::new(tell),
        };
        tokio::spawn(line.run());
        Self(queue)
    }

    /// Where the microphone's thread puts the sound.
    pub fn sink(&self) -> Arc<dyn AudioSink> {
        Arc::clone(&self.0) as Arc<dyn AudioSink>
    }

    /// Whether the person can be heard now. Closing counts at once.
    pub fn set_open(&self, open: bool) {
        if self.0.lock().open == open {
            return;
        }
        self.0.change(|waiting| {
            waiting.open = open;
            waiting.turns += u64::from(open);
            waiting.forget();
        });
    }

    /// Tries again after [`TranscriberState::Stopped`].
    pub fn again(&self) {
        self.0.change(|waiting| waiting.again = true);
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.0.change(|waiting| {
            waiting.over = true;
            waiting.forget();
        });
    }
}

type Ticket = BoxFuture<'static, Result<AudioTicket, Refusal>>;
type Socket = WebSocketStream<MaybeTlsStream<Box<dyn Pipe>>>;

/// Why a connection ended or never came up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Nothing is wanted any more.
    Over,
    /// Nobody spoke for a minute.
    Idle,
    Lost,
    /// Too many streams, which can mean that two devices take turns.
    Conflict,
    /// The transcript ended, or the person isn't in the call any more.
    Finished,
    KeptOut,
    Stop(StoppedBecause),
}

fn reason(frame: Option<CloseFrame>) -> End {
    let code: u16 = frame.map_or(1006, |frame| frame.code.into());
    match code {
        1000 => End::Idle,
        4400 => End::Stop(StoppedBecause::Rejected),
        // A newer connection took over. Coming back by ourselves would throw that
        // one out, and the two would never stop.
        4410 => End::Stop(StoppedBecause::Elsewhere),
        4411 => End::Finished,
        4429 => End::Conflict,
        4503 => End::Stop(StoppedBecause::NoModel),
        _ => End::Lost,
    }
}

fn lost(error: impl std::fmt::Display) -> End {
    log::warn!("no connection to the transcriber: {error}");
    End::Lost
}

/// One second, doubled up to 30, and then half of it to all of it, so that many
/// clients don't come back together.
fn pause(failures: u32) -> Duration {
    let full = 1_000_u64 << failures.saturating_sub(1).min(5);
    let half = full.min(30_000) / 2;
    let chance = RandomState::new().build_hasher().finish();
    Duration::from_millis(half + chance % half)
}

struct Line {
    queue: Arc<Queue>,
    dial: Arc<dyn Dial>,
    ticket: Box<dyn Fn() -> Ticket + Send + Sync>,
    tell: Box<dyn Fn(TranscriberState) + Send + Sync>,
}

impl Line {
    async fn run(self) {
        let (mut failures, mut conflicts) = (0, 0);
        loop {
            // Connects only for someone who can be heard.
            if !self.queue.lock().open {
                (self.tell)(TranscriberState::Ready);
            }
            if !self.queue.open().await {
                return;
            }
            (self.tell)(match failures {
                0 => TranscriberState::Connecting,
                _ => TranscriberState::Reconnecting,
            });
            let (end, lasted) = self.connection().await;
            if lasted >= HEALTHY {
                (failures, conflicts) = (0, 0);
            }
            let stop = match end {
                End::Over => return,
                End::Finished | End::KeptOut => {
                    self.queue.change(|waiting| waiting.over = true);
                    (self.tell)(match end {
                        End::KeptOut => TranscriberState::KeptOut,
                        _ => TranscriberState::Off,
                    });
                    return;
                }
                End::Idle if lasted >= HEALTHY => continue,
                End::Conflict => {
                    conflicts += 1;
                    (conflicts > MAX_CONFLICTS).then_some(StoppedBecause::Elsewhere)
                }
                End::Stop(why) => Some(why),
                End::Idle | End::Lost => None,
            };
            failures += 1;
            let stop = stop.or((failures > MAX_FAILURES).then_some(StoppedBecause::Unreachable));
            if let Some(why) = stop {
                (self.tell)(TranscriberState::Stopped(why));
                if !self.queue.again(why == StoppedBecause::Elsewhere).await {
                    return;
                }
                (failures, conflicts) = (0, 0);
                continue;
            }
            (self.tell)(TranscriberState::Reconnecting);
            tokio::select! {
                () = self.queue.over() => return,
                () = tokio::time::sleep(pause(failures)) => {}
            }
        }
    }

    /// One connection from its ticket to its end, and how long it was ready.
    async fn connection(&self) -> (End, Duration) {
        let opened = tokio::select! {
            biased;
            () = self.queue.over() => Err(End::Over),
            opened = timeout(ATTEMPT, self.connect()) => {
                opened.unwrap_or_else(|_| Err(lost("no answer in time")))
            }
        };
        let mut socket = match opened {
            Ok(socket) => socket,
            Err(end) => return (end, Duration::ZERO),
        };
        (self.tell)(TranscriberState::Ready);
        let since = Instant::now();
        let end = self.send(&mut socket).await;
        let lasted = since.elapsed();
        let goodbye = async {
            if end == End::Over {
                // It writes down what it already has.
                let _ = socket.send(Message::text(END)).await;
            }
            let _ = socket.close(None).await;
        };
        let _ = timeout(GOODBYE, goodbye).await;
        (end, lasted)
    }

    async fn connect(&self) -> Result<Socket, End> {
        let ticket = (self.ticket)().await.map_err(|refusal| match refusal {
            Refusal::Forbidden => End::KeptOut,
            Refusal::Ended => End::Finished,
            _ => lost(refusal),
        })?;
        let pipe = self.dial.dial(&ticket.url).await.map_err(lost)?;
        // It only ever says that it is ready.
        let small = Some(64 * 1024);
        let config = WebSocketConfig::default()
            .max_message_size(small)
            .max_frame_size(small);
        let (mut socket, _) = client_async_tls_with_config(ticket.url, pipe, Some(config), None)
            .await
            .map_err(lost)?;
        let hello = serde_json::json!({ "type": "auth", "token": ticket.token });
        socket
            .send(Message::text(hello.to_string()))
            .await
            .map_err(lost)?;
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) if is_ready(&text) => return Ok(socket),
                Some(Ok(Message::Close(frame))) => return Err(reason(frame)),
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(lost(error)),
                None => return Err(End::Lost),
            }
        }
    }

    async fn send(&self, socket: &mut Socket) -> End {
        let mut ping = tokio::time::interval_at(Instant::now() + PING, PING);
        let mut heard = Instant::now();
        loop {
            let message = tokio::select! {
                biased;
                () = self.queue.over() => return End::Over,
                message = socket.next() => match message {
                    Some(Ok(Message::Close(frame))) => return reason(frame),
                    Some(Ok(_)) => {
                        heard = Instant::now();
                        continue;
                    }
                    Some(Err(error)) => return lost(error),
                    None => return End::Lost,
                },
                frame = self.queue.frame() => Message::binary(frame),
                _ = ping.tick() => {
                    if heard.elapsed() > SILENCE {
                        return lost("it went silent");
                    }
                    Message::Ping(Bytes::new())
                }
            };
            let sent = tokio::select! {
                biased;
                () = self.queue.over() => return End::Over,
                sent = timeout(ATTEMPT, socket.send(message)) => sent,
            };
            match sent {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return lost(error),
                Err(_) => return lost("it takes no more"),
            }
        }
    }
}

fn is_ready(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|answer| answer["type"] == "ready")
}

#[cfg(test)]
pub(crate) mod stand_in;
#[cfg(test)]
mod tests;
