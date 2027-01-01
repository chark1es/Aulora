use crate::{
    Kept, Servers, Shared, View,
    draft::{Arrived, Editor, Left},
    own,
    rescue::{self, Rescued},
    rewrites::Rewrites,
    worker::Worker,
};
use aulora_api::{Config, Id};
use aulora_storage::{Account, Store, Window};
use aulora_web_client::{
    Gate, Http, Link, Live, News, Owner, Restore, Route, check,
    log::{self, Level},
    owner,
};
use aulora_web_storage::{Local, Saving};
use aulora_web_ui::px;
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    time::Duration,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    Element, HtmlAnchorElement, HtmlElement, MessageEvent, MouseEvent, ServiceWorkerRegistration,
    VisibilityState,
};

/// The version that a server's minimum is compared with.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often a page that can't start looks again by itself.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// Then the client works without stored data.
const OPENING_LIMIT: Duration = Duration::from_secs(15);
/// This client's one saved window, and the format of its text.
const WINDOW: &str = "web";
/// Nobody is at the device after this long without a touch. The server wants
/// to know, for presence and for whether a phone rings.
const AWAY: f64 = 5. * 60. * 1000.;
const LOOK_ROUND: Duration = Duration::from_secs(15);
const FORMAT: &str = "web:1 ";
/// Nobody can tell what it was, or whether it was sent already.
const UNREAD: &str = "This browser can't read everything that it kept from a place that you can't open any more. If you didn't send something there, it can be lost.";

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Nothing is known yet. This is normally over in an instant.
    Starting,
    /// The version gate is closed.
    Blocked(Gate),
    SignedOut,
    /// Someone has signed out, and the server doesn't know yet.
    Leaving,
    /// This browser belongs to another account now, through another tab. It
    /// goes on once the reader has seen that.
    SomeoneElse,
    Open,
}

/// Whether this account's data survives a reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Storage {
    /// No view is drawn yet, so that nothing can be typed that has nowhere
    /// to go.
    Opening,
    Ready,
    /// It works, and closing the tab loses what is unsent.
    MemoryOnly,
    /// Data is stored and can't be read. Only [`Shell::discard`] gets past it.
    Unreadable,
}

/// A store on its way. The same account can have two of them, if it signs in again meanwhile.
pub(crate) struct Opening {
    number: u32,
    pub name: String,
    /// Whoever it belongs to has signed out. It has to go as soon as it is open.
    pub owed: bool,
}

/// Somebody who wants to hear of something that happens to this account alone.
struct Heed {
    id: u64,
    kind: &'static str,
    then: Rc<dyn Fn(&Value)>,
}

/// The whole shell. It is cheap to copy, and every copy is the same shell.
#[derive(Clone, Copy)]
pub struct Shell {
    live: StoredValue<Live, LocalStorage>,
    features: StoredValue<Rc<[Box<dyn View>]>, LocalStorage>,
    local: StoredValue<Option<Local>, LocalStorage>,
    checking: StoredValue<bool>,
    pub(crate) phase: Shared<Phase>,
    pub(crate) leaving: StoredValue<bool>,
    /// This page waits for what the server says about deleting the account.
    pub(crate) deleting: StoredValue<bool>,
    /// The server can't be told yet that someone has signed out.
    pub(crate) stuck: RwSignal<bool>,
    /// This browser remembers that, also when the page is gone.
    pub(crate) marked: RwSignal<bool>,
    /// The stores that this page is opening, and how many it has opened so far.
    pub(crate) opening: StoredValue<Vec<Opening>>,
    openings: StoredValue<u32>,
    /// For [`Phase::SomeoneElse`]: the address of whoever is signed in now, and
    /// whether the last account's unsent work is stored.
    pub(crate) newcomer: RwSignal<Option<String>>,
    pub(crate) stays: RwSignal<bool>,
    config: Shared<Option<Config>>,
    link: Shared<Link>,
    user: Shared<Option<Id>>,
    /// Whose place the address is, after their session has ended.
    last: StoredValue<Option<Id>>,
    storage: Shared<Storage>,
    /// `None` when the address means nothing here.
    route: Shared<Option<Route>>,
    kept: Shared<Kept>,
    unsaved: RwSignal<Vec<Hold>>,
    /// What was written in views that are gone, and that nobody could store.
    pub(crate) left: StoredValue<Vec<Left>>,
    /// The last words that the server got from a view that was gone by then.
    pub(crate) arrived: RwSignal<Arrived>,
    /// New texts for something that was sent already, and the views that have one of these places
    /// open.
    pub(crate) rewrites: StoredValue<Rewrites>,
    pub(crate) editors: StoredValue<Vec<Editor>>,
    heeds: StoredValue<Vec<Heed>, LocalStorage>,
    next_hold: StoredValue<u64>,
    announcement: Shared<String>,
    saving: Shared<Saving>,
    told: RwSignal<Option<String>>,
    /// What this person wrote in places that they can't open any more. It is only here, until
    /// they have copied what they need.
    rescued: RwSignal<Vec<Rescued>>,
    /// The server needs a newer client than this one.
    pub(crate) outdated: RwSignal<bool>,
    /// Connected before.
    met: StoredValue<bool>,
    account: Signal<Option<Id>>,
    start: StoredValue<Option<Route>>,
    worker: Worker,
    servers: Servers,
}

fn here() -> Option<Route> {
    let place = window().location();
    let (path, query) = (place.pathname().ok()?, place.search().ok()?);
    Route::parse(&format!("{path}{query}"))
}

impl Shell {
    pub(crate) fn new(features: Vec<Box<dyn View>>, start: Option<Route>) -> Self {
        let (user, storage) = (Shared::new(None::<Id>), Shared::new(Storage::Opening));
        let account =
            Signal::derive(move || user.get().filter(|_| storage.get() != Storage::Opening));
        Self {
            live: StoredValue::new_local(Live::new()),
            features: StoredValue::new_local(features.into()),
            local: StoredValue::new_local(None),
            checking: StoredValue::new(false),
            phase: Shared::new(Phase::Starting),
            leaving: StoredValue::new(false),
            deleting: StoredValue::new(false),
            stuck: RwSignal::new(false),
            marked: RwSignal::new(true),
            opening: StoredValue::new(vec![]),
            openings: StoredValue::new(0),
            newcomer: RwSignal::new(None),
            stays: RwSignal::new(true),
            config: Shared::new(None),
            link: Shared::new(Link::Offline),
            user,
            last: StoredValue::new(None),
            storage,
            route: Shared::new(None),
            kept: Shared::new(Kept::default()),
            unsaved: RwSignal::new(vec![]),
            left: StoredValue::new(vec![]),
            arrived: RwSignal::new(Arrived::default()),
            rewrites: StoredValue::new(Rewrites::default()),
            editors: StoredValue::new(vec![]),
            heeds: StoredValue::new_local(vec![]),
            next_hold: StoredValue::new(0),
            announcement: Shared::new(String::new()),
            saving: Shared::new(Saving::Saved),
            told: RwSignal::new(None),
            rescued: RwSignal::new(vec![]),
            outdated: RwSignal::new(false),
            met: StoredValue::new(false),
            account,
            start: StoredValue::new(start),
            worker: Worker::new(),
            servers: Servers::new(),
        }
    }

    // What features use.

    /// Links to other servers.
    pub fn servers(&self) -> Servers {
        self.servers
    }

    /// The connection: streams, commands and signals.
    pub fn live(&self) -> Live {
        self.live.with_value(Clone::clone)
    }

    /// Reads that need no stream.
    pub fn http(&self) -> Http {
        Http::session()
    }

    /// This account's stored data, once [`Shell::storage`] says so.
    pub fn local(&self) -> Option<Local> {
        self.local.with_value(Clone::clone)
    }

    pub fn storage(&self) -> Signal<Storage> {
        self.storage.signal()
    }

    pub fn config(&self) -> Signal<Option<Config>> {
        self.config.signal()
    }

    /// What the server says that it offers, such as `calls`.
    pub fn offers(&self, capability: &str) -> bool {
        self.config.with(|c| {
            c.as_ref()
                .is_some_and(|c| c.capabilities.iter().any(|o| o == capability))
        })
    }

    pub fn user(&self) -> Signal<Option<Id>> {
        self.user.signal()
    }

    /// The account whose data can be used: someone is signed in, and the store
    /// is open or known not to work. State that isn't part of a view starts
    /// and ends with this.
    pub fn account(&self) -> Signal<Option<Id>> {
        self.account
    }

    /// Whether what the reader wrote is safe. After `Saved`, ask the outbox
    /// again what is due.
    pub fn saving(&self) -> Signal<Saving> {
        self.saving.signal()
    }

    pub fn link(&self) -> Signal<Link> {
        self.link.signal()
    }

    pub fn route(&self) -> Signal<Option<Route>> {
        self.route.signal()
    }

    /// Opens an address of this client. Plain links do this by themselves.
    pub fn go(&self, route: &Route) {
        if self.route.with_untracked(|r| r.as_ref() == Some(route)) {
            return;
        }
        if let Ok(history) = window().history() {
            let path = route.to_string();
            let _ = history.push_state_with_url(&JsValue::NULL, "", Some(&path));
        }
        self.show(Some(route.clone()));
    }

    /// Opens what an answer brought, unless the reader has gone elsewhere since
    /// they were at `from`.
    pub fn follow(&self, from: Option<&Route>, to: &Route) {
        if self.route.with_untracked(|now| now.as_ref() == from) {
            self.go(to);
        }
    }

    /// Changes the address of the present view without a new history entry.
    pub fn replace(&self, route: &Route) {
        if let Ok(history) = window().history() {
            let path = route.to_string();
            let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
        }
        self.show(Some(route.clone()));
    }

    /// Names the page after its heading again. Call it when the heading of the
    /// view on screen changes.
    pub fn retitle(&self) {
        request_animation_frame(entitle);
    }

    /// The heading of the present view is another one now, or has just come.
    pub fn arrive(&self) {
        request_animation_frame(arrive);
    }

    /// Has a screen reader say something that has no other element. Don't put
    /// private text here that isn't on screen.
    pub fn say(&self, text: impl Into<String>) {
        let mut text = text.into();
        // The same words again change nothing in the page, and nobody would
        // hear them. A blank at the end isn't read.
        if self.announcement.with_untracked(|said| *said == text) {
            text.push('\u{a0}');
        }
        self.announcement.set(text);
    }

    /// Shows a message until the reader dismisses it, on every page. For a
    /// refusal or a loss that nothing else on screen explains.
    pub fn tell(&self, text: impl Into<String>) {
        self.told.set(Some(text.into()));
    }

    /// What waits for this person, before the page's title. `None` takes it away.
    pub fn mark(&self, waiting: Option<String>) {
        if WAITING.replace(waiting.clone()) != waiting {
            entitle();
        }
    }

    /// Hears the service worker: the kind of what it says, and the message.
    pub fn hear_worker(&self, listener: impl Fn(&str, &MessageEvent) + 'static) {
        self.worker.hear(listener);
    }

    /// The service worker's registration, which also shows notifications.
    pub fn registration(&self) -> Option<ServiceWorkerRegistration> {
        self.worker.registration()
    }

    /// While `unsaved` is true, the browser asks before it closes the page, and the view that
    /// this is called in isn't dropped. Call it once there. Outside of a view, none is dropped.
    pub fn protect(&self, unsaved: Signal<bool>) {
        let id = self.number();
        let (shell, held) = (*self, self.unsaved);
        let within = use_context::<Within>().map(|within| within.0);
        let ends = move || {
            let was = held.try_update(|held| {
                let before = held.len();
                held.retain(|own| own.id != id);
                held.len() != before
            });
            if was == Some(true) {
                // What stayed only because of it can go now.
                set_timeout(move || shell.trim(), Duration::ZERO);
            }
        };
        Effect::new(move |_| {
            if unsaved.get() {
                held.update(|held| {
                    if held.iter().all(|own| own.id != id) {
                        held.push(Hold { id, view: within });
                    }
                });
            } else if held.with_untracked(|held| held.iter().any(|own| own.id == id)) {
                ends();
            }
        });
        on_cleanup(ends);
    }

    /// A number that nothing else in the shell has.
    pub(crate) fn number(&self) -> u64 {
        let id = self.next_hold.with_value(|id| *id);
        self.next_hold.set_value(id + 1);
        id
    }

    /// Runs `then` each time that something of this kind happens to this account alone, such as
    /// "note", for as long as the view lives that this is called in. It gets what the server says
    /// of it, or null if some of these were missed and nobody knows which.
    pub fn heeds(&self, kind: &'static str, then: impl Fn(&Value) + 'static) {
        let (id, heeds) = (self.number(), self.heeds);
        let then = Rc::new(then);
        heeds.update_value(|all| all.push(Heed { id, kind, then }));
        on_cleanup(move || {
            heeds.try_update_value(|all| all.retain(|own| own.id != id));
        });
    }

    /// For whoever follows the account's own stream. Without a kind, some of it was missed.
    pub fn happened(&self, kind: Option<&str>, data: &Value) {
        let wanted = self.heeds.with_value(|all| {
            let wanted = all
                .iter()
                .filter(|own| kind.is_none_or(|kind| kind == own.kind));
            let wanted = wanted.map(|own| (own.id, own.then.clone()));
            wanted.collect::<Vec<_>>()
        });
        for (id, then) in wanted {
            // One of them can end the view of the next.
            if self
                .heeds
                .with_value(|all| all.iter().any(|own| own.id == id))
            {
                untrack(|| then(data));
            }
        }
    }

    // What the frame uses.

    pub(crate) fn phase(&self) -> Signal<Phase> {
        self.phase.signal()
    }

    pub(crate) fn kept(&self) -> Signal<Kept> {
        self.kept.signal()
    }

    pub(crate) fn announcement(&self) -> Signal<String> {
        self.announcement.signal()
    }

    pub(crate) fn told(&self) -> RwSignal<Option<String>> {
        self.told
    }

    pub(crate) fn rescued(&self) -> RwSignal<Vec<Rescued>> {
        self.rescued
    }

    /// Keeps the page from reloading for a newer client, as during a call.
    pub fn hold_update(&self, on: bool) {
        self.worker.hold(on);
    }

    pub(crate) fn worker(&self) -> Worker {
        self.worker
    }

    pub(crate) fn features(&self) -> Rc<[Box<dyn View>]> {
        self.features.with_value(Clone::clone)
    }

    pub(crate) fn owner(&self, route: &Route) -> Owner {
        self.config.with(|config| {
            config.as_ref().map_or(Owner::Missing, |config| {
                self.features.with_value(|f| owner(&f[..], config, route))
            })
        })
    }

    pub(crate) fn begin(&self) {
        let shell = *self;
        self.show(here());
        self.live().watch(move |news| shell.hear(news));
        self.listen();
        self.hear_other_tabs();
        self.worker.start(shell);
        self.look();
    }

    /// The server can be another version since the connection broke. An older client goes on,
    /// so that nobody loses what they were doing, and says that it is too old.
    fn look_again(&self) {
        let shell = *self;
        spawn_local(async move {
            match check(&Http::session(), VERSION).await {
                Gate::Open(config) => {
                    shell.outdated.set(false);
                    if shell
                        .config
                        .with_untracked(|own| own.as_ref() != Some(&*config))
                    {
                        shell.config.set(Some(*config));
                    }
                }
                Gate::OldClient { .. } => shell.outdated.set(true),
                _ => {}
            }
        });
    }

    /// Asks which server this is, now.
    pub(crate) fn look(&self) {
        if self.checking.get_value() || self.config.with_untracked(Option::is_some) {
            return;
        }
        self.checking.set_value(true);
        let shell = *self;
        spawn_local(async move {
            let gate = check(&Http::session(), VERSION).await;
            shell.checking.set_value(false);
            match gate {
                Gate::Open(config) => {
                    shell.config.set(Some(*config));
                    if shell.finish_leaving() {
                        return;
                    }
                    shell.phase.set(Phase::Starting);
                    shell.live().start();
                }
                closed => {
                    shell.phase.set(Phase::Blocked(closed));
                    set_timeout(move || shell.look(), LOOK_AGAIN);
                }
            }
        });
    }

    fn hear(&self, news: &News) {
        match news {
            News::Link(link) => {
                self.link.set(*link);
                match link {
                    _ if self.leaving.get_value() => self.close(),
                    Link::Online => {
                        self.phase.set(Phase::Open);
                        // The first time, it was asked a moment ago.
                        let again = self
                            .met
                            .try_update_value(|met| std::mem::replace(met, true));
                        if again == Some(true) {
                            self.look_again();
                        }
                    }
                    Link::SignedOut if self.ends_deletion() => {}
                    Link::SignedOut => {
                        // The account's stored data stays. An expired session
                        // must not cost anyone a draft.
                        self.close();
                        // That page ended the connection itself.
                        if self.phase.get_untracked() != Phase::SomeoneElse {
                            self.phase.set(Phase::SignedOut);
                        }
                    }
                    Link::Suspended => self.someone_else(),
                    Link::Offline | Link::Connecting => {}
                }
            }
            News::Welcome { user, .. } if !self.leaving.get_value() => {
                self.is_still_there();
                self.welcome(user.clone());
            }
            // Access ended for certain. A server that is only busy says
            // `Delayed`, and that must not cost anyone a draft.
            News::Closed { stream, .. } => self.purge(&[stream.as_str()]),
            _ => {}
        }
    }

    /// Deletes what was stored for streams that this account may not read any
    /// more. Whatever this person wrote there and didn't send is shown to them, so that they can
    /// copy it. An unfinished purge keeps a stream hidden and runs again later.
    pub fn purge(&self, streams: &[&str]) {
        let Some(local) = self.local() else { return };
        let (unsent, purged) =
            local.with(|store| (rescue::unsent(store, streams), store.purge(streams)));
        let is_shown = |id: &String| unsent.messages.iter().any(|(own, _)| own == id);
        let others = purged.operations.iter().filter(|id| !is_shown(id)).count();
        let mut words = unsent.drafts;
        words.extend(unsent.messages.into_iter().map(|(_, message)| message));
        words.extend(self.rescue_left(|stream, _| streams.contains(&stream)));
        self.show_rescued(words);
        let others = match others {
            0 => None,
            1 => Some("An unsent message was deleted, because you can't open its channel.".into()),
            n => Some(format!(
                "{n} unsent messages were deleted, because you can't open their channels."
            )),
        };
        // Together, because the next thing that is told takes the place of the one before.
        let damaged = unsent.is_damaged.then(|| UNREAD.to_owned());
        let said: Vec<String> = damaged.into_iter().chain(others).collect();
        if !said.is_empty() {
            self.tell(said.join(" "));
        }
    }

    /// The same for the drafts in one part of a stream, such as a card of a board: those whose
    /// slots begin with `prefix`. They need a name: see [`Draft::named`](crate::Draft::named).
    pub fn hand_back(&self, stream: &str, prefix: &str) {
        let Some(local) = self.local() else { return };
        let (mut words, is_damaged) = local.with(|store| rescue::take(store, stream, prefix));
        words.extend(self.rescue_left(|of, slot| of == stream && slot.starts_with(prefix)));
        self.show_rescued(words);
        if is_damaged {
            self.tell(UNREAD);
        }
    }

    pub(crate) fn show_rescued(&self, words: Vec<Rescued>) {
        if !words.is_empty() {
            self.rescued.update(|all| all.extend(words));
        }
    }

    /// Deletes every stored stream of this kind, such as `chat:`, that isn't in
    /// the list of all that this account may read. An empty kind means all of them.
    pub fn retain(&self, kind: &str, streams: &BTreeSet<&str>) {
        let Some(local) = self.local() else { return };
        let gone = local.with(|store| store.unauthorized(kind, streams));
        let gone: Vec<&str> = gone.iter().map(String::as_str).collect();
        self.purge(&gone);
    }

    pub(crate) fn go_home(&self) {
        self.last.set_value(None);
        self.replace(&Route::Home);
    }

    /// Drops every view and all that they held in memory.
    pub(crate) fn close(&self) {
        self.kept.update(Kept::clear);
        // No view does this any more, and it can be the name of a channel.
        document().set_title("Aulora");
        if let Some(user) = self.user.get_untracked() {
            self.last.set_value(Some(user));
            // Both can have words of the account. What comes after this is for whoever is
            // here now.
            self.announcement.set(String::new());
            self.told.set(None);
        }
        self.user.set(None);
        self.local.set_value(None);
        self.storage.set(Storage::Opening);
        self.saving.set(Saving::Saved);
        self.rescued.set(vec![]);
        self.left.set_value(vec![]);
        self.arrived.update(Arrived::clear);
        self.rewrites.update_value(Rewrites::clear);
    }

    fn welcome(&self, user: Id) {
        if self.user.with_untracked(|u| u.as_ref() == Some(&user)) {
            if let Some(local) = self.local() {
                let _ = local.with(Store::authorize);
            }
            self.put_back();
            return;
        }
        if self.user.with_untracked(Option::is_some) {
            // Someone else, through another tab. Nothing of the last one may
            // be shown or sent now, least of all from their outbox.
            self.close();
        }
        // Whoever signs in again goes on where they were. For anybody else that is no place
        // to begin.
        let last = self.last.get_value();
        self.last.set_value(None);
        if last.is_some_and(|last| last != user) {
            self.go_home();
        }
        if let Some(store) = Self::store_of(&user) {
            own::begin(&store.storage_name());
            self.servers.look_again();
        }
        self.user.set(Some(user.clone()));
        self.show(self.route.get_untracked());
        self.open_storage(user);
    }

    pub(crate) fn store_of(user: &Id) -> Option<Account> {
        let origin = window().location().origin().ok()?;
        Account::new(&origin, user.as_str()).ok()
    }

    fn open_storage(&self, user: Id) {
        let shell = *self;
        let number = self.openings.with_value(|count| count.wrapping_add(1));
        self.openings.set_value(number);
        set_timeout(
            move || {
                // Not for one that was given up since.
                let same = shell.openings.get_value() == number;
                if same
                    && shell.user.with_untracked(Option::is_some)
                    && shell.storage.get_untracked() == Storage::Opening
                {
                    shell.storage.set(Storage::MemoryOnly);
                }
            },
            OPENING_LIMIT,
        );
        spawn_local(async move {
            let Some(account) = Self::store_of(&user) else {
                shell.storage.set(Storage::MemoryOnly);
                return;
            };
            let name = account.storage_name();
            shell.opening.update_value(|all| {
                all.push(Opening {
                    number,
                    name: name.clone(),
                    owed: false,
                });
            });
            let opened = Local::open(account).await;
            let own = shell.opening.try_update_value(|all| {
                let at = all.iter().position(|own| own.number == number)?;
                Some(all.swap_remove(at))
            });
            if own.flatten().is_some_and(|own| own.owed) {
                shell.clear_late(&user, &name, opened).await;
                return;
            }
            // The views are in use without it, it is about somebody who isn't here any more, or
            // another opening was quicker. Dropping it frees the account.
            let waits = matches!(
                shell.storage.get_untracked(),
                Storage::Opening | Storage::Unreadable
            );
            if !waits || shell.user.with_untracked(|u| u.as_ref() != Some(&user)) {
                return;
            }
            let Ok(local) = opened else {
                log::record(Level::Error, "storage", "what is stored can't be read");
                shell.storage.set(Storage::Unreadable);
                return;
            };
            let _ = local.with(Store::authorize);
            let saving = shell.saving;
            local.on_saving(move |now| saving.set(now.clone()));
            let state = if local.memory_only().is_some() {
                log::record(Level::Warning, "storage", "nothing is kept after a reload");
                Storage::MemoryOnly
            } else {
                Storage::Ready
            };
            shell.local.set_value(Some(local));
            // Reads the saved place before anything can replace it, and
            // before the first view is drawn.
            shell.reopen();
            shell.storage.set(state);
            // Views that closed while it was opening have left their words with the shell.
            shell.put_back();
            request_animation_frame(entitle);
        });
    }

    /// Deletes stored data that can't be read, and starts again without it.
    pub(crate) fn discard(&self) {
        let shell = *self;
        spawn_local(async move {
            let Some(user) = shell.user.get_untracked() else {
                return;
            };
            let Some(account) = Self::store_of(&user) else {
                return;
            };
            let is_gone = Local::discard(&account).await.is_ok();
            // They can have signed out meanwhile, and then nothing of theirs may begin here again.
            let is_here = shell.user.with_untracked(|now| now.as_ref() == Some(&user));
            if is_gone && is_here && shell.storage.get_untracked() == Storage::Unreadable {
                // The views stay, with what was typed in them meanwhile.
                shell.open_storage(user);
            }
        });
    }

    /// Goes back to where this account was, if the address asks for nothing.
    fn reopen(&self) {
        if self.route.get_untracked() != Some(Route::Home) {
            self.remember();
            return;
        }
        let saved = self
            .local()
            .and_then(|local| local.with(|store| store.windows()).ok())
            .and_then(|windows| windows.into_iter().find(|(id, _)| id == WINDOW))
            .and_then(|(_, window)| Route::parse(window.layout.strip_prefix(FORMAT)?))
            .filter(|route| route.restore() == Restore::Reopen);
        if let Some(route) = saved.or_else(|| self.start.get_value()) {
            self.replace(&route);
        }
    }

    fn remember(&self) {
        let route = self.route.get_untracked();
        let route = route.filter(|route| route.restore() == Restore::Reopen);
        if let (Some(local), Some(route)) = (self.local(), route) {
            let window = Window {
                layout: format!("{FORMAT}{route}"),
                tabs: vec![],
            };
            // Losing this costs one click.
            let _ = local.with(|store| store.save_window(WINDOW, &window));
        }
    }

    fn show(&self, route: Option<Route>) {
        let before = self.route.with_untracked(|r| r.as_ref().map(Route::view));
        self.route.set(route.clone());
        let after = route.as_ref().map(Route::view);
        if let Some(view) = &after {
            let view = view.clone();
            self.kept.update(|kept| kept.show(view));
            let shell = *self;
            // Once the new view is in the page: see `Kept`.
            set_timeout(move || shell.trim(), Duration::ZERO);
        }
        self.remember();
        if before != after && before.is_some() {
            // Once the view is on screen.
            request_animation_frame(arrive);
        } else {
            request_animation_frame(entitle);
        }
    }

    fn trim(&self) {
        if !self.kept.with_untracked(Kept::too_many) {
            return;
        }
        let held = self.unsaved.with_untracked(|unsaved| {
            let views = unsaved.iter().map(|own| own.view);
            views.collect::<Option<Vec<u64>>>()
        });
        if let Some(held) = held {
            self.kept.update(|kept| kept.trim(&held));
        }
    }

    /// Tells the server when nobody is here, and when someone is back.
    fn notice_presence(&self) {
        let live = self.live();
        let touched = Rc::new(Cell::new(js_sys::Date::now()));
        let last = touched.clone();
        let look = Rc::new(move || {
            let shown = document().visibility_state() == VisibilityState::Visible;
            live.activity(shown && js_sys::Date::now() - last.get() < AWAY);
        });
        for event in ["pointerdown", "pointermove", "keydown", "wheel", "focus"] {
            let (touched, look) = (touched.clone(), look.clone());
            let _ = window_event_listener_untyped(event, move |_| {
                touched.set(js_sys::Date::now());
                look();
            });
        }
        let shown = look.clone();
        let _ = window_event_listener_untyped("visibilitychange", move |_| shown());
        set_interval(move || look(), LOOK_ROUND);
    }

    fn listen(&self) {
        self.notice_presence();
        let shell = *self;
        // The shell lives as long as the page, and so do these.
        let _ = window_event_listener_untyped("popstate", move |_| {
            shell.show(here());
        });
        if let Some(visible) = window().visual_viewport() {
            let fit = Closure::<dyn FnMut()>::new(fit);
            let _ =
                visible.add_event_listener_with_callback("resize", fit.as_ref().unchecked_ref());
            fit.forget();
        }
        let _ = window_event_listener_untyped("online", move |_| {
            shell.look();
        });
        let _ = window_event_listener_untyped("beforeunload", move |event| {
            // Nobody would go on with a sign-out that only this page knows of.
            let alone = shell.leaving.get_value() && !shell.marked.get_untracked();
            let is_kept =
                shell.unsaved.with_untracked(Vec::is_empty) && shell.left.with_value(Vec::is_empty);
            if alone || !is_kept {
                event.prevent_default();
            }
        });
        let _ = window_event_listener_untyped("click", move |event| {
            if let Some(route) = followed(event.unchecked_ref()) {
                event.prevent_default();
                shell.go(&route);
            }
        });
    }
}

/// The view that something is drawn in, by its number in [`Kept`]. Each has it in its context.
#[derive(Clone, Copy)]
pub(crate) struct Within(pub u64);

/// Something that isn't saved. It weighs much less than a map would with the addresses of views.
struct Hold {
    id: u64,
    /// In which view it is, if it is in one.
    view: Option<u64>,
}

/// Keeps the page above an on-screen keyboard. Phones shrink only the visible
/// part of the page for one, which no stylesheet can see.
fn fit() {
    let window = window();
    let page = document()
        .document_element()
        .and_then(|root| root.dyn_into::<HtmlElement>().ok());
    let (Some(visible), Some(page)) = (window.visual_viewport(), page) else {
        return;
    };
    let whole = window.inner_height().ok().and_then(|h| h.as_f64());
    // Someone who zooms in also sees less, and must get no smaller page.
    let zoomed = (visible.scale() - 1.).abs() > 0.01;
    let covered = whole.is_some_and(|whole| whole - visible.height() > 1.);
    let style = page.style();
    let _ = if covered && !zoomed {
        style.set_property("--viewport", &px(visible.height()))
    } else {
        style.remove_property("--viewport").map(drop)
    };
}

/// The route of a plain click on a link inside this client. Every other click
/// is the browser's: a new tab, a download, the guest page, another site.
fn followed(event: &MouseEvent) -> Option<Route> {
    let plain = event.button() == 0
        && !event.default_prevented()
        && !(event.ctrl_key() || event.meta_key() || event.shift_key() || event.alt_key());
    let target = event.target()?.dyn_into::<Element>().ok()?;
    let link: HtmlAnchorElement = target.closest("a[href]").ok()??.dyn_into().ok()?;
    let ours = link.origin() == window().location().origin().ok()?
        && !link.has_attribute("download")
        && matches!(link.target().as_str(), "" | "_self")
        // A link to a place in the present page.
        && link.hash().is_empty();
    (plain && ours)
        .then(|| Route::parse(&format!("{}{}", link.pathname(), link.search())))
        .flatten()
}

fn heading() -> Option<HtmlElement> {
    document()
        .query_selector("[data-view]:not([inert]) h1")
        .ok()??
        .dyn_into()
        .ok()
}

pub(crate) fn heading_focused() -> bool {
    let focused = document().active_element();
    focused.is_some() && focused == heading().map(Into::into)
}

thread_local! {
    static WAITING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Names the page after its heading.
fn entitle() {
    if let Some(text) = heading().and_then(|h| h.text_content()) {
        let waiting = WAITING.with_borrow(|waiting| {
            let waiting = waiting.as_ref();
            waiting.map_or_else(String::new, |waiting| format!("({waiting}) "))
        });
        let title = match text.trim() {
            // A page that waits for the server has no name of its own yet.
            "Aulora" => "Aulora".to_owned(),
            name => format!("{name} · Aulora"),
        };
        document().set_title(&format!("{waiting}{title}"));
    }
}

/// A new view starts at its heading, for the keyboard and for screen readers.
fn arrive() {
    entitle();
    let inside = document()
        .active_element()
        .and_then(|e| e.closest("[data-view]:not([inert])").ok().flatten())
        .is_some();
    if !inside && let Some(heading) = heading() {
        let _ = heading.set_attribute("tabindex", "-1");
        let _ = heading.focus();
    }
}
