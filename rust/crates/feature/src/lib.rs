//! What a feature of the desktop app gets from the account that its tab belongs to: streams,
//! questions, changes, the outbox, the store and files. See the README for an example.
//!
//! The app has the accounts, and gives them to this crate once, as a [`Backend`]. A feature
//! only sees an [`Access`]. Everything here belongs to the interface's thread, and nothing
//! waits in it.

#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
#[cfg(test)]
mod tests;
mod upload;

use std::{
    any::{Any, TypeId},
    collections::{BTreeMap, HashMap},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use async_channel::{Receiver, Sender, bounded, unbounded};
use aulora_account::{Account, Accounts, Bytes, Do, Now, Told, read};
use aulora_api::{
    Code, Command, Failure, Id, Query,
    attachments::{Start, Variant},
    identity::Me,
};
use aulora_api_client::{News, Reader, sign_in::Request};
use aulora_client_chat::outbox::{Posted, Posting};
use aulora_storage::Store;
use aulora_ui_gpui::features::Host;
use aulora_workspace::Route;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString, Subscription, Task,
};
use serde_json::Value;

pub use self::upload::{Sending, UploadState};

const GONE: &str = "You aren’t signed in here any more.";
const UNSENT: &str = "This couldn’t be sent. Try again.";
const TOO_OLD: &str = "This version of Aulora can’t read the server’s answer. Update it.";
const UNKEPT: &str = "This change couldn’t be saved. Try again.";

/// Lets the accounts decide something. What it returns has to be carried out.
pub type Decide<'a> = Box<dyn FnOnce(&mut Accounts, Now) -> Vec<Do> + 'a>;
/// Something to do in the thread of an account's store.
pub type Work = Box<dyn FnOnce(&mut Store) + Send>;

/// What someone wants of the outbox.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// [`written`] has to say what came of it.
    Post(Posting),
    /// A failed one, under a new ID.
    Again {
        failed: Id,
        id: Id,
    },
    GiveUp(Id),
}

/// What the app does for features. Every call runs at once.
pub trait Backend: 'static {
    /// The account of a server in the shell, by the ID it has there.
    fn number(&self, server: &str, cx: &App) -> Option<u64>;
    /// The other way round.
    fn server(&self, number: u64, cx: &App) -> Option<SharedString>;
    fn accounts<'a>(&self, cx: &'a App) -> Option<&'a Accounts>;
    /// Who the account is, once its server said so.
    fn me<'a>(&self, number: u64, cx: &'a App) -> Option<&'a Me>;
    fn now(&self, cx: &App) -> Now;
    fn decide(&self, decide: Decide<'_>, cx: &mut App);
    /// Drops `work` if the account has no store.
    fn store(&self, number: u64, work: Work, cx: &mut App);
    /// What the outbox still has, except for messages.
    fn posted<'a>(&self, number: u64, cx: &'a App) -> &'a [Posted];
    fn order(&self, number: u64, order: Order, cx: &mut App);
}

type Answer<R> = Result<R, Failure>;
/// Whether this device has a command, or why not.
type Stored = Result<(), String>;

/// Whoever waits for an answer, with their account.
struct Waits<K, R>(BTreeMap<K, (u64, Sender<Answer<R>>)>);

impl<K: Ord, R> Waits<K, R> {
    fn add(&mut self, key: K, number: u64) -> Receiver<Answer<R>> {
        let (sender, answer) = bounded(1);
        self.0.insert(key, (number, sender));
        answer
    }

    fn end(&mut self, key: &K, result: Answer<R>) {
        if let Some((_, waits)) = self.0.remove(key) {
            // Nobody may wait any more.
            let _ = waits.try_send(result);
        }
    }
}

/// An answer that is still to come, or why none will.
struct Wait<R>(Result<Receiver<Answer<R>>, Failure>);

impl<R> Wait<R> {
    async fn end(self) -> Answer<R> {
        // Its other end goes with the account.
        let answer = self.0?.recv().await;
        answer.unwrap_or_else(|_| Err(failure(Code::SignInRequired, GONE)))
    }
}

/// The one place where everything from the accounts arrives for features.
struct Hub {
    backend: Rc<dyn Backend>,
    asked: Waits<u64, String>,
    fetched: Waits<u64, Bytes>,
    changed: Waits<Id, Value>,
    written: BTreeMap<Id, (u64, Sender<Stored>)>,
    /// By account, type and object.
    models: HashMap<(u64, TypeId, String), Box<dyn Any>>,
    /// Streams that nobody listens to any more.
    ended: Sender<(u64, Reader)>,
}

/// One piece of what the accounts told at once.
struct Heard(Rc<[Told]>, usize);
impl EventEmitter<Heard> for Hub {}

/// What a feature has to say to someone who may be in another app, from [`Access::notify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The account in [`Accounts`].
    pub number: u64,
    pub title: SharedString,
    pub words: SharedString,
    /// Where a click leads. A later notice for the same place takes the place of this one.
    pub route: Route,
}
impl EventEmitter<Notice> for Hub {}

/// The notice for this place goes, from [`Access::take_back`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenBack {
    /// The account in [`Accounts`].
    pub number: u64,
    pub route: Route,
}
impl EventEmitter<TakenBack> for Hub {}

/// The app ends soon, or another version takes its place.
struct Rests;
impl EventEmitter<Rests> for Hub {}

struct Installed(Entity<Hub>);
impl Global for Installed {}

fn hub(cx: &App) -> Option<Entity<Hub>> {
    cx.try_global::<Installed>().map(|hub| hub.0.clone())
}

fn failure(code: Code, message: &str) -> Failure {
    Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    }
}

/// The app calls this once, before the first feature opens.
pub fn install(backend: impl Backend, cx: &mut App) {
    let (ended, done) = unbounded();
    let hub = cx.new(|_| Hub {
        backend: Rc::new(backend),
        asked: Waits(BTreeMap::new()),
        fetched: Waits(BTreeMap::new()),
        changed: Waits(BTreeMap::new()),
        written: BTreeMap::new(),
        models: HashMap::new(),
        ended,
    });
    let weak = hub.downgrade();
    cx.set_global(Installed(hub));
    cx.spawn(async move |cx| {
        while let Ok((number, reader)) = done.recv().await {
            let given = weak.update(cx, |hub, cx| {
                let backend = hub.backend.clone();
                // A backend may tell something at once, and that must not find this in use.
                cx.defer(move |cx| {
                    let decide =
                        |accounts: &mut Accounts, now| accounts.unfollow(number, reader, now);
                    backend.decide(Box::new(decide), cx);
                });
            });
            if given.is_err() {
                return;
            }
        }
    })
    .detach();
}

type Lapses = Rc<dyn Fn(u64, &mut App)>;
struct OnLapse(Lapses);
impl Global for OnLapse {}

/// Calls `f` with the number of an account whose session has ended, before any feature hears of it
/// and lets go of what it has. For the one place in the app that keeps what no store could take.
pub fn on_lapse(f: impl Fn(u64, &mut App) + 'static, cx: &mut App) {
    cx.set_global(OnLapse(Rc::new(f)));
}

type Rescues = Rc<dyn Fn(u64, Vec<String>, &mut App)>;
struct OnRescue(Rescues);
impl Global for OnRescue {}

/// Whoever offers words for copying that have no place any more. They belong to the account with
/// this number: show them to nobody else, and not while its session is over.
pub fn on_rescue(f: impl Fn(u64, Vec<String>, &mut App) + 'static, cx: &mut App) {
    cx.set_global(OnRescue(Rc::new(f)));
}

/// Hands over words of this account that have no place any more, such as because access has ended.
/// It can be called in the middle of an update.
pub fn rescue(number: u64, words: Vec<String>, cx: &mut App) {
    let takes = cx.try_global::<OnRescue>().map(|takes| takes.0.clone());
    if let Some(takes) = takes.filter(|_| !words.is_empty()) {
        // Whoever shows them can want to read the model that gives them.
        cx.defer(move |cx| takes(number, words, cx));
    }
}

/// The app passes on everything that the accounts told it, in order, and before it follows any
/// of that itself: what comes of it would be heard first otherwise. It may be in the middle of
/// an update of its own. Features hear of it right after that.
pub fn tell(told: Rc<[Told]>, cx: &mut App) {
    if told.is_empty() {
        return;
    }
    if let Some(hub) = hub(cx) {
        cx.defer(move |cx| {
            let first = cx.try_global::<OnLapse>().map(|first| first.0.clone());
            for one in told.iter() {
                if let (Told::Lapsed { number, .. }, Some(first)) = (one, &first) {
                    first(*number, cx);
                }
            }
            hub.update(cx, |hub, cx| {
                for (at, one) in told.iter().enumerate() {
                    hub.hear(one, cx);
                    cx.emit(Heard(told.clone(), at));
                }
                cx.notify();
            });
        });
    }
}

/// Calls `f` for every notice that a feature wants to show. For the one place in the app that
/// shows them. Nothing before [`install`].
pub fn hear_notices<T: 'static>(
    cx: &mut Context<T>,
    mut f: impl FnMut(&mut T, &Notice, &mut Context<T>) + 'static,
) -> Option<Subscription> {
    let hub = hub(cx)?;
    Some(cx.subscribe(&hub, move |this, _, notice: &Notice, cx| {
        f(this, notice, cx)
    }))
}

/// The same for every notice that has to go again. Often there is none for that place.
pub fn hear_taken_back<T: 'static>(
    cx: &mut Context<T>,
    mut f: impl FnMut(&mut T, &TakenBack, &mut Context<T>) + 'static,
) -> Option<Subscription> {
    let hub = hub(cx)?;
    Some(cx.subscribe(&hub, move |this, _, taken: &TakenBack, cx| {
        f(this, taken, cx)
    }))
}

/// Lets every model hand the store what it still has, see [`Access::on_rest`], and then calls
/// `then`. Whatever is asked of a store in there comes after all of that. The app does this before
/// it waits for the disk, each time that it is about to end.
pub fn rest(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let hub = hub(cx);
    // Whoever calls this can be one of them.
    cx.defer(move |cx| {
        if let Some(hub) = hub {
            hub.update(cx, |_, cx| cx.emit(Rests));
        }
        cx.defer(then);
    });
}

/// Something about the accounts looks different: their lists, their connections, or what the
/// outbox has.
pub fn touch(cx: &mut App) {
    if let Some(hub) = hub(cx) {
        cx.defer(move |cx| hub.update(cx, |_, cx| cx.notify()));
    }
}

/// The device has a posted command now, or why it doesn't.
pub fn written(id: Id, result: Stored, cx: &mut App) {
    if let Some(hub) = hub(cx) {
        cx.defer(move |cx| {
            hub.update(cx, |hub, _| {
                if let Some((_, waits)) = hub.written.remove(&id) {
                    let _ = waits.try_send(result);
                }
            });
        });
    }
}

impl Hub {
    fn hear(&mut self, told: &Told, cx: &App) {
        match told {
            Told::Answer { ticket, answer, .. } => self.asked.end(ticket, answer.clone()),
            Told::Fetched { ticket, bytes, .. } => self.fetched.end(ticket, bytes.clone()),
            Told::News { news, .. } => match news {
                News::Done { op, output } => self.changed.end(op, Ok(output.clone())),
                News::Failed { op, error } => self.changed.end(op, Err(error.clone())),
                _ => {}
            },
            // Another sign-in to an account takes the place of the earlier one, which nobody
            // names. So look who is still there.
            // One without a session answers nothing any more.
            Told::Left { .. } | Told::Lapsed { .. } | Told::SignedIn { .. } => {
                self.forget_those_gone(cx);
            }
            Told::Ready { .. }
            | Told::Returned { .. }
            | Told::Version { .. }
            | Told::Unsaved
            | Told::Untold
            | Told::Undeleted { .. } => {}
        }
    }

    fn forget_those_gone(&mut self, cx: &App) {
        let accounts = self.backend.accounts(cx);
        let here = |number: u64| accounts.is_some_and(|all| signed_in(all, number).is_some());
        self.asked.0.retain(|_, (number, _)| here(*number));
        self.fetched.0.retain(|_, (number, _)| here(*number));
        self.changed.0.retain(|_, (number, _)| here(*number));
        self.written.retain(|_, (number, _)| here(*number));
        self.models.retain(|(number, ..), _| here(*number));
    }
}

/// Which account it is about. Nothing if it names none.
fn number_of(told: &Told) -> Option<u64> {
    match told {
        Told::SignedIn { number, .. }
        | Told::Left { number, .. }
        | Told::Lapsed { number, .. }
        | Told::News { number, .. }
        | Told::Answer { number, .. }
        | Told::Fetched { number, .. }
        | Told::Version { number, .. } => Some(*number),
        Told::Ready { .. }
        | Told::Returned { .. }
        | Told::Unsaved
        | Told::Untold
        | Told::Undeleted { .. } => None,
    }
}

fn stream_of(news: &News) -> Option<&str> {
    match news {
        News::Snapshot { stream, .. }
        | News::Event { stream, .. }
        | News::Ready { stream }
        | News::Signal { stream, .. }
        | News::Closed { stream, .. }
        | News::Delayed { stream, .. } => Some(stream),
        News::Link(_)
        | News::Welcome { .. }
        | News::OtherAccount { .. }
        | News::Done { .. }
        | News::Failed { .. }
        | News::Absent { .. } => None,
    }
}

/// Gives a [`Host`] its account.
pub trait HostAccount {
    /// The account that the tab belongs to. Nothing once it is gone, and for a sample.
    /// It can be asked for anywhere, also in `Feature::open`.
    fn account(&self, cx: &App) -> Option<Access>;
}

impl HostAccount for Host {
    fn account(&self, cx: &App) -> Option<Access> {
        account(&self.server(cx)?, cx)
    }
}

/// Not one that waits for its person to sign in again. Nothing of it is shown until then.
fn signed_in(accounts: &Accounts, number: u64) -> Option<&Account> {
    let account = accounts.account(number)?;
    account.lapse().is_none().then_some(account)
}

/// The same by the ID of a server in the shell, as in `Feature::destinations`.
pub fn account(server: &str, cx: &App) -> Option<Access> {
    let hub = hub(cx)?;
    let number = hub.read(cx).backend.number(server, cx)?;
    numbered(number, cx)
}

/// The same by the number that it has in [`Accounts`].
pub fn numbered(number: u64, cx: &App) -> Option<Access> {
    let hub = hub(cx)?;
    signed_in(hub.read(cx).backend.accounts(cx)?, number)?;
    Some(Access { hub, number })
}

/// The model from [`Access::share`], if there is one. Also in [`on_lapse`], where nobody is signed
/// in to that account any more.
pub fn shared<T: 'static>(number: u64, object: &str, cx: &App) -> Option<Entity<T>> {
    let key = (number, TypeId::of::<T>(), object.to_owned());
    let hub = hub(cx)?;
    let known = hub.read(cx).models.get(&key)?;
    known.downcast_ref::<gpui::WeakEntity<T>>()?.upgrade()
}

/// Everything that the accounts told, of all of them and in order. For what belongs to the app
/// and not to one account, such as notices. Otherwise use [`Access::hear`]. Nothing in an app
/// without accounts.
pub fn hear_all<T: 'static>(
    cx: &mut Context<T>,
    mut f: impl FnMut(&mut T, &Told, &mut Context<T>) + 'static,
) -> Option<Subscription> {
    let hub = hub(cx)?;
    Some(cx.subscribe(&hub, move |this, _, heard: &Heard, cx| {
        f(this, &heard.0[heard.1], cx);
    }))
}

/// Calls `f` after each sign-in, with the number of the account. For a screen that stays open while the
/// session of its account is over: whoever signs in again has another number, and everything from
/// [`Access::share`] is made anew for it. So ask [`HostAccount::account`] whether that is this one.
/// Nothing in an app without accounts.
pub fn hear_sign_ins<T: 'static>(
    cx: &mut Context<T>,
    mut f: impl FnMut(&mut T, u64, &mut Context<T>) + 'static,
) -> Option<Subscription> {
    hear_all(cx, move |this, told, cx| {
        if let Told::SignedIn { number, .. } = told {
            f(this, *number, cx);
        }
    })
}

/// All accounts, to read. For the same: what belongs to the app and not to one of them.
pub fn accounts(cx: &App) -> Option<&Accounts> {
    let backend = hub(cx)?.read(cx).backend.clone();
    backend.accounts(cx)
}

/// The clocks of this computer, as the accounts count.
pub fn now(cx: &App) -> Option<Now> {
    let backend = hub(cx)?.read(cx).backend.clone();
    Some(backend.now(cx))
}

/// Lets all accounts decide something, and carries it out. The same as [`Access::run`] for one.
pub fn decide<R>(
    cx: &mut App,
    decide: impl FnOnce(&mut Accounts, Now) -> (R, Vec<Do>),
) -> Option<R> {
    let backend = hub(cx)?.read(cx).backend.clone();
    let mut result = None;
    let decide = |accounts: &mut Accounts, now| {
        let (found, dos) = decide(accounts, now);
        result = Some(found);
        dos
    };
    backend.decide(Box::new(decide), cx);
    result
}

/// One account, for a feature. It stays the same one for as long as someone is signed in, and
/// never becomes another person's.
#[derive(Clone)]
pub struct Access {
    hub: Entity<Hub>,
    number: u64,
}

impl Access {
    /// Names the account in [`Accounts`] until the app ends.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// Its ID in the shell, for a link.
    pub fn server(&self, cx: &App) -> Option<SharedString> {
        self.backend(cx).server(self.number, cx)
    }

    fn backend(&self, cx: &App) -> Rc<dyn Backend> {
        self.hub.read(cx).backend.clone()
    }

    // What is known.

    /// The workspace: channels, roles, names, and what the person may do. Nothing once nobody
    /// is signed in to it any more. Then close everything that shows its content.
    pub fn workspace<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        signed_in(self.backend(cx).accounts(cx)?, self.number)
    }

    pub fn is_online(&self, cx: &App) -> bool {
        self.workspace(cx).is_some_and(Account::is_online)
    }

    /// Whether the person only has to sign in again. The store keeps what they wrote until then,
    /// so don't offer it for copying: nobody may read it now.
    pub fn is_lapsed(&self, cx: &App) -> bool {
        let backend = self.backend(cx);
        let own = backend
            .accounts(cx)
            .and_then(|all| all.account(self.number));
        own.is_some_and(|own| own.lapse().is_some())
    }

    /// Who this is, once the server said so.
    pub fn me<'a>(&self, cx: &'a App) -> Option<&'a Me> {
        self.backend(cx).me(self.number, cx)
    }

    /// The clocks of this computer.
    pub fn now(&self, cx: &App) -> Now {
        self.backend(cx).now(cx)
    }

    /// The server's time in Unix milliseconds, or this computer's until that is known.
    pub fn server_time(&self, cx: &App) -> i64 {
        let now = self.now(cx);
        let account = self.workspace(cx);
        let server = account.and_then(|account| account.server_time(now.ticks));
        server.unwrap_or(now.unix)
    }

    /// Calls `f` whenever anything of the above may be different, and [`Self::posted`]. Often
    /// it isn't, so compare before drawing something expensive.
    pub fn watch<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.observe(&self.hub, move |this, _, cx| f(this, cx))
    }

    /// Finds out what these people are called, for those that nobody has asked about yet. Then
    /// `workspace(cx)?.lists.called(person)` knows.
    pub fn meet(&self, people: Vec<Id>, cx: &mut App) {
        if !people.is_empty() {
            let number = self.number;
            self.run(cx, |accounts, _| ((), accounts.ask_names(number, people)));
        }
    }

    // The connection.

    /// Follows a stream. `f` gets everything that is about it, in order, for as long as the
    /// subscription lives: [`News::Snapshot`], [`News::Event`], [`News::Ready`],
    /// [`News::Signal`], [`News::Delayed`] and [`News::Closed`]. `from` is the last event that
    /// you have, or nothing for a snapshot. All who follow one stream share it, so a snapshot
    /// or an event that you have can come again. Nothing without the account.
    ///
    /// Only `Closed` means that access is gone. Close the content in the same update.
    #[must_use = "the stream ends with it"]
    pub fn follow<T: 'static>(
        &self,
        stream: &str,
        from: Option<i64>,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &News, &mut Context<T>) + 'static,
    ) -> Option<Subscription> {
        let number = self.number;
        let reader = self.run(cx, |accounts, now| {
            match accounts.follow(number, stream, from, now) {
                Some((reader, dos)) => (Some(reader), dos),
                None => (None, vec![]),
            }
        });
        let reader = reader??;
        let own = stream.to_owned();
        let hears = self.hear(cx, move |this, told, cx| {
            if let Told::News { news, .. } = told
                && stream_of(news) == Some(own.as_str())
            {
                f(this, news, cx);
            }
        });
        let ended = self.hub.read(cx).ended.clone();
        let ends = Subscription::new(move || {
            // Fails only once the app is ending.
            let _ = ended.try_send((number, reader));
        });
        Some(Subscription::join(hears, ends))
    }

    /// Asks a question. A task that is dropped is an answer that nobody gets.
    pub fn ask<Q: Query>(&self, question: &Q, cx: &mut App) -> Task<Result<Q::Output, Failure>>
    where
        Q::Output: 'static,
    {
        let number = self.number;
        let ask = |accounts: &mut Accounts, _| accounts.ask(number, question);
        let wait = self.begin(cx, ask, |hub| &mut hub.asked);
        cx.spawn(async move |_| {
            let answer = wait.end().await?;
            read::<Q>(&answer).ok_or_else(|| failure(Code::Invalid, TOO_OLD))
        })
    }

    /// Changes something, under an ID of its own. Without a connection it waits for one, and
    /// it is sent again until there is an answer, also if the task is dropped. It is lost if
    /// the app ends: see [`Self::post`].
    pub fn change<C: Command>(&self, command: &C, cx: &mut App) -> Task<Result<C::Output, Failure>>
    where
        C::Output: 'static,
    {
        let number = self.number;
        let change = |accounts: &mut Accounts, now| accounts.change(number, command, now);
        let wait = self.begin(cx, change, |hub| &mut hub.changed);
        cx.spawn(async move |_| {
            let output = wait.end().await?;
            serde_json::from_value(output).map_err(|_| failure(Code::Invalid, TOO_OLD))
        })
    }

    /// Sends a request that is neither, such as one with a password. The answer is text.
    /// Nobody sends it again: without an answer it may have worked.
    pub fn call(&self, request: Request, cx: &mut App) -> Task<Result<String, Failure>> {
        let number = self.number;
        let call = |accounts: &mut Accounts, _| accounts.call(number, request);
        let wait = self.begin(cx, call, |hub| &mut hub.asked);
        cx.spawn(async move |_| wait.end().await)
    }

    // What has to survive a crash.

    /// Stores a command, and sends it until the server has answered, also after a restart. The
    /// task ends as soon as this device has it, with its ID, or says why it couldn't be stored.
    ///
    /// `stream` is where its result shows. Commands of one stream leave in their order, and go
    /// if access to it ends. `draft` names the draft in that stream which the command came
    /// from, by its slot and revision: it is cleared in the same step. A command can have
    /// 256 KiB.
    pub fn post<C: Command>(
        &self,
        stream: &str,
        command: &C,
        draft: Option<(String, u64)>,
        cx: &mut App,
    ) -> Task<Result<Id, String>> {
        let id = self.new_id(cx);
        let args = serde_json::to_value(command).ok();
        let (Some(id), Some(args)) = (id, args) else {
            return Task::ready(Err(UNKEPT.into()));
        };
        let posting = Posting {
            id: id.clone(),
            stream: stream.to_owned(),
            name: C::NAME.into(),
            args,
            draft,
            words: None,
            keeps: None,
        };
        let stored = self.order(posting, cx);
        cx.spawn(async move |_| stored.await.map(|()| id))
    }

    /// The same for a command that a shared crate has put together already, with an ID from
    /// [`Accounts::new_id`].
    pub fn order(&self, posting: Posting, cx: &mut App) -> Task<Result<(), String>> {
        if self.workspace(cx).is_none() {
            return Task::ready(Err(GONE.into()));
        }
        let (sender, stored) = bounded(1);
        let number = self.number;
        self.hub.update(cx, |hub, _| {
            hub.written.insert(posting.id.clone(), (number, sender));
        });
        let backend = self.backend(cx);
        backend.order(number, Order::Post(posting), cx);
        cx.spawn(async move |_| {
            let stored = stored.recv().await;
            stored.unwrap_or_else(|_| Err(GONE.into()))
        })
    }

    /// Posted commands that the server doesn't have yet, and those that it refused, with the
    /// reason. One that is no longer in here is done.
    pub fn posted<'a>(&self, cx: &'a App) -> &'a [Posted] {
        self.backend(cx).posted(self.number, cx)
    }

    /// Tries a refused one again, as a new one at the end.
    pub fn try_again(&self, failed: Id, cx: &mut App) {
        if let Some(id) = self.new_id(cx) {
            let backend = self.backend(cx);
            backend.order(self.number, Order::Again { failed, id }, cx);
        }
    }

    /// Forgets a refused one.
    pub fn give_up(&self, failed: Id, cx: &mut App) {
        let backend = self.backend(cx);
        backend.order(self.number, Order::GiveUp(failed), cx);
    }

    /// Runs `work` on the account's store, in the store's thread and after all that was asked
    /// for before. It runs even if the task is dropped. Nothing if there is no store any more.
    pub fn store<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store) -> R + Send + 'static,
        cx: &mut App,
    ) -> Task<Option<R>> {
        let (sender, done) = bounded(1);
        let work = move |store: &mut Store| {
            let _ = sender.try_send(work(store));
        };
        let backend = self.backend(cx);
        backend.store(self.number, Box::new(work), cx);
        cx.spawn(async move |_| done.recv().await.ok())
    }

    // Files.

    /// Sends a file to the server, in parts, and goes on by itself after a break. Drop what
    /// this returns to stop it. `read` gets these bytes of the file, or of its small picture,
    /// away from the interface's thread, and nothing if it can't be read any more.
    pub fn upload(
        &self,
        start: Start,
        read: impl Fn(Variant, Range<u64>) -> Option<Bytes> + Send + Sync + 'static,
        cx: &mut App,
    ) -> Entity<Sending> {
        let access = self.clone();
        cx.new(|cx| Sending::new(access, start, Arc::new(read), cx))
    }

    /// Sends a part of a file, for whoever drives an upload alone.
    pub fn put(&self, path: String, bytes: Bytes, cx: &mut App) -> Task<Result<(), Failure>> {
        let number = self.number;
        let put = |accounts: &mut Accounts, _| accounts.put(number, path, bytes);
        let wait = self.begin(cx, put, |hub| &mut hub.asked);
        cx.spawn(async move |_| wait.end().await.map(|_| ()))
    }

    /// Gets a file from the address that the server gave, or this part of it: at most 4 MiB,
    /// and without a part only a small picture. An address ends after five minutes.
    pub fn fetch(
        &self,
        address: &str,
        range: Option<Range<u64>>,
        cx: &mut App,
    ) -> Task<Result<Bytes, Failure>> {
        let number = self.number;
        let fetch = |accounts: &mut Accounts, _| accounts.fetch(number, address, range);
        let wait = self.begin(cx, fetch, |hub| &mut hub.fetched);
        cx.spawn(async move |_| wait.end().await)
    }

    // For a crate that all native apps share, and that works with `Accounts` itself.

    /// Lets the accounts decide something, and carries it out. Nothing without the account. One
    /// that waits for a new sign-in can still write down what is here.
    pub fn run<R>(
        &self,
        cx: &mut App,
        decide: impl FnOnce(&mut Accounts, Now) -> (R, Vec<Do>),
    ) -> Option<R> {
        self.backend(cx).accounts(cx)?.account(self.number)?;
        self::decide(cx, decide)
    }

    /// Everything that the accounts told about this one, in order, and what names no account,
    /// such as [`Told::Returned`].
    pub fn hear<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &Told, &mut Context<T>) + 'static,
    ) -> Subscription {
        let own = self.number;
        cx.subscribe(&self.hub, move |this, _, heard: &Heard, cx| {
            let told = &heard.0[heard.1];
            if number_of(told).is_none_or(|number| number == own) {
                f(this, told, cx);
            }
        })
    }

    /// Calls `f` when the app is about to end. Write down what waits for a pause in the typing or
    /// the like, with [`Self::store`] and before `f` returns: the app waits for that, and not for
    /// anything later. It can go on after all, and then this comes again.
    #[must_use = "nobody is asked without it"]
    pub fn on_rest<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe(&self.hub, move |this, _, _: &Rests, cx| f(this, cx))
    }

    /// Tells someone about something that they wait for or have to see, as a notice of the
    /// system. The app decides whether it is shown now: not while they rest, for example. What
    /// the server itself tells of, such as messages and mentions, comes without this. Each
    /// start removes the notices from here, so whoever still means one sends it again.
    pub fn notify(
        &self,
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        route: Route,
        cx: &mut App,
    ) {
        // An account that is gone has nothing to say.
        if self.workspace(cx).is_none() {
            return;
        }
        let notice = Notice {
            number: self.number,
            title: title.into(),
            words: words.into(),
            route,
        };
        self.hub.update(cx, |_, cx| cx.emit(notice));
    }

    /// Takes the notice for this place away again, also one that isn't shown yet. Call it when
    /// access to the place ends, since a notice names what is there. Without one it does nothing.
    pub fn take_back(&self, route: Route, cx: &mut App) {
        let number = self.number;
        self.hub
            .update(cx, |_, cx| cx.emit(TakenBack { number, route }));
    }

    /// One model for all tabs and windows that show the same object of this account. It is
    /// made for the first one, and goes with the last.
    pub fn share<T: 'static>(
        &self,
        object: &str,
        cx: &mut App,
        make: impl FnOnce(&mut Context<T>) -> T,
    ) -> Entity<T> {
        let key = (self.number, TypeId::of::<T>(), object.to_owned());
        let known = self.hub.read(cx).models.get(&key);
        let known = known.and_then(|known| known.downcast_ref::<gpui::WeakEntity<T>>());
        if let Some(model) = known.and_then(gpui::WeakEntity::upgrade) {
            return model;
        }
        let model = cx.new(make);
        let weak = Box::new(model.downgrade());
        self.hub.update(cx, |hub, _| hub.models.insert(key, weak));
        model
    }

    /// The one from [`Self::share`], if somebody shows it now.
    pub fn shared<T: 'static>(&self, object: &str, cx: &App) -> Option<Entity<T>> {
        shared(self.number, object, cx)
    }

    /// For something new.
    pub fn new_id(&self, cx: &App) -> Option<Id> {
        self.backend(cx).accounts(cx)?.new_id()
    }

    fn begin<K: Ord, R>(
        &self,
        cx: &mut App,
        send: impl FnOnce(&mut Accounts, Now) -> Option<(K, Vec<Do>)>,
        waits: fn(&mut Hub) -> &mut Waits<K, R>,
    ) -> Wait<R> {
        let sent = self.run(cx, |accounts, now| match send(accounts, now) {
            Some((key, dos)) => (Some(key), dos),
            None => (None, vec![]),
        });
        match sent {
            None => Wait(Err(failure(Code::SignInRequired, GONE))),
            Some(None) => Wait(Err(failure(Code::Unavailable, UNSENT))),
            // What comes back is told later, so it can't be missed.
            Some(Some(key)) => {
                let number = self.number;
                let wait = self.hub.update(cx, |hub, _| waits(hub).add(key, number));
                Wait(Ok(wait))
            }
        }
    }
}
