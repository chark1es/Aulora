//! One background thread for everything that can take a while: requests, live
//! connections, pauses, and the saved sign-ins. It carries out what
//! [`Accounts`](crate::Accounts) decides, and hands what happened to the app's main thread.
//!
//! An app passes in what differs between systems: a [`Vault`], a [`Trust`], and how to wake
//! its main thread.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    process::abort,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::Duration,
};

use aulora_api::Id;
use aulora_api_client::{Gate, Origin, check};
use rustls::crypto::CryptoProvider;
use tokio::{
    runtime::Runtime,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
    task::{AbortHandle, LocalSet, spawn_local},
    time::sleep,
};

use crate::{
    Do, Event, Left, Notes, Saved, Timer, Unopened, left,
    net::{End, Hold, Server, Trust},
};

/// The thread's name, as the system shows it.
pub const THREAD: &str = "network";

/// How many bytes of one server's frames may wait for the main thread. A server that sends more
/// than the app can take loses its connection. The next one goes on from the last event that
/// the app has seen, so nothing is lost. No server that is well comes near it.
const MOST_WAITING: usize = 64 * 1024 * 1024;

/// Where the sign-ins rest between two runs of the app. Only the thread uses it, so it may
/// take its time.
pub trait Vault {
    /// Nothing saved is an empty [`Saved`], and no error.
    fn read(&mut self) -> Result<Saved, Unopened>;
    /// False if these sign-ins last only until the app ends. Never writes anything in the
    /// clear.
    fn write(&mut self, saved: &Saved) -> bool;
    /// Whether the sign-in with this session is still there, as far as this knows. A write that
    /// failed can have left all of them, or none.
    fn has(&self, session: &Id) -> bool;
    /// Where it stands who has left. It has to be the folder of [`Net::noting`].
    fn left(&self) -> Option<&Left> {
        None
    }
}

/// The main thread's end.
pub struct Net {
    orders: UnboundedSender<Do>,
    events: Receiver<Posted>,
    posted: Arc<AtomicBool>,
    left: Option<(Left, Notes)>,
    holds: Arc<watch::Sender<BTreeSet<u64>>>,
}

/// An event on its way to the main thread.
type Posted = (Event, Option<Held>);

/// Counts as waiting until the main thread takes it.
struct Held {
    waiting: Arc<AtomicUsize>,
    size: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.waiting.fetch_sub(self.size, SeqCst);
    }
}

impl Net {
    /// `version` is what a server's minimum is compared with, and `agent` names the app.
    /// `vault` and `trust` run on the new thread.
    ///
    /// `wake` is called there too. It asks the main thread to call [`Net::events`] soon, and
    /// returns false if it couldn't. It has to return at once.
    pub fn start<V: Vault, T: Trust + 'static>(
        version: &'static str,
        agent: String,
        vault: impl FnOnce() -> V + Send + 'static,
        trust: fn(&CryptoProvider) -> T,
        wake: impl Fn() -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (orders, received) = unbounded_channel();
        let (sender, events) = channel();
        let posted = Arc::<AtomicBool>::default();
        let holds = Arc::new(watch::Sender::new(BTreeSet::new()));
        let held = holds.clone();
        let desk = Desk {
            events: sender,
            posted: posted.clone(),
            wake: Box::new(wake),
        };
        thread::Builder::new().name(THREAD.into()).spawn(move || {
            // Without this thread nothing ever happens again, so a crash that the system
            // reports is better than an app that hangs.
            let ran = catch_unwind(AssertUnwindSafe(|| {
                let worker = Worker {
                    version,
                    agent,
                    desk: Rc::new(desk),
                    vault: vault(),
                    trust,
                    servers: BTreeMap::new(),
                    sockets: BTreeMap::new(),
                    timers: BTreeMap::new(),
                    holds: held,
                };
                run(&runtime, worker, received);
            }));
            if ran.is_err() {
                abort();
            }
        })?;
        Ok(Self {
            orders,
            events,
            posted,
            left: None,
            holds,
        })
    }

    /// From now on this connection begins to send nothing more, also of what it was given before. It
    /// counts at once, and not in the order of [`Net::order`]. What is half sent already goes on.
    /// Then [`Do::Close`] drops the rest, or [`Net::release`] lets it go.
    pub fn hold(&self, socket: u64) {
        self.holds.send_if_modified(|all| all.insert(socket));
    }

    /// The connection goes on with what has waited, in its order.
    pub fn release(&self, socket: u64) {
        self.holds.send_if_modified(|all| all.remove(&socket));
    }

    /// Writes down who leaves before the vault hears of it, for the next start. The vault needs the
    /// same folder. Nobody waits for that disk, and [`Event::Saved`] says when it is done.
    #[must_use]
    pub fn noting(self, left: Left, notes: Notes) -> Self {
        Self {
            left: Some((left, notes)),
            ..self
        }
    }

    /// Everything but [`Do::Browse`], which the main thread does itself.
    pub fn order(&self, order: Do) {
        match (&self.left, order) {
            (Some((left, notes)), order @ (Do::Recall | Do::Keep { .. })) => {
                let (left, orders) = (left.clone(), self.orders.clone());
                notes.run(move || {
                    left.note_order(&order);
                    let _ = orders.send(order);
                });
            }
            // The thread lives as long as this.
            (_, order) => drop(self.orders.send(order)),
        }
    }

    /// What happened since the last call, in order.
    pub fn events(&self) -> Vec<Event> {
        // First, so that whatever comes from now on wakes the main thread again.
        self.posted.store(false, SeqCst);
        self.events.try_iter().map(|(event, _)| event).collect()
    }

    /// The same, but not more than this many, and whether others may wait. Then nobody wakes the
    /// main thread for them: it has to ask again by itself, and can do something else before.
    pub fn some_events(&self, most: usize) -> (Vec<Event>, bool) {
        self.posted.store(false, SeqCst);
        let events = self.events.try_iter().map(|(event, _)| event);
        let events: Vec<_> = events.take(most).collect();
        // If the other thread was quicker, it has just woken the main thread for them.
        let more = events.len() == most && !self.posted.swap(true, SeqCst);
        (events, more)
    }
}

/// The background thread's end.
struct Desk {
    events: Sender<Posted>,
    /// Whether the main thread already knows that there is something.
    posted: Arc<AtomicBool>,
    wake: Box<dyn Fn() -> bool + Send>,
}

impl Desk {
    fn tell(&self, event: Event) {
        self.post((event, None));
    }

    /// A frame of a connection for which so many bytes are `waiting`. False if that is too much.
    fn received(&self, event: Event, size: usize, waiting: &Arc<AtomicUsize>) -> bool {
        let before = waiting.fetch_add(size, SeqCst);
        let waiting = waiting.clone();
        self.post((event, Some(Held { waiting, size })));
        before + size <= MOST_WAITING
    }

    fn post(&self, posted: Posted) {
        if self.events.send(posted).is_err() || self.posted.swap(true, SeqCst) {
            return;
        }
        if !(self.wake)() {
            self.posted.store(false, SeqCst);
        }
    }
}

/// An event that has to come whatever happens, or an account would wait for ever. This is
/// what the app hears if the work for it breaks off.
struct Owed {
    desk: Rc<Desk>,
    event: Option<Event>,
}

impl Owed {
    /// This happened instead.
    fn pay(mut self, event: Event) {
        self.event = Some(event);
    }

    fn cancel(mut self) {
        self.event = None;
    }
}

impl Drop for Owed {
    fn drop(&mut self) {
        if let Some(event) = self.event.take() {
            self.desk.tell(event);
        }
    }
}

fn run<V: Vault, T: Trust + 'static>(
    runtime: &Runtime,
    worker: Worker<V, T>,
    orders: UnboundedReceiver<Do>,
) {
    LocalSet::new().block_on(runtime, worker.serve(orders));
}

/// A live connection. Dropping it closes that at once: nothing that still waits leaves any more. What
/// has to arrive all the same is sent again over the next one.
struct Line {
    frames: UnboundedSender<String>,
    _open: oneshot::Sender<()>,
}

struct Worker<V, T> {
    version: &'static str,
    agent: String,
    desk: Rc<Desk>,
    vault: V,
    trust: fn(&CryptoProvider) -> T,
    /// By origin. Each has connections that later requests use again.
    servers: BTreeMap<String, Rc<Server>>,
    sockets: BTreeMap<u64, Line>,
    timers: BTreeMap<Timer, AbortHandle>,
    /// See [`Net::hold`].
    holds: Arc<watch::Sender<BTreeSet<u64>>>,
}

impl<V: Vault, T: Trust + 'static> Worker<V, T> {
    async fn serve(mut self, mut orders: UnboundedReceiver<Do>) {
        while let Some(order) = orders.recv().await {
            self.carry_out(order);
        }
    }

    fn owe(&self, event: Event) -> Owed {
        Owed {
            desk: self.desk.clone(),
            event: Some(event),
        }
    }

    fn server(&mut self, origin: &Origin) -> Option<Rc<Server>> {
        if let Some(server) = self.servers.get(origin.as_str()) {
            return Some(server.clone());
        }
        let server = Rc::new(Server::new(origin.clone(), &self.agent, self.trust)?);
        self.servers
            .insert(origin.as_str().to_owned(), server.clone());
        Some(server)
    }

    fn carry_out(&mut self, order: Do) {
        let desk = self.desk.clone();
        match order {
            // Neither takes longer than the system's key store does, and nothing else
            // should happen before it is done.
            Do::Recall => desk.tell(Event::Recalled(left::recall(&mut self.vault))),
            Do::Keep {
                ticket,
                saved,
                gone,
            } => {
                let (kept, gone) = left::keep(&mut self.vault, &saved, &gone);
                desk.tell(Event::Saved { ticket, kept, gone });
            }
            Do::Check { ticket, origin } => {
                let server = self.server(&origin);
                let version = self.version;
                let owed = self.owe(Event::Checked {
                    ticket,
                    gate: Gate::Offline,
                    refused: None,
                });
                spawn_local(async move {
                    let Some(server) = server else {
                        return drop(owed);
                    };
                    let gate = check(&*server, version).await;
                    owed.pay(Event::Checked {
                        ticket,
                        gate,
                        refused: server.refused(),
                    });
                });
            }
            Do::Send {
                ticket,
                origin,
                token,
                ask,
            } => {
                let server = self.server(&origin);
                let owed = self.owe(Event::Replied {
                    ticket,
                    reply: None,
                    refused: None,
                });
                spawn_local(async move {
                    let Some(server) = server else {
                        return drop(owed);
                    };
                    let reply = server.ask(&ask, token.as_ref()).await;
                    // Asked in any case, so that an old reason isn't told later.
                    let refused = server.refused().filter(|_| reply.is_none());
                    owed.pay(Event::Replied {
                        ticket,
                        reply,
                        refused,
                    });
                });
            }
            Do::Put {
                ticket,
                origin,
                token,
                path,
                bytes,
            } => {
                let server = self.server(&origin);
                let owed = self.owe(Event::Replied {
                    ticket,
                    reply: None,
                    refused: None,
                });
                spawn_local(async move {
                    let Some(server) = server else {
                        return drop(owed);
                    };
                    let reply = server.put(&path, bytes, &token).await;
                    let refused = server.refused().filter(|_| reply.is_none());
                    owed.pay(Event::Replied {
                        ticket,
                        reply,
                        refused,
                    });
                });
            }
            Do::Fetch {
                ticket,
                origin,
                path,
                range,
            } => {
                let server = self.server(&origin);
                let owed = self.owe(Event::Fetched {
                    ticket,
                    status: 0,
                    bytes: None,
                });
                spawn_local(async move {
                    let Some(server) = server else {
                        return drop(owed);
                    };
                    if let Some((status, bytes)) = server.fetch(&path, range).await {
                        let bytes = Some(bytes);
                        owed.pay(Event::Fetched {
                            ticket,
                            status,
                            bytes,
                        });
                    }
                });
            }
            Do::Open {
                socket,
                origin,
                token,
            } => {
                let (frames, waiting) = unbounded_channel();
                let (open, closed) = oneshot::channel();
                let line = Line {
                    frames,
                    _open: open,
                };
                self.sockets.insert(socket, line);
                let server = self.server(&origin);
                let owed = self.owe(Event::Closed {
                    socket,
                    refused: None,
                });
                let holds = self.holds.clone();
                let hold = Hold {
                    all: holds.subscribe(),
                    socket,
                };
                spawn_local(async move {
                    let Some(server) = server else {
                        return drop(owed);
                    };
                    let held = Arc::default();
                    let received =
                        |frame, size| desk.received(Event::Received { socket, frame }, size, &held);
                    let end = server.live(&token, waiting, closed, hold, received).await;
                    // Nothing leaves through it any more, held or not.
                    holds.send_if_modified(|all| all.remove(&socket));
                    match end {
                        End::Asked => owed.cancel(),
                        End::Closed(refused) => owed.pay(Event::Closed { socket, refused }),
                        End::Unauthorized(reason) => {
                            owed.pay(Event::Unauthorized { socket, reason });
                        }
                    }
                });
            }
            Do::Frame { socket, text } => {
                if let Some(line) = self.sockets.get(&socket) {
                    // It says by itself when it has ended.
                    let _ = line.frames.send(text);
                }
            }
            Do::Close { socket } => {
                self.sockets.remove(&socket);
            }
            Do::Wake { timer, after } => {
                let woken = spawn_local(async move {
                    sleep(Duration::from_millis(after)).await;
                    desk.tell(Event::Woke(timer));
                });
                if let Some(earlier) = self.timers.insert(timer, woken.abort_handle()) {
                    earlier.abort();
                }
            }
            Do::Browse(_) => {}
        }
        self.sockets.retain(|_, line| !line.frames.is_closed());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        io::{Read as _, Write as _},
        net::TcpListener,
        sync::{atomic::AtomicUsize, mpsc::RecvTimeoutError},
        time::Instant,
    };

    use aulora_api_client::{Secret, sign_in::Method};
    use rustls::{
        DigitallySignedStruct, Error, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        pki_types::{CertificateDer, ServerName, UnixTime},
    };
    use tokio_tungstenite::tungstenite::{Message, accept_with_config, protocol::WebSocketConfig};

    use super::*;
    use crate::{Ask, Bytes, Refusal};

    /// Trusts nobody.
    #[derive(Debug)]
    pub(crate) struct Nobody;

    impl Trust for Nobody {
        fn refused(&self) -> Option<Refusal> {
            None
        }
    }

    impl ServerCertVerifier for Nobody {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, Error> {
            Err(Error::General("nobody".into()))
        }

        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            Err(Error::General("nobody".into()))
        }

        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            Err(Error::General("nobody".into()))
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            vec![SignatureScheme::ED25519]
        }
    }

    struct Empty;

    impl Vault for Empty {
        fn read(&mut self) -> Result<Saved, Unopened> {
            Ok(Saved::default())
        }

        fn write(&mut self, _: &Saved) -> bool {
            false
        }

        fn has(&self, _: &Id) -> bool {
            false
        }
    }

    fn start(wake: impl Fn() -> bool + Send + 'static) -> Net {
        Net::start("2.0.0", "test".into(), || Empty, |_| Nobody, wake).unwrap()
    }

    /// Waits for this many events, as an app does that is woken.
    fn wait(net: &Net, count: usize) -> Vec<Event> {
        let end = Instant::now() + Duration::from_secs(20);
        let mut events = Vec::new();
        while events.len() < count {
            assert!(Instant::now() < end, "only {} events", events.len());
            thread::sleep(Duration::from_millis(5));
            events.extend(net.events());
        }
        events
    }

    fn keep(ticket: u64) -> Do {
        let saved = Saved::default();
        let gone = vec![];
        Do::Keep {
            ticket,
            saved,
            gone,
        }
    }

    #[test]
    fn the_main_thread_is_woken_once_until_it_looks() {
        let wakes = Arc::<AtomicUsize>::default();
        let counted = wakes.clone();
        let net = start(move || {
            counted.fetch_add(1, SeqCst);
            true
        });
        let until = |count| {
            let end = Instant::now() + Duration::from_secs(20);
            while wakes.load(SeqCst) < count {
                assert!(Instant::now() < end, "nobody woke the main thread");
                thread::sleep(Duration::from_millis(5));
            }
        };
        net.order(Do::Recall);
        until(1);
        for ticket in 1..=5 {
            net.order(keep(ticket));
        }
        // A pause that ends after all of them.
        let timer = Timer::Live(1);
        net.order(Do::Wake { timer, after: 100 });
        thread::sleep(Duration::from_millis(400));
        assert_eq!(wakes.load(SeqCst), 1);
        let events = net.events();
        assert_eq!(events.len(), 7);
        assert!(matches!(events[0], Event::Recalled(Ok(_))));
        for (event, ticket) in events[1..6].iter().zip(1..) {
            assert!(
                matches!(event, Event::Saved { ticket: own, kept: false, .. } if *own == ticket)
            );
        }
        assert!(matches!(events[6], Event::Woke(Timer::Live(1))));
        // It has looked, so the next one wakes it again.
        net.order(keep(6));
        until(2);
        assert_eq!(net.events().len(), 1);
    }

    #[test]
    fn whoever_takes_a_part_is_told_that_there_is_more() {
        let wakes = Arc::<AtomicUsize>::default();
        let counted = wakes.clone();
        let net = start(move || {
            counted.fetch_add(1, SeqCst);
            true
        });
        for ticket in 1..=5 {
            net.order(keep(ticket));
        }
        let timer = Timer::Live(1);
        net.order(Do::Wake { timer, after: 100 });
        thread::sleep(Duration::from_millis(400));
        let (first, more) = net.some_events(4);
        assert_eq!((first.len(), more), (4, true));
        // It has said that it asks again, so nobody wakes it.
        net.order(keep(6));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(wakes.load(SeqCst), 1);
        let (rest, more) = net.some_events(4);
        assert_eq!((rest.len(), more), (3, false));
        net.order(keep(7));
        let end = Instant::now() + Duration::from_secs(20);
        while wakes.load(SeqCst) < 2 {
            assert!(Instant::now() < end, "nobody woke the main thread");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(net.some_events(4).0.len(), 1);
    }

    #[test]
    fn only_so_much_of_one_connection_waits() {
        let (events, told) = channel();
        let desk = Desk {
            events,
            posted: Arc::default(),
            wake: Box::new(|| true),
        };
        let (one, other) = (Arc::default(), Arc::default());
        let frame = |size, waiting: &Arc<AtomicUsize>| {
            desk.received(Event::Woke(Timer::Live(1)), size, waiting)
        };
        assert!(frame(MOST_WAITING - 1, &one) && frame(1, &one));
        assert!(!frame(1, &one));
        // Another server has nothing to do with that.
        assert!(frame(1, &other));
        // The app has taken all of them.
        assert_eq!(told.try_iter().count(), 4);
        assert_eq!((one.load(SeqCst), other.load(SeqCst)), (0, 0));
        assert!(frame(1, &one));
    }

    #[test]
    fn a_wake_that_failed_is_tried_again_with_the_next_event() {
        let tries = Arc::<AtomicUsize>::default();
        let counted = tries.clone();
        let net = start(move || counted.fetch_add(1, SeqCst) > 0);
        net.order(Do::Recall);
        net.order(keep(1));
        assert_eq!(wait(&net, 2).len(), 2);
        assert!(tries.load(SeqCst) >= 2);
    }

    #[test]
    fn work_that_breaks_off_still_has_an_outcome() {
        let (events, told) = channel();
        let desk = Rc::new(Desk {
            events,
            posted: Arc::default(),
            wake: Box::new(|| true),
        });
        let owe = |socket| Owed {
            desk: desk.clone(),
            event: Some(Event::Closed {
                socket,
                refused: None,
            }),
        };
        drop(owe(1));
        assert!(matches!(
            told.try_recv(),
            Ok((Event::Closed { socket: 1, .. }, _))
        ));
        let reason = None;
        owe(2).pay(Event::Unauthorized { socket: 2, reason });
        let paid = told.try_recv();
        assert!(matches!(
            paid,
            Ok((Event::Unauthorized { socket: 2, .. }, _))
        ));
        owe(3).cancel();
        assert!(told.try_recv().is_err());
    }

    #[test]
    fn a_newer_pause_replaces_the_one_before() {
        let net = start(|| true);
        let timer = Timer::Live(1);
        net.order(Do::Wake { timer, after: 0 });
        assert_eq!(wait(&net, 1).len(), 1);
        net.order(Do::Wake { timer, after: 200 });
        net.order(Do::Wake { timer, after: 50 });
        let other = Timer::Again(1);
        net.order(Do::Wake {
            timer: other,
            after: 400,
        });
        let events = wait(&net, 2);
        assert!(matches!(events[0], Event::Woke(Timer::Live(1))));
        assert!(matches!(events[1], Event::Woke(Timer::Again(1))));
    }

    /// Reads one request, waits for the word, and answers with `body`. Returns the request.
    fn serve(body: &'static str) -> (Origin, Sender<()>, thread::JoinHandle<String>) {
        serve_as("200 OK", body)
    }

    fn serve_as(
        status: &'static str,
        body: &'static str,
    ) -> (Origin, Sender<()>, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let (go, wait) = channel();
        let asked = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let head = String::from_utf8(request.clone()).unwrap().to_lowercase();
            let length = head
                .lines()
                .find_map(|it| it.strip_prefix("content-length: "));
            let length = length.map_or(0, |length| length.parse().unwrap());
            let mut sent = vec![0; length];
            stream.read_exact(&mut sent).unwrap();
            request.extend(sent);
            wait.recv().unwrap();
            let length = body.len();
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n");
            stream.write_all((head + body).as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        (origin, go, asked)
    }

    #[test]
    fn a_late_answer_keeps_its_ticket_and_no_token_goes_to_another_server() {
        let net = start(|| true);
        let (first, go_first, asked_first) = serve("first");
        let (second, go_second, asked_second) = serve("second");
        for (ticket, origin, token) in [(1, first, "mira"), (2, second, "theo")] {
            net.order(Do::Send {
                ticket,
                origin,
                token: Some(Secret::new(token)),
                ask: Ask {
                    method: Method::Get,
                    path: "/v2/config".into(),
                    body: None,
                },
            });
        }
        // The one that was asked last answers first.
        for (go, own, text) in [(go_second, 2, "second"), (go_first, 1, "first")] {
            go.send(()).unwrap();
            let events = wait(&net, 1);
            let [
                Event::Replied {
                    ticket,
                    reply: Some(reply),
                    ..
                },
            ] = &events[..]
            else {
                panic!("no answer to {text}")
            };
            assert_eq!((*ticket, reply.body.as_str()), (own, text));
        }
        for (asked, own, other) in [
            (asked_first, "mira", "theo"),
            (asked_second, "theo", "mira"),
        ] {
            let request = asked.join().unwrap();
            assert!(request.contains(&format!("Bearer {own}")) && !request.contains(other));
        }
    }

    #[test]
    fn a_server_that_is_not_there_is_no_reply_and_a_closed_socket() {
        // Nobody listens on it once this is dropped.
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let origin = Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let net = start(|| true);
        let ask = Ask {
            method: Method::Get,
            path: "/v2/config".into(),
            body: None,
        };
        net.order(Do::Send {
            ticket: 1,
            origin: origin.clone(),
            token: None,
            ask,
        });
        assert!(matches!(
            wait(&net, 1)[..],
            [Event::Replied {
                ticket: 1,
                reply: None,
                refused: None
            }]
        ));
        net.order(Do::Open {
            socket: 2,
            origin,
            token: Secret::new("t0ken"),
        });
        assert!(matches!(
            wait(&net, 1)[..],
            [Event::Closed { socket: 2, .. }]
        ));
    }

    /// Such as for somebody who signs out while a large change is stuck on a slow line.
    #[test]
    fn what_still_waits_leaves_no_connection_that_is_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let (go, wait_for) = channel();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let all = WebSocketConfig::default()
                .max_message_size(None)
                .max_frame_size(None);
            let mut socket = accept_with_config(stream, Some(all)).unwrap();
            let pong = serde_json::to_string(&aulora_api::Server::Pong).unwrap();
            socket.send(Message::text(pong)).unwrap();
            // It reads nothing before the other end has closed it.
            wait_for.recv().unwrap();
            let mut heard = vec![];
            while let Ok(message) = socket.read() {
                if let Message::Text(text) = message {
                    heard.push(text.len());
                }
            }
            heard
        });
        let net = start(|| true);
        net.order(Do::Open {
            socket: 1,
            origin,
            token: Secret::new("t0ken"),
        });
        assert!(matches!(
            wait(&net, 1)[..],
            [Event::Received { socket: 1, .. }]
        ));
        // More than the system takes from the app at once.
        for text in ["x".repeat(64 * 1024 * 1024), "late".to_owned()] {
            net.order(Do::Frame { socket: 1, text });
        }
        let pause = |after| {
            let timer = Timer::Live(1);
            net.order(Do::Wake { timer, after });
            assert!(matches!(wait(&net, 1)[..], [Event::Woke(_)]));
        };
        pause(300);
        net.order(Do::Close { socket: 1 });
        pause(300);
        go.send(()).unwrap();
        let heard = server.join().unwrap();
        assert!(!heard.contains(&"late".len()), "{heard:?}");
        // Windows takes the first frame whole, however large it is, and nobody gets it back.
        assert!(cfg!(windows) || heard.is_empty(), "{heard:?}");
    }

    const SOON: Duration = Duration::from_secs(20);
    /// More than the system takes from the app at once. Two of these block Windows's loopback too,
    /// where the system takes the first frame whole before it pushes back.
    pub(crate) const LARGE: usize = 16 * 1024 * 1024;

    /// A server with one connection. It says `first`, and reads nothing before the word. Then it tells
    /// of each text that arrives: a short one as it is, and only the length of a large one.
    pub(crate) fn slow_server(
        first: Vec<aulora_api::Server>,
    ) -> (Origin, Sender<()>, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let (go, wait_for) = channel();
        let (tells, heard) = channel();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let all = WebSocketConfig::default()
                .max_message_size(None)
                .max_frame_size(None);
            let mut socket = accept_with_config(stream, Some(all)).unwrap();
            for frame in first {
                let text = serde_json::to_string(&frame).unwrap();
                socket.send(Message::text(text)).unwrap();
            }
            wait_for.recv().unwrap();
            while let Ok(message) = socket.read() {
                if let Message::Text(text) = message {
                    let short = text.len() < 64 * 1024;
                    let told = if short {
                        text.to_string()
                    } else {
                        text.len().to_string()
                    };
                    let _ = tells.send(told);
                }
            }
        });
        (origin, go, heard)
    }

    /// A large change is stuck, and another one waits behind it in the connection when somebody agrees to
    /// leave. The line is free again before the app has looked what would be lost.
    #[test]
    fn what_waited_before_somebody_agreed_to_leave_goes_only_if_they_stay() {
        for stays in [true, false] {
            let (origin, go, heard) = slow_server(vec![aulora_api::Server::Pong]);
            let net = start(|| true);
            net.order(Do::Open {
                socket: 1,
                origin,
                token: Secret::new("t0ken"),
            });
            assert!(matches!(
                wait(&net, 1)[..],
                [Event::Received { socket: 1, .. }]
            ));
            for text in [
                "x".repeat(LARGE),
                "x".repeat(LARGE),
                "late".to_owned(),
                "later".to_owned(),
            ] {
                net.order(Do::Frame { socket: 1, text });
            }
            // The first one is on its way by then (on Windows, the second one blocks).
            thread::sleep(Duration::from_millis(300));
            net.hold(1);
            go.send(()).unwrap();
            let large = LARGE.to_string();
            assert_eq!(heard.recv_timeout(SOON).unwrap(), large);
            // Windows can already have handed the second large frame to the socket before the hold.
            let mut waits = heard.recv_timeout(Duration::from_millis(500));
            if waits.as_ref() == Ok(&large) {
                waits = heard.recv_timeout(Duration::from_millis(500));
            }
            assert_eq!(waits, Err(RecvTimeoutError::Timeout));
            if stays {
                net.release(1);
                let mut next = || loop {
                    let got = heard.recv_timeout(SOON).unwrap();
                    if got != large {
                        return got;
                    }
                };
                for text in ["late", "later"] {
                    assert_eq!(next(), text);
                }
            } else {
                net.order(Do::Close { socket: 1 });
                let rest = heard.recv_timeout(SOON);
                assert_eq!(rest, Err(RecvTimeoutError::Disconnected));
            }
        }
    }

    /// One account on hold is nothing to another one.
    #[test]
    fn a_hold_is_about_one_connection() {
        let net = start(|| true);
        net.hold(1);
        for socket in [1, 2] {
            let (origin, go, heard) = slow_server(vec![aulora_api::Server::Pong]);
            let token = Secret::new("t0ken");
            net.order(Do::Open {
                socket,
                origin,
                token,
            });
            // It hears all the same.
            assert!(matches!(wait(&net, 1)[..], [Event::Received { .. }]));
            go.send(()).unwrap();
            let text = "hello".to_owned();
            net.order(Do::Frame { socket, text });
            if socket == 1 {
                let waits = heard.recv_timeout(Duration::from_millis(300));
                assert_eq!(waits, Err(RecvTimeoutError::Timeout));
                net.release(1);
            }
            assert_eq!(heard.recv_timeout(SOON).unwrap(), "hello");
        }
    }

    #[test]
    fn the_token_goes_with_what_is_sent_and_not_with_an_address() {
        let net = start(|| true);
        let (origin, go, asked) = serve_as("204 No Content", "");
        net.order(Do::Put {
            ticket: 1,
            origin,
            token: Secret::new("mira"),
            path: "/v2/attachments/a1/original/0".into(),
            bytes: Bytes(b"tiles".to_vec()),
        });
        go.send(()).unwrap();
        let events = wait(&net, 1);
        assert!(matches!(
            &events[0],
            Event::Replied { ticket: 1, reply: Some(reply), .. } if reply.status == 204
        ));
        let request = asked.join().unwrap();
        assert!(request.starts_with("PUT /v2/attachments/a1/original/0 "));
        assert!(request.contains("Bearer mira") && request.ends_with("\r\n\r\ntiles"));

        let (origin, go, asked) = serve_as("206 Partial Content", "ile");
        net.order(Do::Fetch {
            ticket: 2,
            origin,
            path: "/v2/attachments/content/t1".into(),
            range: Some(1..4),
        });
        go.send(()).unwrap();
        let events = wait(&net, 1);
        assert!(matches!(
            &events[0],
            Event::Fetched { ticket: 2, status: 206, bytes: Some(bytes) } if bytes.0 == b"ile"
        ));
        let request = asked.join().unwrap().to_lowercase();
        assert!(request.contains("range: bytes=1-3"), "{request}");
        assert!(!request.contains("authorization"));
    }
}
