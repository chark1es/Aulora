//! Carries out what [`Connection`] decides, in a page.
use crate::{
    Connection, Effect, Fetch, Link, News, Reply,
    log::{self, Level},
};
use aulora_api::{
    Call, Code, Command, Failure, Id, QUERY, Query, SYNC, Server, decode, identity::GetMe, read,
};
use aulora_api_client::{
    Reader, is_written_as_page,
    sign_in::{Method, Request},
};
use futures_channel::oneshot;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortSignal, Blob, Document, Headers, MessageEvent, RequestCache, RequestCredentials,
    RequestInit, RequestRedirect, Response, Url, VisibilityState, WebSocket, Window,
};

const REQUEST_LIMIT: u32 = 20_000;
/// The server tries a mail relay for up to 45 seconds, for example.
const CALL_LIMIT: u32 = 60_000;
/// Four megabytes over a slow connection.
const PART_LIMIT: u32 = 600_000;

fn window() -> Window {
    web_sys::window().expect("the client runs in a page")
}

/// The address, if it is a web page. Links of a server or of another person pass this first.
///
/// The browser takes it apart, as it does when somebody opens it. What does that in
/// `aulora-api-client` is 23 kB of what is downloaded, for each page with such a link, and here it
/// knows no foreign letters: see `idna_adapter` in this package's `Cargo.toml`.
pub fn page_of(address: String) -> Option<String> {
    let is_page = is_written_as_page(&address) && Url::new(&address).is_ok();
    is_page.then_some(address)
}

/// Same-origin requests. The browser adds the session's `__Host-aulora`
/// cookie. No script can read it, so nothing here has a token.
#[derive(Clone, Copy)]
pub struct Http {
    credentials: RequestCredentials,
}

impl Http {
    pub const fn session() -> Self {
        Self {
            credentials: RequestCredentials::SameOrigin,
        }
    }

    /// For guests: a member's cookie stays out of their requests.
    pub const fn anonymous() -> Self {
        Self {
            credentials: RequestCredentials::Omit,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        limit: u32,
    ) -> Option<Reply> {
        self.send_as(None, method, path, body, limit).await
    }

    async fn send_as(
        &self,
        bearer: Option<&str>,
        method: &str,
        path: &str,
        body: Option<&str>,
        limit: u32,
    ) -> Option<Reply> {
        let options = self.options(method, limit);
        if let Some(body) = body {
            let headers = Headers::new().ok()?;
            headers.set("content-type", "application/json").ok()?;
            if let Some(bearer) = bearer {
                headers
                    .set("authorization", &format!("Bearer {bearer}"))
                    .ok()?;
            }
            options.set_headers_headers(&headers);
            options.set_body_opt_str(Some(body));
        }
        let reply = Self::fetch(path, &options).await;
        log::answered(path, reply.as_ref().map(|reply| reply.status));
        reply
    }

    fn options(&self, method: &str, limit: u32) -> RequestInit {
        let options = RequestInit::new();
        options.set_method(method);
        options.set_credentials(self.credentials);
        options.set_redirect(RequestRedirect::Error);
        options.set_cache(RequestCache::NoStore);
        options.set_signal(Some(&AbortSignal::timeout_with_u32(limit)));
        options
    }

    async fn fetch(path: &str, options: &RequestInit) -> Option<Reply> {
        let asked = window().fetch_with_str_and_init(path, options);
        let response: Response = JsFuture::from(asked).await.ok()?.dyn_into().ok()?;
        let text = JsFuture::from(response.text().ok()?).await.ok()?;
        Some(Reply {
            status: response.status(),
            body: text.as_string()?,
        })
    }

    /// Sends one part of a file as it is. `Err(None)` means that nothing
    /// answered.
    pub async fn put(&self, path: &str, body: &Blob) -> Result<(), Option<Failure>> {
        let options = self.options("PUT", PART_LIMIT);
        options.set_body_opt_blob(Some(body));
        match Self::fetch(path, &options).await {
            Some(reply) if (200..300).contains(&reply.status) => Ok(()),
            Some(reply) => Err(Some(
                decode(reply.body.as_bytes()).unwrap_or_else(unreadable),
            )),
            None => Err(None),
        }
    }

    pub async fn post(&self, path: &str, body: &str) -> Option<Reply> {
        self.send("POST", path, Some(body), REQUEST_LIMIT).await
    }

    /// A read that needs no stream.
    pub async fn ask<Q: Query>(&self, query: &Q) -> Result<Q::Output, Failure> {
        let body = serde_json::to_string(query).map_err(|_| unreadable())?;
        let output = self.ask_as(Q::NAME, body).await?;
        read(&output).ok_or_else(unreadable)
    }

    /// The same for a caller that has the query only as its name and its JSON.
    pub async fn ask_by_name(&self, name: &str, args: &Value) -> Result<Value, Failure> {
        let body = serde_json::to_string(args).map_err(|_| unreadable())?;
        self.ask_as(name, body).await
    }

    /// The part that is the same for every query, for a caller that has it once
    /// for all of its own.
    pub async fn ask_as(&self, name: &str, body: String) -> Result<Value, Failure> {
        let path = format!("{QUERY}/{name}");
        answered(self.post(&path, &body).await)
    }

    /// Carries out a request of the shared sign-in rules.
    pub async fn carry(&self, request: &Request) -> Option<Reply> {
        match (&request.method, &request.body) {
            (Method::Get, _) => self.send("GET", request.path, None, REQUEST_LIMIT).await,
            (Method::Post, body) => {
                let body = body.as_ref().map_or("{}", |body| body.expose());
                self.send("POST", request.path, Some(body), CALL_LIMIT)
                    .await
            }
        }
    }

    /// The same with its answer.
    pub async fn obtain<T: DeserializeOwned>(&self, request: &Request) -> Result<T, Failure> {
        answered(self.carry(request).await)
    }

    /// The same for a caller that only wants to know why it failed.
    pub async fn finish(&self, request: &Request) -> Result<(), Failure> {
        answered(self.carry(request).await)
    }

    /// For routes that carry a password, a code or a token. None of these is a
    /// command, because the server keeps a receipt of each command.
    pub async fn call<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, Failure> {
        let body = serde_json::to_string(body).map_err(|_| unreadable())?;
        answered(self.send("POST", path, Some(&body), CALL_LIMIT).await)
    }

    /// The same for a guest, who has no session and proves themselves with a token.
    pub async fn call_as<T: DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, Failure> {
        let body = serde_json::to_string(body).map_err(|_| unreadable())?;
        let sent = self.send_as(Some(token), "POST", path, Some(&body), CALL_LIMIT);
        answered(sent.await)
    }

    /// What is at an address that the server gave out, as text. `None` if it
    /// can't be had now.
    pub async fn text(&self, address: &str) -> Option<String> {
        let reply = self.send("GET", address, None, CALL_LIMIT).await?;
        (reply.status == 200).then_some(reply.body)
    }

    /// Public facts, such as how one can sign in here.
    pub async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T, Failure> {
        answered(self.send("GET", path, None, REQUEST_LIMIT).await)
    }
}

impl Fetch for Http {
    async fn get(&self, path: &str) -> Option<Reply> {
        self.send("GET", path, None, REQUEST_LIMIT).await
    }
}

fn answered<T: DeserializeOwned>(reply: Option<Reply>) -> Result<T, Failure> {
    match reply {
        Some(reply) if reply.status == 200 => decode(reply.body.as_bytes()).ok_or_else(unreadable),
        Some(reply) => Err(decode(reply.body.as_bytes()).unwrap_or_else(unreadable)),
        None => Err(failure(
            Code::Unavailable,
            "The server can't be reached. Try again.",
        )),
    }
}

fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

fn unreadable() -> Failure {
    failure(Code::Unavailable, "The answer couldn't be read. Try again.")
}

/// A new operation ID.
pub fn new_id() -> Id {
    let id = window().crypto().map(|c| c.random_uuid()).ok();
    id.and_then(Id::new).expect("crypto.randomUUID")
}

/// What a stream's subscriber gets, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamUpdate {
    /// Replaces everything held, up to and with event `head`.
    Snapshot {
        head: i64,
        data: Value,
    },
    /// `data` is missing when this account may not see the event.
    Event {
        seq: i64,
        kind: String,
        data: Option<Value>,
    },
    Ready,
    Signal {
        kind: String,
        data: Value,
    },
    /// The server can't serve the stream now, and is asked again. What is held
    /// may be behind until `Ready`.
    Delayed,
    /// Access ended. Purge what was held, here and in storage.
    Closed(Failure),
}

type Listener = Rc<dyn Fn(&StreamUpdate)>;
type Watcher = Rc<dyn Fn(&News)>;
type Answer = oneshot::Sender<Result<Value, Failure>>;

struct Socket {
    socket: WebSocket,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut()>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

struct Timer {
    id: i32,
    _callback: Closure<dyn FnMut()>,
}

impl Drop for Timer {
    fn drop(&mut self) {
        window().clear_timeout_with_handle(self.id);
    }
}

fn after(milliseconds: i32, work: impl FnMut() + 'static) -> Option<Timer> {
    let callback = Closure::new(work);
    let id = window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            milliseconds,
        )
        .ok()?;
    Some(Timer {
        id,
        _callback: callback,
    })
}

struct Inner {
    connection: RefCell<Connection>,
    effects: RefCell<VecDeque<Effect>>,
    running: Cell<bool>,
    socket: RefCell<Option<Socket>>,
    timer: RefCell<Option<Timer>>,
    /// The stream of each one, and its number.
    listeners: RefCell<Vec<(String, u64, Listener)>>,
    watchers: RefCell<Vec<Watcher>>,
    answers: RefCell<Vec<(Id, Answer)>>,
    next: Cell<u64>,
    epoch: Cell<Option<i64>>,
}

/// The page's one connection. A clone is the same connection.
#[derive(Clone)]
pub struct Live(Rc<Inner>);

/// Keeps a subscription until it is dropped.
#[must_use = "dropping this ends the subscription"]
pub struct Subscription {
    live: Weak<Inner>,
    id: u64,
    reader: Option<Reader>,
}

/// Milliseconds that never go back, and go on while the device sleeps. No clock
/// of a page does both: the time of day can be set, and the other one stops
/// during sleep in some browsers. So the one that moved further counts.
fn now() -> u64 {
    thread_local! {
        /// The two clocks at the last look, and the sum so far.
        static LAST: Cell<(f64, f64, f64)> = const { Cell::new((0., 0., 0.)) };
    }
    let steady = window().performance().map_or(0., |clock| clock.now());
    let day = js_sys::Date::now();
    let (steady_before, day_before, sum) = LAST.get();
    let passed = if day_before == 0. {
        0.
    } else {
        (steady - steady_before).max(day - day_before).max(0.)
    };
    LAST.set((steady, day, sum + passed));
    (sum + passed) as u64
}

impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}

/// Which command to send, for code that doesn't know its type. How large it may be belongs to it,
/// so that nobody forgets that on the way.
#[derive(Clone, Copy)]
pub struct Order {
    name: &'static str,
    large: bool,
}

impl Order {
    pub const fn of<C: Command>() -> Self {
        Self {
            name: C::NAME,
            large: C::LARGE,
        }
    }

    /// For one that is known to be small, see [`Command::LARGE`].
    pub const fn small(name: &'static str) -> Self {
        Self { name, large: false }
    }
}

impl Live {
    pub fn new() -> Self {
        let live = Self(Rc::new(Inner {
            connection: RefCell::new(Connection::new(js_sys::Math::random)),
            effects: RefCell::default(),
            running: Cell::new(false),
            socket: RefCell::default(),
            timer: RefCell::default(),
            listeners: RefCell::default(),
            watchers: RefCell::default(),
            answers: RefCell::default(),
            next: Cell::new(0),
            epoch: Cell::new(None),
        }));
        // The page has one of these for its whole life, so its listeners stay.
        let returned = live.clone();
        let nudge = Closure::<dyn FnMut()>::new(move || {
            let shown = document().visibility_state() == VisibilityState::Visible;
            if shown {
                returned.act(|c, now| c.nudge(now));
            }
        });
        let callback = nudge.as_ref().unchecked_ref();
        let _ = window().add_event_listener_with_callback("online", callback);
        let _ = document().add_event_listener_with_callback("visibilitychange", callback);
        nudge.forget();
        let lost = live.clone();
        let offline = Closure::<dyn FnMut()>::new(move || lost.act(Connection::offline));
        let _ =
            window().add_event_listener_with_callback("offline", offline.as_ref().unchecked_ref());
        offline.forget();
        live
    }

    /// Call once the version gate is open.
    pub fn start(&self) {
        self.act(|c, _| c.start());
    }

    /// Call after the server has set the session's cookie.
    pub fn signed_in(&self) {
        self.act(|c, now| c.signed_in(now));
    }

    /// Ends the connection here and now, without the server. Nothing that waits
    /// is sent any more, and nothing connects again until
    /// [`Live::signed_in`].
    pub fn sign_out(&self) {
        self.act(|c, _| c.sign_out());
    }

    /// Doesn't wait for the next try, and checks a quiet connection.
    pub fn retry(&self) {
        self.act(|c, now| c.nudge(now));
    }

    pub fn link(&self) -> Link {
        self.0.connection.borrow().link()
    }

    /// Hears everything, for the frame around the features and for the outbox.
    pub fn watch(&self, watcher: impl Fn(&News) + 'static) {
        self.0.watchers.borrow_mut().push(Rc::new(watcher));
    }

    /// Which epoch to bind stored operations to. Nothing unless online.
    pub fn epoch(&self) -> Option<i64> {
        self.0.epoch.get().filter(|_| self.link() == Link::Online)
    }

    /// Milliseconds that never go back, for pauses.
    pub fn clock(&self) -> u64 {
        now()
    }

    /// The server's time in Unix milliseconds, for what the server dates.
    pub fn server_time(&self) -> i64 {
        let now = now();
        let time = self.0.connection.borrow().server_time(now);
        time.unwrap_or_else(|| js_sys::Date::now() as i64)
    }

    /// Whether someone is at this page. Only a change is sent.
    pub fn activity(&self, active: bool) {
        self.act(|c, _| c.activity(active));
    }

    /// Whether some view follows this stream now.
    pub fn follows(&self, stream: &str) -> bool {
        self.0
            .listeners
            .borrow()
            .iter()
            .any(|(of, ..)| of == stream)
    }

    /// Follows a stream from its state now. Views of the same stream share one
    /// subscription.
    pub fn subscribe(
        &self,
        stream: &str,
        listener: impl Fn(&StreamUpdate) + 'static,
    ) -> Subscription {
        self.subscribe_from(stream, None, listener)
    }

    /// Follows a stream from the last event that the caller has. An event can
    /// come again if another view follows the same stream.
    pub fn subscribe_from(
        &self,
        stream: &str,
        from: Option<i64>,
        listener: impl Fn(&StreamUpdate) + 'static,
    ) -> Subscription {
        let id = self.0.next.get();
        self.0.next.set(id + 1);
        self.0
            .listeners
            .borrow_mut()
            .push((stream.into(), id, Rc::new(listener)));
        let mut reader = None;
        self.act(|c, _| {
            let (new, effects) = c.subscribe(stream, from);
            reader = Some(new);
            effects
        });
        Subscription {
            live: Rc::downgrade(&self.0),
            id,
            reader,
        }
    }

    /// Follows a stream for someone who hears it through [`Live::watch`], with everything
    /// else. Give the reader back to [`Live::unfollow`].
    pub fn follow(&self, stream: &str, from: Option<i64>) -> Option<Reader> {
        let mut reader = None;
        self.act(|c, _| {
            let (new, effects) = c.subscribe(stream, from);
            reader = Some(new);
            effects
        });
        reader
    }

    pub fn unfollow(&self, reader: Reader) {
        self.act(|c, now| c.unsubscribe(reader, now));
    }

    pub fn signal(&self, stream: &str, kind: &str, data: Value) {
        self.act(|c, _| c.signal(stream, kind, data));
    }

    /// Runs a command and waits for its one answer, across reconnects. It
    /// doesn't survive the page: send the reader's own words through the
    /// outbox instead.
    pub async fn run<C: Command>(&self, command: &C) -> Result<C::Output, Failure> {
        let args = serde_json::to_value(command).map_err(|_| unreadable())?;
        let output = self.send(new_id(), Order::of::<C>(), args).await?;
        read(&output).ok_or_else(unreadable)
    }

    /// The same for code that is there once for every command, and for the outbox, which has its
    /// own IDs.
    pub async fn send(&self, op: Id, order: Order, args: Value) -> Result<Value, Failure> {
        self.wait_for(op, order.name, order.large, args).await
    }

    /// The same for a command that was stored by its name. None of those may be large, see
    /// [`Command::LARGE`].
    pub async fn send_stored(&self, op: Id, name: &str, args: Value) -> Result<Value, Failure> {
        self.wait_for(op, name, false, args).await
    }

    async fn wait_for(
        &self,
        op: Id,
        name: &str,
        large: bool,
        args: Value,
    ) -> Result<Value, Failure> {
        let (answer, answered) = oneshot::channel();
        // Only the last one who asks about an operation waits for its answer.
        drop(self.waiting(&op));
        self.0.answers.borrow_mut().push((op.clone(), answer));
        self.act(|c, now| {
            if large {
                c.large_command(op, name, args, now)
            } else {
                c.command(op, name, args, now)
            }
        });
        let answer = answered.await.unwrap_or_else(|_| Err(unreadable()));
        if let Err(failure) = &answer {
            // Its message can have words of the workspace in it.
            let text = format!("command/{name}: {:?}", failure.code);
            log::record(Level::Warning, "command", &text);
        }
        answer
    }

    /// Sends a stored operation once and as it is, or asks what became of it.
    /// The answer comes to [`Live::watch`]. Returns whether it left. It doesn't
    /// while offline, or while too many others have no answer. Later ones must
    /// wait then too, or they would come first.
    pub fn transmit(&self, call: Call, check: bool) -> bool {
        let mut left = false;
        self.act(|c, now| {
            let effects = if check {
                c.check(call, now)
            } else {
                c.transmit(call, now)
            };
            left = !effects.is_empty();
            effects
        });
        left
    }

    /// Lets the connection decide, then does what it says. What a listener
    /// causes meanwhile waits its turn.
    fn act(&self, decide: impl FnOnce(&mut Connection, u64) -> Vec<Effect>) {
        let effects = decide(&mut self.0.connection.borrow_mut(), now());
        self.0.effects.borrow_mut().extend(effects);
        if self.0.running.replace(true) {
            return;
        }
        loop {
            let next = self.0.effects.borrow_mut().pop_front();
            let Some(effect) = next else { break };
            self.carry_out(effect);
        }
        self.0.running.set(false);
    }

    fn carry_out(&self, effect: Effect) {
        match effect {
            Effect::Open => self.open(),
            Effect::Close => self.close(),
            Effect::Send(frame) => {
                if let Some(socket) = &*self.0.socket.borrow()
                    && let Ok(text) = serde_json::to_string(&frame)
                {
                    // A failure closes the socket, which says so by itself.
                    let _ = socket.socket.send_with_str(&text);
                }
            }
            Effect::Probe(number) => {
                let live = self.clone();
                spawn_local(async move {
                    let signed_in = match Http::session().ask(&GetMe {}).await {
                        Ok(_) => Some(true),
                        Err(failure) if failure.code == Code::SignInRequired => Some(false),
                        // A proxy without its server isn't an answer.
                        Err(_) => None,
                    };
                    live.act(|c, now| c.probed(number, signed_in, now));
                });
            }
            Effect::Wake(milliseconds) => {
                let live = self.clone();
                let timer = after(milliseconds.min(i32::MAX as u64) as i32, move || {
                    live.act(Connection::tick);
                });
                let old = self.0.timer.replace(timer);
                later(old);
            }
            Effect::Tell(news) => self.tell(news),
        }
    }

    fn open(&self) {
        self.close();
        let place = window().location();
        let (Ok(protocol), Ok(host)) = (place.protocol(), place.host()) else {
            return;
        };
        // A policy that forbids the socket throws here. The answer that never
        // comes then ends the attempt.
        let scheme = if protocol == "https:" { "wss" } else { "ws" };
        let Ok(socket) = WebSocket::new(&format!("{scheme}://{host}{SYNC}")) else {
            return;
        };
        let live = self.clone();
        let message = Closure::new(move |event: MessageEvent| {
            let frame = event
                .data()
                .as_string()
                .and_then(|text| Server::parse(text.as_bytes()));
            // A frame from a newer server that this can't read is skipped.
            if let Some(frame) = frame {
                live.act(|c, now| c.received(frame, now));
            }
        });
        let live = self.clone();
        let close = Closure::new(move || {
            live.close();
            live.act(Connection::closed);
        });
        socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(close.as_ref().unchecked_ref()));
        *self.0.socket.borrow_mut() = Some(Socket {
            socket,
            _message: message,
            _close: close,
        });
    }

    fn close(&self) {
        let old = self.0.socket.take();
        later(old);
    }

    fn tell(&self, news: News) {
        match &news {
            News::Done { op, output } => self.answer(op, Ok(output.clone())),
            News::Failed { op, error } => self.answer(op, Err(error.clone())),
            News::Snapshot { stream, head, data } => {
                let (head, data) = (*head, data.clone());
                self.update(stream, &StreamUpdate::Snapshot { head, data });
            }
            News::Event {
                stream,
                seq,
                kind,
                data,
            } => {
                let (seq, kind, data) = (*seq, kind.clone(), data.clone());
                self.update(stream, &StreamUpdate::Event { seq, kind, data });
            }
            News::Ready { stream } => self.update(stream, &StreamUpdate::Ready),
            News::Signal { stream, kind, data } => {
                let (kind, data) = (kind.clone(), data.clone());
                self.update(stream, &StreamUpdate::Signal { kind, data });
            }
            News::Closed { stream, error } => {
                self.update(stream, &StreamUpdate::Closed(error.clone()));
            }
            // An operation from the outbox, which watches for its answers.
            News::Absent { .. } => {}
            News::Delayed { stream, .. } => self.update(stream, &StreamUpdate::Delayed),
            News::Welcome { epoch, .. } => self.0.epoch.set(Some(*epoch)),
            News::Link(link) => {
                // It tries again and again, which would fill the log.
                let state = match link {
                    Link::Offline => "offline",
                    Link::Online => "online",
                    Link::SignedOut => "nobody is signed in",
                    Link::Suspended => "the session belongs to another account",
                    Link::Connecting => "",
                };
                if !state.is_empty() {
                    log::record(Level::Info, "connection", state);
                }
            }
            News::OtherAccount { .. } => {}
        }
        let watchers = self.0.watchers.borrow().clone();
        for watcher in watchers {
            watcher(&news);
        }
    }

    fn answer(&self, op: &Id, result: Result<Value, Failure>) {
        if let Some(waiting) = self.waiting(op) {
            let _ = waiting.send(result);
        } else if let Err(failure) = result {
            let text = format!("something that waited to be sent: {:?}", failure.code);
            log::record(Level::Warning, "command", &text);
        }
    }

    fn waiting(&self, op: &Id) -> Option<Answer> {
        let mut answers = self.0.answers.borrow_mut();
        let at = answers.iter().position(|(of, _)| of == op)?;
        Some(answers.swap_remove(at).1)
    }

    fn update(&self, stream: &str, update: &StreamUpdate) {
        // One of them can begin or end others.
        let listeners: Vec<Listener> = {
            let all = self.0.listeners.borrow();
            let own = all.iter().filter(|(of, ..)| of == stream);
            own.map(|(.., listener)| listener.clone()).collect()
        };
        for listener in listeners {
            listener(update);
        }
    }
}

/// Drops something after the callback that may belong to it has returned.
fn later<T: 'static>(old: Option<T>) {
    if old.is_some() {
        spawn_local(async move { drop(old) });
    }
}

fn document() -> Document {
    window().document().expect("a page has a document")
}

impl Subscription {
    /// Makes room for another one. A stream that is only dropped goes on for a while, and the
    /// server counts it until then.
    pub fn end(mut self) {
        if let (Some(live), Some(reader)) = (self.live.upgrade(), self.reader.take()) {
            Live(live).act(|c, _| c.end(reader));
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let Some(inner) = self.live.upgrade() else {
            return;
        };
        let live = Live(inner);
        let own = {
            let mut listeners = live.0.listeners.borrow_mut();
            let at = listeners.iter().position(|(_, id, _)| *id == self.id);
            at.map(|at| listeners.remove(at))
        };
        // It can hold other subscriptions, which end here too.
        drop(own);
        if let Some(reader) = self.reader.take() {
            live.act(|c, now| c.unsubscribe(reader, now));
        }
    }
}
