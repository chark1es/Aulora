//! The app around its windows: what closing and quitting mean, the tray, the
//! menus and links from outside.
use crate::{
    Event,
    calls::{self, BackToCall, Calling, CallsFeature, Float},
    disk,
    instance::Handed,
    lapsed::Lapsed,
    licences::LicencesFeature,
    motion, notices, open,
    people::{Heard, People, Unsaved, id_of, turn},
    saving::{Saving, Waits},
    session::{self, Ends},
    sign_in::SignIn,
    tray, unsaved,
    update::{UpdatesFeature, Updating, Wish},
    window::Windows,
    workspace::{self, WorkspaceFeature},
};
use async_channel::Sender;
use aulora_account::{Account, Accounts, Standing};
use aulora_api::meetings::Meeting;
use aulora_client_notices::Badge;
use aulora_client_update::{Done, Phase};
use aulora_conversation::Say;
use aulora_desktop_board::BoardFeature;
use aulora_desktop_people::Model as Known;
use aulora_drive_gpui::DriveFeature;
use aulora_preferences::{SavedSettings, SettingsFile, diagnostic_run, run_dir};
use aulora_storage::Risk;
use aulora_ui_gpui::{
    AccountRequest, CallRequest, CallState, CloseRequested, MenuState, QuitRequested, RunCommand,
    Shell, ThemeChosen, Which, Work, bind_menu_keys,
    diagnostics::{Level, record},
    dock_menu, features, menu_bar,
    profile::{Pictures, Profile, Server},
    settings::{Saved, Settings, System},
};
use aulora_workspace::Link;
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, ClipboardItem, Entity, EntityId, Focusable,
    PromptButton, PromptLevel, SharedString, Subscription, Window, WindowHandle, WindowId,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// How long the app waits for the disk, before it ends, without a word about it.
const SLOW: Duration = Duration::from_secs(1);
/// How long the system waits for its answer while the disk takes the last words. It needs a few
/// milliseconds for that, and the portal on Linux waits for 700.
const SOON: Duration = Duration::from_millis(400);
/// Whatever it was that somebody wrote.
const REFUSED: &str =
    "This computer couldn’t save everything that you wrote, and that will be lost.";
/// How much longer until somebody can end it all the same.
const LATE: Duration = Duration::from_secs(9);

pub struct Desktop {
    pub windows: Rc<Windows<Shell>>,
    /// A run without the reader's files, tray and questions.
    diagnostic: bool,
    /// Who is signed in. Without it, windows show the sample.
    people: OnceCell<Entity<People>>,
    /// The call that someone is in. The shells show it, and ask it for changes.
    calling: OnceCell<Entity<Calling>>,
    /// The servers that the windows show.
    servers: RefCell<Option<Profile>>,
    /// The people of each server, for the pictures in the frame.
    faces: RefCell<BTreeMap<SharedString, (Entity<Known>, Subscription)>>,
    /// The last window's shell after it closed to the background. It keeps
    /// the call and everything typed for the window that comes next.
    parked: RefCell<Option<Entity<Shell>>>,
    /// Work that has no place any more, in words. Each piece stays until someone has copied it or let
    /// it go, or its account goes.
    refused: RefCell<Vec<Piece>>,
    /// The servers of those that nobody may read at the last look.
    hidden: RefCell<BTreeSet<SharedString>>,
    /// The server of the one that is on screen now.
    offered: RefCell<Option<SharedString>>,
    /// Someone has put that off. It comes back with the next window, when they
    /// come back to one, and before the app ends.
    later: Cell<bool>,
    notices: RefCell<VecDeque<Notice>>,
    /// [`Notice::Kept`] has been said.
    kept: Cell<bool>,
    /// Lets the next window that comes forward do so on Wayland.
    activation: RefCell<Option<String>>,
    /// Links that wait for a window.
    links: RefCell<Vec<Link>>,
    /// What waits for whoever is signed in, once someone can be.
    alerts: OnceCell<Entity<aulora_for_you::Model>>,
    /// The number on the app's icon.
    badge: Cell<Badge>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    tray: RefCell<Option<tray::Tray>>,
    menus: Cell<Option<MenuState>>,
    /// The changed shortcuts that the menu items show now.
    menu_keys: RefCell<Option<String>>,
    /// The window with the question about closing or quitting. There is one
    /// question at a time.
    asking: Cell<Option<AnyWindowHandle>>,
    /// Quit was chosen without a window, and the question needs one.
    quitting: Cell<bool>,
    /// Newer versions of the app. Without it there are none, such as in a test.
    updating: OnceCell<Entity<Updating>>,
    /// The question is about restarting, and not about quitting.
    restarting: Cell<bool>,
    /// The version that somebody wants to have then.
    wanted: RefCell<String>,
    /// What somebody has agreed to lose with this end.
    agreed: RefCell<Stake>,
    /// The app only waits for the disk now, and then ends.
    leaving: Cell<bool>,
    /// The app is about to end, and nobody can begin anything in the windows.
    saving: Cell<Option<Waits>>,
    /// The stores were given all that there is, and have answered. What only the memory has now stays
    /// there. Before that it means nothing, because most of it is on its way.
    settled: Cell<bool>,
    /// Ends that waiting.
    gives_up: RefCell<Option<Sender<()>>>,
    events: Sender<Event>,
}

/// Words that only the app has, for copying. They are their account's: nobody else sees them, nobody
/// at all while its session is over, and they go with it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Piece {
    /// The account's server in the shell. That stays the same after another sign-in.
    server: SharedString,
    text: SharedString,
}

/// What ends with a window or with the app. Ask before either (I-14 Window).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Loss {
    call: bool,
    /// Unfinished forms and message edits.
    work: bool,
    /// Some of that work can't move to another window.
    stuck: bool,
    /// Unsent messages, which all windows share. Those of an account count when its server is left,
    /// or if they are only in memory: everywhere else they are there again after a restart.
    drafts: bool,
    /// What features keep and no server has. Only for leaving a server.
    places: unsaved::There,
    /// The disk refused some of it, such as because it is full. An app that is about to end tries
    /// for the last time, and looks once more after that.
    refused: bool,
    /// Something of a feature is on its way to a server.
    busy: bool,
}

/// What the reader agrees to lose. Windows close and people go on writing while
/// the question is open, so an answer counts only for what it was about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Stake {
    loss: Loss,
    /// The unsaved work of each shell, screen by screen.
    work: Vec<(EntityId, Work)>,
    /// Stands for the unsent messages, and for what a new screen has refused.
    texts: BTreeSet<u64>,
    /// What only the memory has of each account, by its number.
    risks: BTreeSet<(u64, Risk)>,
    /// What was written in an account that is left, also where no window shows it any more. See
    /// [`People::typed`].
    typed: BTreeSet<u64>,
    /// What features have on its way, in their words.
    busy: Vec<SharedString>,
}

/// The work that several tabs have together, if these windows have all of its tabs, or if `all` of
/// it goes in any case.
fn shared(
    shells: &[Entity<Shell>],
    all: bool,
    server: Option<&str>,
    cx: &App,
) -> Vec<(EntityId, Work)> {
    let there = |shell: &Entity<Shell>| {
        let id = shell.entity_id();
        let work = shell.read(cx).shared_work(server, cx).into_iter();
        work.map(move |(what, tabs, work)| (what, tabs, (id, work)))
    };
    let there: Vec<_> = shells.iter().flat_map(there).collect();
    let goes = |what: EntityId, tabs: usize| {
        all || there.iter().filter(|(other, ..)| *other == what).count() >= tabs
    };
    let gone = there.iter().filter(|(what, tabs, _)| goes(*what, *tabs));
    gone.map(|(.., work)| work.clone()).collect()
}

impl Stake {
    /// What else to say in the question.
    fn detail(&self) -> Option<String> {
        let own = self.loss.detail().into_iter();
        let places = unsaved::words(self.loss.places);
        let own = own.chain(places.as_deref());
        let own = own.chain(self.loss.refused.then_some(REFUSED));
        let all: Vec<&str> = own.chain(self.busy.iter().map(|words| &**words)).collect();
        (!all.is_empty()).then(|| all.join(" "))
    }

    /// Adds what only the memory has: messages, and everything else. Before the stores have `answered`
    /// most of it is on its way, so nobody has to hear of it. But whoever hears already that some of
    /// that kind is lost isn't asked about the same words twice. Nothing is added that the question
    /// doesn't name.
    fn add_unwritten(&mut self, answered: bool, [messages, others]: [Vec<u64>; 2]) {
        self.loss.drafts |= answered && !messages.is_empty();
        self.loss.refused |= answered && !others.is_empty();
        if self.loss.drafts {
            self.texts.extend(messages);
        }
        if self.loss.refused {
            self.texts.extend(others);
        }
    }

    /// Whether whoever agreed to this has agreed to `now` as well. It can have
    /// become less.
    fn covers(&self, now: &Self) -> bool {
        let call = self.loss.call || !now.loss.call;
        // The words can say how far it is, so only whether there is something counts.
        let busy = self.loss.busy || !now.loss.busy;
        call && busy
            && now.work.iter().all(|work| self.work.contains(work))
            && now.texts.is_subset(&self.texts)
            && now.risks.is_subset(&self.risks)
            && now.typed.is_subset(&self.typed)
    }
}

/// What the next window has to say, before anything else.
#[derive(Clone, PartialEq, Eq)]
enum Notice {
    /// About an account, such as that its server ended the session.
    Account(String),
    /// This app runs beside another one, and saves nothing.
    Beside,
    /// The question before quitting had no window to be asked in.
    Unasked,
    /// The saved windows can't be used, and stay as they are.
    Kept,
    /// A newer version is ready, or can be loaded.
    Update { version: String, ready: bool },
}

/// What the reader is about to close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// One window of several.
    Window,
    /// The last window, and the app with it.
    LastWindow,
    App,
}

impl Loss {
    /// What closing a window ends, given what it and the app have.
    fn closing(last: bool, quits: bool, has: Self) -> Self {
        if last && !quits {
            // The next window goes on with all the rest.
            return Self {
                work: has.stuck,
                stuck: has.stuck,
                ..Self::default()
            };
        }
        Self {
            // Another window keeps the call and the drafts.
            call: has.call && last,
            work: has.work,
            stuck: has.stuck,
            drafts: has.drafts && last,
            places: if last { has.places } else { Default::default() },
            refused: has.refused && last,
            busy: has.busy && last,
        }
    }

    fn detail(self) -> Option<&'static str> {
        match (self.work, self.drafts) {
            (true, true) => Some("Unsent messages and unfinished changes will be lost."),
            (true, false) => Some("Unfinished forms and message edits will be lost."),
            (false, true) => Some("Unsent messages will be lost."),
            (false, false) => None,
        }
    }

    /// The question, and the answer that goes ahead. `None` if nothing is lost.
    fn question(self, ending: Ending) -> Option<(&'static str, &'static str)> {
        let only_busy = self.busy && !self.work && !self.drafts && !self.refused;
        Some(match (self.call, ending) {
            _ if self == Self::default() => return None,
            (true, Ending::App) => ("Leave the call and quit Aulora?", "Leave and quit"),
            (true, _) => ("Leave the call and close Aulora?", "Leave and close"),
            (false, Ending::App) if only_busy => {
                ("Quit Aulora before everything has arrived?", "Quit anyway")
            }
            (false, _) if only_busy => (
                "Close Aulora before everything has arrived?",
                "Close anyway",
            ),
            (false, Ending::App) => (
                "Quit Aulora without saving your changes?",
                "Discard and quit",
            ),
            (false, Ending::LastWindow) => (
                "Close Aulora without saving your changes?",
                "Discard and close",
            ),
            (false, Ending::Window) => (
                "Close this window without saving your changes?",
                "Discard and close",
            ),
        })
    }
}

/// The servers that someone signed out of, or whose workspace they lost.
fn left(before: &Profile, now: &Profile) -> Vec<SharedString> {
    let left = |server: &&Server| {
        let now = now.servers.iter().find(|it| it.id == server.id);
        now.is_none_or(|now| server.member && !now.member)
    };
    let left = before.servers.iter().filter(left);
    left.map(|server| server.id.clone()).collect()
}

fn show_servers(shell: &mut Shell, profile: Profile, cx: &mut gpui::Context<Shell>) {
    if let Err(error) = shell.set_profile(profile, cx) {
        record(Level::Error, "accounts", format!("servers: {error:?}"));
    }
}

/// Whether nobody is using the app right now, further up in the same thread. A system can ask in the
/// middle of anything, and GPUI only says this for a window. There is none with this ID.
fn is_free(app: &AsyncApp) -> bool {
    let nobody = WindowHandle::<Shell>::new(WindowId::from(0));
    let looked = app.clone().update_window(nobody.into(), |_, _, _| ());
    looked.is_err_and(|error| error.to_string() == "window not found")
}

impl Desktop {
    pub fn new(windows: Rc<Windows<Shell>>, events: Sender<Event>, cx: &mut App) -> Rc<Self> {
        let desktop = Self::idle(windows, events, diagnostic_run());
        if !desktop.diagnostic {
            desktop.clone().keep_settings(cx);
            desktop.clone().take_commands(cx);
            desktop.watch_session(cx);
            desktop.clone().sign_in(cx);
            desktop.keep_updated(Updating::start(run_dir(), cx), cx);
            motion::watch(&desktop.events);
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            match tray::Tray::start(CallState::default(), desktop.events.clone()) {
                Ok(tray) => {
                    desktop.tray.replace(Some(tray));
                    #[cfg(target_os = "windows")]
                    desktop.watch_tray(cx);
                }
                Err(error) => record(Level::Warning, "tray", error),
            }
        }
        desktop
    }

    /// Windows doesn't tell when the icon goes or comes back. The question is
    /// cheap, and the answer matters most while there is no window.
    #[cfg(target_os = "windows")]
    fn watch_tray(self: &Rc<Self>, cx: &mut App) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(3);
        let desktop = Rc::downgrade(self);
        cx.spawn(async move |cx| {
            while let Some(desktop) = desktop.upgrade() {
                let changed = desktop.tray.borrow().as_ref().and_then(tray::Tray::look);
                if let Some(present) = changed {
                    cx.update(|cx| desktop.handle(Event::TrayPresent(present), cx));
                }
                drop(desktop);
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
    }

    /// Follows its windows, without anything from outside them.
    fn idle(windows: Rc<Windows<Shell>>, events: Sender<Event>, diagnostic: bool) -> Rc<Self> {
        let desktop = Rc::new(Self {
            windows,
            diagnostic,
            people: OnceCell::new(),
            calling: OnceCell::new(),
            servers: RefCell::default(),
            faces: RefCell::default(),
            parked: RefCell::default(),
            refused: RefCell::default(),
            hidden: RefCell::default(),
            offered: RefCell::default(),
            later: Cell::default(),
            notices: RefCell::default(),
            kept: Cell::default(),
            activation: RefCell::default(),
            links: RefCell::default(),
            alerts: OnceCell::new(),
            badge: Cell::default(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            tray: RefCell::default(),
            menus: Cell::default(),
            menu_keys: RefCell::default(),
            asking: Cell::default(),
            quitting: Cell::default(),
            updating: OnceCell::new(),
            restarting: Cell::default(),
            agreed: RefCell::default(),
            leaving: Cell::default(),
            saving: Cell::default(),
            settled: Cell::default(),
            wanted: RefCell::default(),
            gives_up: RefCell::default(),
            events,
        });
        let this = Rc::downgrade(&desktop);
        desktop.windows.when_empty(move |view, waits, cx| {
            let desktop = this.upgrade();
            desktop.is_some_and(|desktop| desktop.park(view, waits, cx))
        });
        desktop
    }

    /// The system ends the app in the same way as its person does: with the same question, and once
    /// the disk has everything.
    pub(crate) fn watch_session(self: &Rc<Self>, cx: &App) {
        let (desktop, app) = (Rc::downgrade(self), cx.to_async());
        let ends = move || {
            let Some(desktop) = desktop.upgrade() else {
                return Ends::Now;
            };
            if desktop.leaving.get() {
                return Ends::AfterSaving;
            }
            // While the app is busy this can't be known. Then it looks a moment later, and asks if
            // there is anything to ask.
            if !is_free(&app) {
                return Ends::AfterSaving;
            }
            desktop.how_it_ends(&app)
        };
        session::watch(ends, self.events.clone());
    }

    /// Hands the disk what it doesn't have yet, and gives it a moment for that. So a system that
    /// ends an app where nothing is left to save never waits.
    fn how_it_ends(&self, app: &AsyncApp) -> Ends {
        let loses = |cx: &App| self.losing(None, cx).1.loss != Loss::default();
        let people = self.people.get();
        let answered = app.update(|cx| {
            if loses(cx) {
                return None;
            }
            // Whoever waits for an answer of a store can still have the next words for it.
            let answered = people.is_none_or(|people| people.read(cx).is_answered());
            aulora_ui_gpui::end_word(cx);
            if let Some(people) = people {
                people.update(cx, |people, cx| people.write_again(cx));
            }
            aulora_feature::rest(cx, |_| {});
            Some(answered)
        });
        let Some(answered) = answered else {
            return Ends::Asks;
        };
        // By now every model has handed over what it had.
        app.update(|cx| {
            let saved = answered && people.is_none_or(|people| people.read(cx).is_saved(SOON));
            // These are two lists, and both are there without anything in them.
            let all_written = self.unwritten(cx).iter().all(Vec::is_empty);
            if loses(cx) {
                // The disk didn't take it.
                Ends::Asks
            } else if saved && disk::is_quiet(cx) && all_written {
                Ends::Now
            } else {
                Ends::AfterSaving
            }
        })
    }

    /// Whether there can be anything that the disk doesn't have yet. Without an account there isn't.
    fn writes(&self, cx: &App) -> bool {
        let people = self.people.get().map(|people| people.read(cx));
        people.is_some_and(|people| people.is_leaving() || !people.accounts().all().is_empty())
    }

    /// There is no window any more. Keeps the app running if there is a way back,
    /// and otherwise lets it end, unless a window is still opening (`waits`).
    fn park(self: &Rc<Self>, view: Option<Entity<Shell>>, waits: bool, cx: &mut App) -> bool {
        let goes_on = self.keep(view, cx);
        self.count_windows(cx);
        // Only the call's own window can be left. The app ends once the call has been left.
        let calling = self.calling.get();
        let in_call = calling.is_some_and(|calling| calling.read(cx).is_busy());
        if !goes_on && in_call && self.windows.count() == 0 {
            self.restarting.set(false);
            self.end(Stake::default(), cx);
            return true;
        }
        if !goes_on && !waits {
            // Whoever closes the last window ends the app, also after a restart that they
            // thought better of.
            self.restarting.set(false);
            if self.saving.get() == Some(Waits::Late) {
                self.give_up_saving();
            }
            // It goes on until the disk has everything. If there is anything to lose then, nobody
            // has said yes to that, and the question gets a window.
            return self.end(Stake::default(), cx);
        }
        goes_on
    }

    /// Whoever calls is shown in a window, or else in a notice of the system. Only one of the
    /// two rings, and both have to know which before the next call.
    fn count_windows(&self, cx: &mut App) {
        if let Some(calling) = self.calling.get().cloned() {
            // This window is still opening or closing.
            cx.defer(move |cx| calling.update(cx, |calling, cx| calling.look_at_windows(cx)));
        }
    }

    fn keep(&self, view: Option<Entity<Shell>>, cx: &mut App) -> bool {
        if self.diagnostic {
            return false;
        }
        if Settings::get(cx).quits_on_close() {
            // Closing a window asked about everything. A window that never
            // opened asked nobody, so what it was meant to take has to stay.
            let unasked = view.is_none() && self.losing(None, cx).1.loss != Loss::default();
            if unasked {
                self.say_unasked();
            }
            return unasked;
        }
        if let Some(view) = view {
            self.parked.replace(Some(view));
        }
        if let Some(people) = self.people.get() {
            people.update(cx, |people, cx| people.shown(false, cx));
        }
        self.refresh(cx);
        self.parked.borrow().is_some()
    }

    /// A shell whose session the next window shares.
    pub fn peer(&self) -> Option<Entity<Shell>> {
        let open = self.windows.views().into_iter().next();
        open.or_else(|| self.parked())
    }

    /// The shell without a window that the next window goes on with.
    pub fn parked(&self) -> Option<Entity<Shell>> {
        self.parked.borrow().clone()
    }

    pub fn is_diagnostic(&self) -> bool {
        self.diagnostic
    }

    #[cfg(test)]
    pub(crate) fn calling(&self) -> Entity<Calling> {
        self.calling.get().unwrap().clone()
    }

    fn shells(&self) -> Vec<Entity<Shell>> {
        let mut all = self.windows.views();
        all.extend(self.parked.borrow().clone());
        all
    }

    /// The state of the call, which every window shares.
    fn call(&self, cx: &App) -> CallState {
        self.peer()
            .map(|shell| shell.read(cx).call_state(cx))
            .unwrap_or_default()
    }

    /// The window in front, or else any.
    fn front(&self, cx: &App) -> Option<WindowHandle<Shell>> {
        let open = self.windows.handles();
        // The system can still name one that has just closed.
        let active = cx.active_window().filter(|it| open.contains(it));
        active.or(open.first().copied())?.downcast()
    }

    /// Follows a new window's shell, which has taken over the parked one. What
    /// its screens `refused` of that is shown next.
    pub fn attach(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        refused: Vec<(SharedString, SharedString)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.diagnostic {
            cx.subscribe(shell, |_, _: &QuitRequested, cx| cx.quit())
                .detach();
            window
                .subscribe(shell, cx, |_, _: &CloseRequested, window, _| {
                    window.remove_window()
                })
                .detach();
            return;
        }
        // Closing its window asked about whatever can't move at all.
        self.parked.take();
        let refused = refused.into_iter();
        let refused = refused.map(|(server, text)| Piece { server, text });
        self.refused.borrow_mut().extend(refused);
        let desktop = self.clone();
        cx.observe(shell, move |_, cx| desktop.refresh(cx)).detach();
        let desktop = self.clone();
        cx.subscribe(shell, move |_, _: &QuitRequested, cx| {
            desktop.request_quit(cx)
        })
        .detach();
        self.attach_account(shell, window, cx);
        if let Some(calling) = self.calling.get().cloned() {
            // Not of the window: the tray asks a shell that has none.
            cx.subscribe(shell, move |_, request: &CallRequest, cx| {
                let request = *request;
                calling.update(cx, |calling, cx| calling.asked(request, cx));
            })
            .detach();
        }
        if let Some((people, calling)) = self.people.get().zip(self.calling.get()) {
            let (people, calling) = (people.clone(), calling.clone());
            let own = shell.downgrade();
            let float = cx.new(|cx| Float::new(people, calling, own, cx));
            shell.update(cx, |shell, cx| shell.set_float(Some(float.into()), cx));
            self.count_windows(cx);
        }
        self.cover_saving(shell, window, cx);
        let desktop = self.clone();
        window
            .subscribe(shell, cx, move |shell, _: &CloseRequested, window, cx| {
                if desktop.request_close(&shell, window, cx) {
                    window.remove_window();
                }
            })
            .detach();
        // The window manager's own ways to close, such as Alt+F4.
        let (desktop, closing) = (self.clone(), shell.downgrade());
        window.on_window_should_close(cx, move |window, cx| {
            let shell = closing.upgrade();
            shell.is_none_or(|shell| desktop.request_close(&shell, window, cx))
        });
        // The setting can change while another app is in front.
        let desktop = self.clone();
        shell.update(cx, |_, cx| {
            cx.observe_window_activation(window, move |_, window, cx| {
                if let Some(alerts) = desktop.alerts() {
                    // What someone sees now. This window can't be asked before it is done.
                    cx.defer(move |cx| alerts.update(cx, |alerts, cx| alerts.look_around(cx)));
                }
                if !window.is_window_active() {
                    return;
                }
                motion::watch(&desktop.events);
                // Somebody comes back, and isn't in the middle of a sentence.
                let told = desktop.clone();
                cx.defer(move |cx| told.tell_of_update(cx));
                if let Some(people) = desktop.people.get().cloned() {
                    // It can change the shell, which is busy now.
                    cx.defer(move |cx| people.update(cx, |people, cx| people.nudge(cx)));
                }
                if !desktop.refused.borrow().is_empty() {
                    desktop.later.set(false);
                    let desktop = desktop.clone();
                    cx.defer(move |cx| {
                        desktop.tell(cx);
                    });
                }
            })
            .detach();
        });
        self.refresh(cx);
    }

    /// Connects the app to servers. Until someone is signed in, windows show the page for
    /// that.
    fn sign_in(self: Rc<Self>, cx: &mut App) {
        let people = match People::start(run_dir(), cx) {
            Ok(people) => people,
            Err(error) => {
                record(Level::Error, "accounts", format!("start: {error}"));
                return;
            }
        };
        self.connect(people, cx);
    }

    /// Lets the pages of the meetings join, and doors that open.
    fn join_meetings(self: &Rc<Self>, cx: &mut App) {
        let desktop = Rc::downgrade(self);
        let join = move |server: &str, meeting: &Meeting, cx: &mut App| {
            let (desktop, server, meeting) = (desktop.clone(), server.to_owned(), meeting.clone());
            // Whoever calls this can be what it would change.
            cx.defer(move |cx| {
                let Some(desktop) = desktop.upgrade() else {
                    return;
                };
                let account = desktop.people.get().and_then(|people| {
                    let account = people.read(cx).account(&server)?;
                    Some(account.number)
                });
                let Some((calling, number)) = desktop.calling.get().zip(account) else {
                    return;
                };
                let goes = calling.update(cx, |calling, cx| calling.meet_at(number, &meeting, cx));
                let link = calls::home().and_then(|home| Link::new(&server, home, None).ok());
                if let Some(link) = link.filter(|_| goes) {
                    desktop.follow(&link.to_string(), cx);
                } else {
                    // The question is in the corner of each window.
                    desktop.show(cx);
                }
            });
        };
        cx.set_global(aulora_ui_connections::Join(Box::new(join)));
    }

    pub(crate) fn connect(self: &Rc<Self>, people: Entity<People>, cx: &mut App) {
        features::register(LicencesFeature);
        features::register(WorkspaceFeature(people.clone()));
        let calling = Calling::new(people.clone(), cx);
        features::register(CallsFeature(people.clone(), calling.clone()));
        let desktop = Rc::downgrade(self);
        cx.observe(&calling, move |calling, cx| {
            // One shell tells all the others.
            if let Some(peer) = desktop.upgrade().and_then(|desktop| desktop.peer()) {
                let call = calling.read(cx).shown(cx);
                peer.update(cx, |shell, cx| shell.show_call(call, cx));
            }
        })
        .detach();
        let desktop = Rc::downgrade(self);
        cx.subscribe(&calling, move |_, BackToCall(server), cx| {
            let link = calls::home().and_then(|home| Link::new(server, home, None).ok());
            if let Some((desktop, link)) = desktop.upgrade().zip(link) {
                desktop.follow(&link.to_string(), cx);
            }
        })
        .detach();
        let _ = self.calling.set(calling);
        // Every section of its own, one a line.
        features::register(BoardFeature::default());
        features::register(DriveFeature);
        aulora_ui_connections::install();
        self.join_meetings(cx);
        let choose = |host: &features::Host, chosen, cx: &mut App| {
            aulora_ui_connections::choose_from_github(host, chosen, cx)
        };
        cx.set_global(aulora_desktop_board::FromGitHub(Box::new(choose)));
        let desktop = Rc::downgrade(self);
        let rescue = move |number, words, cx: &mut App| {
            if let Some(desktop) = desktop.upgrade() {
                desktop.rescue(number, words, cx);
            }
        };
        aulora_feature::on_rescue(rescue, cx);
        let desktop = Rc::downgrade(self);
        let keep = move |number, cx: &mut App| {
            if let Some(desktop) = desktop.upgrade() {
                desktop.keep_unwritten(number, cx);
            }
        };
        aulora_feature::on_lapse(keep, cx);
        aulora_settings_desktop::register();
        aulora_desktop_people::register();
        aulora_desktop_notes::register();
        let desktop = Rc::downgrade(self);
        let mut kept: Vec<u64> = vec![];
        let mut away: Vec<u64> = vec![];
        cx.observe(&people, move |people, cx| {
            // This runs often, and the accounts are mostly the same.
            let all = people.read(cx).accounts().all();
            if !all
                .iter()
                .map(|account| account.number)
                .eq(kept.iter().copied())
            {
                kept = all.iter().map(|account| account.number).collect();
                for server in all.iter().filter_map(id_of).collect::<Vec<_>>() {
                    aulora_ui_connections::keep(&server, cx);
                }
            }
            let all = people.read(cx).accounts().all().iter();
            let outside = all.filter(|own| own.lists.standing() == Standing::Outside);
            let outside: Vec<u64> = outside.map(|own| own.number).collect();
            for &account in &outside {
                aulora_drive_gpui::left(account, cx);
                if !away.contains(&account) {
                    workspace::left(account, cx);
                }
            }
            away = outside;
            if let Some(desktop) = desktop.upgrade() {
                desktop.follow_people(cx);
            }
        })
        .detach();
        let desktop = Rc::downgrade(self);
        cx.subscribe(&people, move |_, heard: &Heard, cx| {
            if let (Some(desktop), Say::Rescue { words, .. }) = (desktop.upgrade(), &heard.say) {
                // The same notice as for other work that has no place any more. It is asked
                // for each piece, and nothing goes before that.
                let words = words.iter().map(|one| one.text.clone()).collect();
                desktop.rescue(heard.number, words, cx);
            }
        })
        .detach();
        let _ = self.people.set(people.clone());
        let alerts = notices::start(self, self.events.clone(), cx);
        notices::follow_past(self, &people, &alerts, cx);
        if let Some(calling) = self.calling.get() {
            let alerts = alerts.clone();
            calling.update(cx, |calling, cx| calling.follow_alerts(alerts, cx));
        }
        let looking = alerts.downgrade();
        cx.observe(&people, move |people, cx| {
            // An answer to the accounts themselves is told to nobody.
            let _ = looking.update(cx, |alerts, cx| {
                let people = people.clone();
                if alerts.is_behind(people.read(cx).accounts()) {
                    alerts.look(cx);
                }
            });
        })
        .detach();
        let _ = self.alerts.set(alerts);
    }

    /// Follows the newer versions of the app, and restarts for one when somebody agrees.
    pub(crate) fn keep_updated(self: &Rc<Self>, updating: Entity<Updating>, cx: &mut App) {
        features::register(UpdatesFeature(updating.clone()));
        let desktop = Rc::downgrade(self);
        cx.subscribe(&updating, move |_, wish: &Wish, cx| {
            let Some(desktop) = desktop.upgrade() else {
                return;
            };
            let wish = wish.clone();
            // The window that asks is busy now.
            cx.defer(move |cx| match wish {
                Wish::Restart(version) => desktop.request_restart_to(version, cx),
                Wish::Finish(done) => desktop.finish_update(done, cx),
                Wish::Stay => desktop.release(cx),
            });
        })
        .detach();
        let _ = self.updating.set(updating);
    }

    /// Says once that there is a newer version. During a call it can wait.
    fn tell_of_update(self: &Rc<Self>, cx: &mut App) {
        if self.in_call(cx) {
            return;
        }
        let Some(updating) = self.updating.get().cloned() else {
            return;
        };
        if let Some((phase, version)) = updating.update(cx, |it, _| it.take_news()) {
            let ready = phase == Phase::Ready;
            let mut notices = self.notices.borrow_mut();
            // Nobody has to hear of an older one any more.
            notices.retain(|notice| !matches!(notice, Notice::Update { .. }));
            notices.push_back(Notice::Update { version, ready });
            drop(notices);
            self.go_on(cx);
        }
    }

    /// Whether there is a call, or somebody is just joining one. The menus only know of it once
    /// the server has let them in.
    fn in_call(&self, cx: &App) -> bool {
        let calling = self.calling.get();
        self.call(cx).active || calling.is_some_and(|calling| calling.read(cx).is_busy())
    }

    /// Somebody agreed to the version that is ready now.
    #[cfg(test)]
    pub(crate) fn request_restart(self: &Rc<Self>, cx: &mut App) {
        let version = self.updating.get().and_then(|it| it.read(cx).offered());
        self.request_restart_to(version.unwrap_or_default(), cx);
    }

    /// Somebody agreed to this version. Asks first if anything would be lost, and never ends a
    /// call.
    pub(crate) fn request_restart_to(self: &Rc<Self>, version: String, cx: &mut App) {
        let Some(updating) = self.updating.get() else {
            return;
        };
        // One press is enough while it still waits for the disk.
        if self.saving.get().is_some() || self.in_call(cx) {
            return;
        }
        if updating.read(cx).offered().as_ref() != Some(&version) {
            // They were asked about another one.
            return self.tell_of_update(cx);
        }
        self.wanted.replace(version);
        self.restarting.set(true);
        self.settled.set(false);
        self.leave(cx);
    }

    /// The new version is in its place, or its installer waits for this app to end.
    fn finish_update(self: &Rc<Self>, done: Done, cx: &mut App) {
        self.hold(Waits::Installing, cx);
        let path = match done {
            // The installer closes the app in any case. Nobody could begin anything since the look
            // right before it.
            Done::Quit => {
                let desktop = self.clone();
                return self.once_saved(cx, move |cx| desktop.quit_now(cx));
            }
            Done::Restart(path) => path,
        };
        if let Some(path) = path {
            cx.set_restart_path(path);
        }
        // Something of a server can have begun while the system asked for a password.
        let desktop = self.clone();
        self.once_saved(cx, move |cx| {
            let now = desktop.losing(None, cx).1;
            if !desktop.in_call(cx) && desktop.agreed.borrow().covers(&now) {
                desktop.close_alerts(cx, |cx| {
                    session::agree();
                    cx.restart();
                });
            } else {
                // The new version comes with the next start.
                desktop.release(cx);
            }
        });
    }

    fn quit_now(&self, cx: &mut App) {
        self.close_alerts(cx, |cx| {
            session::agree();
            cx.quit();
        });
    }

    /// Shows a new window what the others show. The first one leaves the sample.
    pub fn dress(&self, shell: &Entity<Shell>, first: bool, cx: &mut App) {
        let Some(people) = self.people.get().filter(|_| first) else {
            return;
        };
        let profile = people.read(cx).profile();
        self.servers.replace(Some(profile.clone()));
        shell.update(cx, |shell, cx| {
            shell.leave_sample(cx);
            show_servers(shell, profile, cx);
        });
    }

    fn attach_account(self: &Rc<Self>, shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
        let Some(people) = self.people.get().cloned() else {
            return;
        };
        self.cover(shell, window, cx);
        self.stand_in(shell, window, cx);
        let desktop = self.clone();
        window
            .subscribe(
                shell,
                cx,
                move |shell, request: &AccountRequest, window, cx| match request {
                    AccountRequest::Add => {
                        let id = window.window_handle().window_id();
                        let people = desktop.people.get().cloned();
                        // It covers the window that is asking.
                        cx.defer(move |cx| {
                            if let Some(people) = people {
                                people.update(cx, |people, cx| people.add(id, cx));
                            }
                        });
                    }
                    leaves @ (AccountRequest::SignOut | AccountRequest::Delete) => {
                        desktop.ask_to_leave(&shell, *leaves, window, cx);
                    }
                },
            )
            .detach();
        cx.defer(move |cx| people.update(cx, |people, cx| people.shown(true, cx)));
    }

    /// Someone signed in or out, or a server said its name.
    fn follow_people(self: &Rc<Self>, cx: &mut App) {
        let Some(people) = self.people.get().cloned() else {
            return;
        };
        self.look_after_pieces(&people, cx);
        if let Some(updating) = self.updating.get() {
            let online = people.read(cx).accounts().all().iter();
            let online = online.filter(|account| account.is_online());
            let online = online.map(|account| account.kept.origin.clone()).collect();
            updating.update(cx, |it, cx| it.follow(online, cx));
        }
        let mut profile = people.read(cx).profile();
        self.add_pictures(&people, &mut profile, cx);
        for server in &profile.servers {
            // Sends what an earlier start couldn't save, and loads nothing else.
            aulora_desktop_notes::attend(&server.id, cx);
        }
        let shown = self.servers.borrow().as_ref() == Some(&profile);
        if !shown && let Some(peer) = self.peer() {
            let before = self.servers.replace(Some(profile.clone()));
            let gone = before.map(|before| left(&before, &profile));
            // All windows share it.
            peer.update(cx, |shell, cx| show_servers(shell, profile, cx));
            if let Some(gone) = gone.filter(|gone| !gone.is_empty()) {
                self.windows.forget(&gone, cx);
            }
        }
        // How 1.x looked. From here on it is a choice like any other.
        if let Some(peer) = self.peer()
            && let Some(theme) = people.update(cx, |people, _| people.take_past_theme())
        {
            peer.update(cx, |shell, cx| {
                shell.restore_theme(theme, cx);
                cx.emit(ThemeChosen(theme));
            });
        }
        let arrived = people.update(cx, |people, _| people.take_arrived());
        for window in self.windows.handles() {
            let _ = window.update(cx, |root, window, cx| {
                let Ok(shell) = root.downcast::<Shell>() else {
                    return;
                };
                self.cover(&shell, window, cx);
                self.stand_in(&shell, window, cx);
                if let Some((at, id)) = &arrived
                    && *at == window.window_handle().window_id()
                {
                    shell.update(cx, |shell, cx| shell.show_server_of(id, window, cx));
                }
            });
        }
        let front = self.front(cx);
        let shown = front.and_then(|front| front.read(cx).ok()?.shown_server(cx));
        let said = people.update(cx, |people, _| people.take_said(shown.as_ref()));
        if !said.is_empty() {
            let said = said.into_iter().map(Notice::Account);
            self.notices.borrow_mut().extend(said);
            self.go_on(cx);
        }
    }

    /// The logo of each workspace, and the picture of whoever is signed in there.
    fn add_pictures(self: &Rc<Self>, people: &Entity<People>, profile: &mut Profile, cx: &mut App) {
        let mut faces = self.faces.take();
        faces.retain(|id, _| profile.servers.iter().any(|server| server.id == *id));
        for server in &profile.servers {
            let account = people.read(cx).account(&server.id);
            let Some((number, me)) = account.map(|it| (it.number, it.kept.user.clone())) else {
                continue;
            };
            let known = faces.get(&server.id).map(|(known, _)| known.clone());
            // Whoever signed in again has another number.
            let known = known.filter(|known| known.read(cx).number() == number);
            let known = known.or_else(|| {
                let access = aulora_feature::account(&server.id, cx)?;
                let known = Known::of(&access, cx);
                let desktop = Rc::downgrade(self);
                let follows = cx.observe(&known, move |_, cx| {
                    if let Some(desktop) = desktop.upgrade() {
                        desktop.follow_people(cx);
                    }
                });
                let view = people.entity_id();
                known.update(cx, |known, cx| known.frame(view, me.clone(), cx));
                faces.insert(server.id.clone(), (known.clone(), follows));
                Some(known)
            });
            let Some(known) = known else { continue };
            let known = known.read(cx);
            let pictures = Pictures {
                logo: known.logo(cx),
                face: Some(known.drawing(&me)),
            };
            profile.pictures.insert(server.id.clone(), pictures);
        }
        self.faces.replace(faces);
    }

    /// Puts the page for signing in over the window, or takes it away.
    fn cover(&self, shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
        if self.saving.get().is_some() {
            return;
        }
        let Some(people) = self.people.get() else {
            return;
        };
        let covers = people.read(cx).covers(window.window_handle().window_id());
        if covers == shell.read(cx).has_cover() {
            return;
        }
        let page = covers.then(|| {
            let (people, weak) = (people.clone(), shell.downgrade());
            let page = cx.new(|cx| SignIn::new(people, weak, window, cx));
            let first = page.read(cx).first(cx);
            (page.into(), first)
        });
        shell.update(cx, |shell, cx| shell.set_cover(page, window, cx));
    }

    /// Shows the way back in the place of what belongs to an account whose session is over, and that
    /// somebody is signing out.
    fn stand_in(&self, shell: &Entity<Shell>, window: &Window, cx: &mut App) {
        let Some(people) = self.people.get() else {
            return;
        };
        let all = people.read(cx).accounts().all().iter();
        let known = people.read(cx);
        let is_over =
            |own: &Account| own.lapse().is_some() || own.is_leaving() || known.is_held(own.number);
        let all = all.filter_map(|own| Some((id_of(own)?, is_over(own))));
        for (server, lapsed) in all.collect::<Vec<_>>() {
            if lapsed == shell.read(cx).has_stand_in(&server) {
                continue;
            }
            let page = lapsed.then(|| {
                let (people, weak) = (people.clone(), shell.downgrade());
                let window = window.window_handle().window_id();
                let page = cx.new(|cx| Lapsed::new(people, weak, window, server.clone(), cx));
                let first = page.read(cx).first();
                (page.into(), first)
            });
            shell.update(cx, |shell, cx| shell.set_stand_in(&server, page, cx));
        }
    }

    /// Takes words of this account that have no place any more. Whoever has left takes theirs along.
    fn rescue(self: &Rc<Self>, number: u64, words: Vec<String>, cx: &mut App) {
        let people = self.people.get().map(|people| people.read(cx).accounts());
        let account = people.and_then(|all| all.account(number));
        let account = account.filter(|own| !own.is_leaving());
        let Some(server) = account.and_then(id_of) else {
            return;
        };
        let words = words.into_iter().filter(|text| !text.trim().is_empty());
        self.refused.borrow_mut().extend(words.map(|text| Piece {
            server: server.clone(),
            text: text.into(),
        }));
        if !self.may_read(&server, cx) {
            self.hidden.borrow_mut().insert(server);
        }
        self.go_on(cx);
    }

    /// The session of this account has just ended, and the features are about to let go of all that
    /// they have. Whatever no store took is offered once somebody has signed in again.
    fn keep_unwritten(self: &Rc<Self>, number: u64, cx: &mut App) {
        let Some(people) = self.people.get().cloned() else {
            return;
        };
        let words = unsaved::words_of(number, cx);
        let server = people.read(cx).accounts().account(number).and_then(id_of);
        let Some(server) = server.filter(|_| !words.is_empty()) else {
            return;
        };
        let texts = words.iter().map(|own| own.text.clone()).collect();
        self.rescue(number, texts, cx);
        let desktop = self.clone();
        cx.spawn(async move |cx| {
            // Some of it was only on its way, or is given to the store right after this. Then it is
            // there again by itself.
            let has = cx.update(|cx| people.read(cx).stored(number, words));
            for text in has.recv().await.unwrap_or_default() {
                // One for each, because the same words can also belong somewhere that has refused them.
                desktop.drop_refused(&Piece {
                    server: server.clone(),
                    text: text.into(),
                });
            }
        })
        .detach();
    }

    /// Whether somebody is signed in to this server, and so may read what was written there.
    fn may_read(&self, server: &str, cx: &App) -> bool {
        // Without accounts there is only the sample.
        self.people.get().is_none_or(|people| {
            let account = people.read(cx).account(server);
            account.is_some_and(|own| own.lapse().is_none() && !own.is_leaving())
        })
    }

    /// The pieces that somebody may read now.
    fn pieces(&self, cx: &App) -> Vec<Piece> {
        let all = self.refused.borrow();
        let all = all.iter().filter(|own| self.may_read(&own.server, cx));
        all.cloned().collect()
    }

    /// Stands for each piece, or for those of this server.
    fn piece_marks(&self, server: Option<&str>) -> Vec<u64> {
        let all = self.refused.borrow();
        let all = all
            .iter()
            .filter(|own| server.is_none_or(|it| *own.server == *it));
        let marks = all.map(|own| {
            let mut mark = DefaultHasher::new();
            own.hash(&mut mark);
            mark.finish()
        });
        marks.collect()
    }

    /// Somebody can have left, have to sign in again, or have done that.
    fn look_after_pieces(self: &Rc<Self>, people: &Entity<People>, cx: &mut App) {
        if !people.read(cx).accounts().is_ready() {
            return;
        }
        self.refused.borrow_mut().retain(|own| {
            let account = people.read(cx).account(&own.server);
            account.is_some_and(|own| !own.is_leaving())
        });
        let there: BTreeSet<_> = {
            let all = self.refused.borrow();
            all.iter().map(|own| own.server.clone()).collect()
        };
        let (open, hidden): (BTreeSet<_>, _) = there
            .into_iter()
            .partition(|server| self.may_read(server, cx));
        let before = self.hidden.replace(hidden);
        if !open.is_disjoint(&before) {
            self.later.set(false);
            let desktop = self.clone();
            cx.defer(move |cx| {
                desktop.tell(cx);
            });
        }
        let offered = self.offered.borrow().clone();
        if let Some(window) = self.asking.get()
            && offered.is_some_and(|server| !self.may_read(&server, cx))
        {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, w, cx| aulora_ui_gpui::withdraw_question(w, cx));
            });
        }
    }

    /// What signing out of a server would lose, in every window.
    fn lost_with(&self, server: &str, cx: &App) -> Stake {
        let mut stake = Stake::default();
        for shell in self.shells() {
            let (id, shell) = (shell.entity_id(), shell.read(cx));
            let work = shell.work_on(server, cx).into_iter();
            stake.work.extend(work.map(|work| (id, work)));
            stake.texts.extend(shell.unsent_on(server, cx));
        }
        if let Some(people) = self.people.get().map(|people| people.read(cx))
            && let Some(account) = people.account(server)
        {
            stake.texts.extend(people.unsent_mark(account.number));
            stake.typed = people.typed(account.number);
        }
        let shared = shared(&self.shells(), true, Some(server), cx);
        stake.work.extend(shared);
        stake.loss.work = !stake.work.is_empty();
        stake.loss.drafts = !stake.texts.is_empty();
        let account = self
            .people
            .get()
            .and_then(|people| people.read(cx).account(server));
        if let Some(account) = account {
            let (there, marks) = unsaved::now(account.number, cx);
            stake.loss.places = there;
            stake.texts.extend(marks);
        }
        let pieces = self.piece_marks(Some(server));
        stake.loss.work |= !pieces.is_empty();
        stake.texts.extend(pieces);
        stake.busy = features::busy(server, cx);
        stake.loss.busy = !stake.busy.is_empty();
        stake
    }

    /// Before signing out or deleting the account. It always asks, since the server's content
    /// goes from this computer. Nobody asks again once the account is gone.
    fn ask_to_leave(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        leaves: AccountRequest,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(people) = self.people.get().cloned() else {
            return;
        };
        let Some(server) = shell.read(cx).shown_server(cx) else {
            return;
        };
        let known = people.read(cx);
        let account = known.account(&server);
        let Some((number, name)) = account.map(|it| (it.number, known.name_of(it))) else {
            return;
        };
        // What is written where nobody looks is only in the store.
        let answer = people.read(cx).unsaved(number);
        let (desktop, shell) = (self.clone(), shell.downgrade());
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let kept = answer.recv().await.unwrap_or_default();
            let _ = handle.update(cx, |_, window, cx| {
                let Some(shell) = shell.upgrade() else {
                    return;
                };
                // Someone can have gone to another server meanwhile.
                if shell.read(cx).shown_server(cx).as_ref() == Some(&server) {
                    let who = (server, number, name);
                    desktop.put_question(&shell, leaves, who, kept, window, cx);
                }
            });
        })
        .detach();
    }

    /// The question itself. `unsaved` is what the store has.
    fn put_question(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        leaves: AccountRequest,
        (server, number, name): (SharedString, u64, String),
        unsaved: Unsaved,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(people) = self.people.get().cloned() else {
            return;
        };
        if window.has_active_prompt() || self.asking.get().is_some() {
            return;
        }
        let mut asked = self.lost_with(&server, cx);
        asked.loss.drafts |= unsaved.messages == Some(true);
        for (lost, kept) in asked.loss.places.iter_mut().zip(unsaved.places) {
            *lost |= kept == Some(true);
        }
        // Only what the question can name. The store can have got something else since.
        if let Some(typed) = unsaved.typed {
            asked.typed = typed;
        }
        let deletes = leaves == AccountRequest::Delete;
        let account = people.read(cx).accounts().account(number);
        let lapsed = account.is_some_and(|account| account.lapse().is_some());
        let kept = if deletes {
            "Your account, its sessions and your personal settings are gone for good, also from \
             this computer. Your messages stay in their channels."
                .to_owned()
        } else {
            format!("What Aulora has kept of {name} on this computer is deleted.")
        };
        // Nobody knows, and nothing is found yet. The phones say the same.
        let anything = "Whatever you haven’t sent or saved yet will be lost.";
        let unknown = unsaved.messages.is_none() && !asked.loss.drafts
            || (unsaved.places.iter())
                .zip(asked.loss.places)
                .any(|(kept, lost)| kept.is_none() && !lost);
        let lost = if unknown {
            // What is still on its way is certain all the same.
            let busy = asked.busy.iter().map(|words| &**words);
            let all: Vec<&str> = [anything].into_iter().chain(busy).collect();
            Some(all.join(" "))
        } else {
            asked.detail()
        };
        let detail = match lost {
            Some(lost) => format!("{lost} {kept}"),
            None => kept,
        };
        let handle = window.window_handle();
        self.asking.set(Some(handle));
        let answers = [
            PromptButton::cancel("Cancel"),
            PromptButton::new(if deletes {
                "Delete account"
            } else if lapsed {
                "Remove"
            } else {
                "Sign out"
            }),
        ];
        let question = if deletes {
            format!("Delete your account in {name}?")
        } else if lapsed {
            format!("Remove your account in {name} from this computer?")
        } else {
            format!("Sign out of {name}?")
        };
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &answers, cx);
        let (desktop, shell) = (self.clone(), shell.downgrade());
        cx.spawn(async move |cx| {
            let agreed = matches!(answer.await, Ok(1));
            desktop.asking.set(None);
            session::stay();
            if !agreed {
                return cx.update(|cx| desktop.go_on(cx));
            }
            let agrees = desktop.still_agrees(&server, number, &asked, cx).await;
            cx.update(|cx| {
                let again = {
                    let (desktop, server) = (Rc::downgrade(&desktop), server.clone());
                    move |cx: &mut App| {
                        let _ = handle.update(cx, |_, window, cx| {
                            if let Some((desktop, shell)) = desktop.upgrade().zip(shell.upgrade())
                                && shell.read(cx).shown_server(cx).as_ref() == Some(&server)
                            {
                                desktop.ask_to_leave(&shell, leaves, window, cx);
                            }
                        });
                    }
                };
                if !agrees {
                    // Someone went on writing before they said yes.
                    return again(cx);
                }
                if !desktop.is_current(&server, number, cx) {
                    return again(cx);
                }
                if deletes {
                    return desktop.delete((server, number), asked, Rc::new(again), cx);
                }
                people.update(cx, |people, cx| people.sign_out(number, cx));
            });
        })
        .detach();
    }

    /// Whether this is still the account of this server. Somebody can have signed in to it again, and an
    /// answer about the one before says nothing about that one.
    fn is_current(&self, server: &str, number: u64, cx: &App) -> bool {
        let people = self.people.get().map(|people| people.read(cx));
        let account = people.and_then(|people| people.account(server));
        account.is_some_and(|account| account.number == number)
    }

    /// The one look between the yes and what follows from it. It begins at the yes: from then on nobody
    /// can write anything in this account, in no window, and nothing leaves for it. So whatever they
    /// have written is in the look, also if it was still on its way to the store, or there was a tab
    /// that has closed since. If this is true, it costs no more than they have agreed to, and the
    /// account stays on hold for whatever comes next. Otherwise all goes on.
    async fn still_agrees(
        &self,
        server: &SharedString,
        number: u64,
        asked: &Stake,
        cx: &mut AsyncApp,
    ) -> bool {
        let Some(people) = self.people.get().cloned() else {
            return false;
        };
        if !cx.update(|cx| self.is_current(server, number, cx)) {
            return false;
        }
        cx.update(|cx| {
            // A word that isn't chosen yet counts as written.
            aulora_ui_gpui::end_word(cx);
            people.update(cx, |people, cx| people.hold(number, cx));
        });
        // The store says it after all that it was given before.
        let written = cx.update(|cx| people.read(cx).unsaved(number));
        let _ = written.recv().await;
        cx.update(|cx| {
            let agrees = asked.covers(&self.lost_with(server, cx));
            if !agrees {
                people.update(cx, |people, cx| people.release(number, cx));
            }
            agrees
        })
    }

    /// Deletes the account, after [`Self::still_agrees`]. The server can want a password first. Its
    /// page asks for that, and then this looks once more, and asks `again` if somebody has written
    /// anything since.
    fn delete(
        self: &Rc<Self>,
        (server, number): (SharedString, u64),
        asked: Stake,
        again: Rc<dyn Fn(&mut App)>,
        cx: &mut App,
    ) {
        if let Some(people) = self.people.get().cloned() {
            // The server decides now, and that page has to be there for a password.
            people.update(cx, |people, cx| people.release(number, cx));
        }
        if !self.is_current(&server, number, cx) {
            // Somebody has signed in again during the last look, and nobody has asked them.
            return again(cx);
        }
        let (desktop, name) = (Rc::downgrade(self), server.clone());
        let looks = move |cx: &mut App| {
            let Some(desktop) = desktop.upgrade() else {
                return;
            };
            let (server, asked, again) = (name.clone(), asked.clone(), again.clone());
            cx.spawn(async move |cx| {
                let agrees = desktop.still_agrees(&server, number, &asked, cx).await;
                cx.update(|cx| {
                    if agrees {
                        desktop.delete((server, number), asked, again, cx);
                    } else {
                        again(cx);
                    }
                });
            })
            .detach();
        };
        aulora_settings_desktop::delete_account(&server, Rc::new(looks), cx);
    }

    /// Whether the window may close now. If not, a question is on screen.
    fn request_close(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        // A question can take the keyboard.
        shell.update(cx, |shell, cx| shell.rest(window, cx));
        self.settled.set(false);
        // The last look can be a few seconds old. Never vanish into a tray
        // that has gone since.
        #[cfg(target_os = "windows")]
        if self.windows.handles().len() <= 1
            && self.tray.borrow().as_ref().is_some_and(|it| !it.check())
        {
            let system = Settings::get(cx).system();
            Settings::set_system(
                System {
                    tray: false,
                    ..system
                },
                cx,
            );
        }
        !self.ask(Some(shell), window, cx) && !self.stays_to_save(Stake::default(), cx)
    }

    /// What closing this window would lose now, or else quitting.
    fn losing(&self, closing: Option<&Entity<Shell>>, cx: &App) -> (Ending, Stake) {
        // One that is still opening may never come.
        let last = self.windows.handles().len() <= 1;
        let quits = Settings::get(cx).quits_on_close();
        let (ending, shells) = match closing {
            None => (Ending::App, self.shells()),
            // The app ends with it, and whatever is kept without a window.
            Some(_) if last && quits => (Ending::LastWindow, self.shells()),
            Some(shell) if last => (Ending::LastWindow, vec![shell.clone()]),
            Some(shell) => (Ending::Window, vec![shell.clone()]),
        };
        // What a closed window couldn't hand over is discarded already.
        let parked = self.parked();
        let is_parked = |shell: &Entity<Shell>| parked.as_ref() == Some(shell);
        let any = |f: fn(&Shell, &App) -> bool, also_parked: bool| {
            let mut shells = shells.iter().filter(|it| also_parked || !is_parked(it));
            shells.any(|it| f(it.read(cx), cx))
        };
        let work = |shell: &Entity<Shell>| {
            let id = shell.entity_id();
            let which = if is_parked(shell) {
                Which::Movable
            } else if closing.is_some() && last && !quits {
                // The next window goes on with the rest.
                Which::Stuck
            } else {
                Which::All
            };
            let work = shell.read(cx).work(which, cx);
            work.into_iter().map(move |work| (id, work))
        };
        let mut work: Vec<_> = shells.iter().flat_map(work).collect();
        // It belongs to no window, and only goes with the app.
        let ends = closing.is_none() || last && quits;
        // With the last window in the tray, the next one goes on with it.
        if ends || !last {
            work.extend(shared(&shells, ends, None, cx));
        }
        let busy = if ends { self.busy(cx) } else { vec![] };
        let mut loss = Loss {
            busy: !busy.is_empty(),
            call: self.call(cx).active,
            work: !work.is_empty(),
            stuck: any(Shell::stuck, false),
            drafts: any(|shell, _| shell.unsent(), true),
            ..Loss::default()
        };
        if closing.is_some() {
            loss = Loss::closing(last, quits, loss);
        }
        let mut stake = Stake {
            loss,
            work: if loss.work { work } else { vec![] },
            busy,
            ..Stake::default()
        };
        for shell in &shells {
            let shell = shell.read(cx);
            // Windows have the same ones, so another window changes nothing.
            if loss.drafts && shell.unsent() {
                stake.texts.insert(shell.unsent_mark());
            }
        }
        // These belong to no window. They only go with the app.
        if ends {
            self.add_risks(&mut stake, cx);
            stake.add_unwritten(self.settled.get(), self.unwritten(cx));
            let pieces = self.piece_marks(None);
            stake.loss.work |= !pieces.is_empty();
            stake.texts.extend(pieces);
        }
        (ending, stake)
    }

    /// Adds what people have written and only the memory has: because the system refused an
    /// account's store its key or its file, or because the disk didn't take it the last time. The
    /// answer to the question is about exactly these.
    fn add_risks(&self, stake: &mut Stake, cx: &App) {
        let Some(people) = self.people.get().map(|people| people.read(cx)) else {
            return;
        };
        for account in people.accounts().all() {
            for risk in people.risks(account.number) {
                if risk.stream.starts_with("chat:") {
                    stake.loss.drafts = true;
                } else {
                    stake.loss.refused = true;
                }
                stake.risks.insert((account.number, risk));
            }
        }
    }

    /// Stands for the words of everyone here that only the memory has: messages, and everything else.
    fn unwritten(&self, cx: &App) -> [Vec<u64>; 2] {
        let accounts = self.people.get().map(|people| people.read(cx).accounts());
        let mut all = [vec![], vec![]];
        for account in accounts.into_iter().flat_map(Accounts::all) {
            let own = unsaved::unwritten(account.number, cx);
            for (all, own) in all.iter_mut().zip(own) {
                all.extend(own);
            }
        }
        all
    }

    /// What features still have on its way, for everyone who is signed in.
    fn busy(&self, cx: &App) -> Vec<SharedString> {
        let accounts = self.people.get().map(|people| people.read(cx).accounts());
        let accounts = accounts.into_iter().flat_map(Accounts::all);
        let servers = accounts.filter_map(id_of);
        servers.flat_map(|id| features::busy(&id, cx)).collect()
    }

    /// The reader knows that this goes with the app, and nothing else: it is what the question was
    /// about, or nothing if there was none. Don't look again for it here. A store can refuse
    /// something at any moment, and nobody has agreed to that. True if the app still waits: for the
    /// call to end, and until the disk has what they wrote. Then it looks, and asks if there is more.
    fn end(self: &Rc<Self>, agreed: Stake, cx: &mut App) -> bool {
        if self.restarting.take() {
            if !self.in_call(cx) {
                self.agreed.replace(agreed);
                let desktop = self.clone();
                // The window that asked is still busy.
                cx.defer(move |cx| {
                    desktop.hold(Waits::Held, cx);
                    let own = desktop.clone();
                    desktop.once_saved(cx, move |cx| own.install_update(cx));
                });
            }
            return false;
        }
        let waits = self.people.get().is_some();
        if waits && self.leaving.replace(true) {
            return true;
        }
        self.agreed.replace(agreed);
        let calling = self.calling.get().cloned();
        let left = calling
            .and_then(|calling| calling.update(cx, |calling, cx| calling.leave_for_good(cx)));
        let desktop = self.clone();
        let ends = move |cx: &mut App| {
            if !waits {
                return desktop.quit_now(cx);
            }
            cx.defer(move |cx| {
                desktop.hold(Waits::Held, cx);
                let own = desktop.clone();
                desktop.once_saved(cx, move |cx| own.quit_if_agreed(cx));
            });
        };
        match left {
            Some(left) => cx
                .spawn(async move |cx| {
                    left.await;
                    cx.update(ends);
                })
                .detach(),
            None => ends(cx),
        }
        waits
    }

    /// The disk has everything, and nobody could type since. Something can have begun all the same:
    /// before the windows were held, or by a server. Then this asks once more.
    fn quit_if_agreed(self: &Rc<Self>, cx: &mut App) {
        if self.agrees(cx) {
            return self.quit_now(cx);
        }
        self.leaving.set(false);
        self.release(cx);
        self.leave(cx);
    }

    /// Whether the end costs no more now than somebody has agreed to.
    fn agrees(&self, cx: &App) -> bool {
        let now = self.losing(None, cx).1;
        self.agreed.borrow().covers(&now)
    }

    /// Lets the new version take the place of this one, if that still costs no more than
    /// somebody has agreed to. The installer for Windows closes the app by itself, so this is the
    /// last look, and the windows stay held.
    fn install_update(self: &Rc<Self>, cx: &mut App) {
        if self.leaving.get() {
            // Somebody has quit meanwhile. The new version comes with the next start.
            return;
        }
        let Some(updating) = self.updating.get().filter(|_| !self.in_call(cx)) else {
            return self.release(cx);
        };
        if !self.agrees(cx) {
            self.release(cx);
            self.restarting.set(true);
            return self.leave(cx);
        }
        let version = self.wanted.borrow().clone();
        if updating.update(cx, |updating, cx| updating.install(&version, cx)) {
            self.hold(Waits::Installing, cx);
        } else {
            // There is another one meanwhile.
            self.release(cx);
            self.tell_of_update(cx);
        }
    }

    /// From here on nobody can type, press or join anything. What an input method is composing
    /// counts as chosen, so call this before [`Self::once_saved`]. No window may be busy.
    fn hold(self: &Rc<Self>, waits: Waits, cx: &mut App) {
        aulora_ui_gpui::end_word(cx);
        if let Some(calling) = self.calling.get() {
            calling.update(cx, |calling, cx| calling.hold(true, cx));
        }
        self.say_waits(waits, cx);
    }

    /// The app goes on after all, unless somebody has quit meanwhile.
    fn release(self: &Rc<Self>, cx: &mut App) {
        if self.leaving.get() || self.saving.take().is_none() {
            return;
        }
        if let Some(calling) = self.calling.get() {
            calling.update(cx, |calling, cx| calling.hold(false, cx));
        }
        for window in self.windows.handles() {
            let _ = window.update(cx, |root, window, cx| {
                if let Ok(shell) = root.downcast::<Shell>() {
                    shell.update(cx, |shell, cx| shell.set_cover(None, window, cx));
                    self.cover(&shell, window, cx);
                }
            });
        }
    }

    fn say_waits(&self, waits: Waits, cx: &mut App) {
        self.saving.set(Some(waits));
        for window in self.windows.handles() {
            let _ = window.update(cx, |root, window, cx| {
                if let Ok(shell) = root.downcast::<Shell>() {
                    self.cover_saving(&shell, window, cx);
                }
            });
        }
    }

    /// Calls `then` once the disk has everything that was written until now, or at once if
    /// nobody can have written anything. Do this before anything ends the app or replaces it:
    /// GPUI waits for only 200 ms when it quits, also for a restart. After a second the windows
    /// say what it waits for, and after ten somebody can go on without.
    fn once_saved(self: &Rc<Self>, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
        let Some(people) = self.people.get().cloned() else {
            return then(cx);
        };
        let executor = cx.background_executor().clone();
        let (ends, ended) = async_channel::bounded::<()>(1);
        self.gives_up.replace(Some(ends.clone()));
        let desktop = self.clone();
        let writes = cx.spawn(async move |cx| {
            // What a store answers can bring the next words to it, such as those that somebody typed
            // while the ones before were on their way, or both of the old ones and the new ones. The
            // windows are held, so this is enough.
            for _ in 0..3 {
                // First what the models still have, and then the disk.
                let (rested, rests) = async_channel::bounded::<()>(1);
                cx.update(|cx| {
                    people.update(cx, |people, cx| people.write_again(cx));
                    aulora_feature::rest(cx, move |_| drop(rested));
                });
                let _ = rests.recv().await;
                loop {
                    let saved = cx.update(|cx| people.read(cx).saved());
                    saved.await;
                    // The next start could sign somebody in again who has left.
                    if !cx.update(|cx| people.read(cx).is_leaving()) {
                        break;
                    }
                }
                // The models hear of it a little later, and each has something else to do first.
                for _ in 0..200 {
                    if cx.update(|cx| people.read(cx).is_answered()) {
                        break;
                    }
                    turn().await;
                }
                for _ in 0..50 {
                    turn().await;
                }
            }
            // GPUI only waits a moment for what the app itself keeps.
            let files = cx.update(|cx| {
                desktop.windows.keep(cx);
                disk::written(cx)
            });
            files.await;
            let _ = ends.try_send(());
        });
        let desktop = self.clone();
        let tells = cx.spawn(async move |cx| {
            executor.timer(SLOW).await;
            cx.update(|cx| desktop.tell_saving(false, cx));
            executor.timer(LATE).await;
            cx.update(|cx| desktop.tell_saving(true, cx));
        });
        let desktop = self.clone();
        cx.spawn(async move |cx| {
            let _ = ended.recv().await;
            drop((tells, writes));
            cx.update(|cx| {
                desktop.gives_up.take();
                desktop.settled.set(true);
                then(cx);
            });
        })
        .detach();
    }

    /// Says in every window that the app waits for the disk, or that this is `late`.
    fn tell_saving(self: &Rc<Self>, late: bool, cx: &mut App) {
        self.say_waits(if late { Waits::Late } else { Waits::Slow }, cx);
        if late {
            session::takes_long();
        }
        if self.windows.handles().is_empty() {
            if late {
                // Nobody can be asked, so nobody waits for ever.
                record(Level::Error, "storage", "gave up saving before the end");
                self.give_up_saving();
            } else {
                // Such as after quitting from the tray. The new window says it.
                self.show(cx);
            }
        }
    }

    fn cover_saving(&self, shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
        let Some(waits) = self.saving.get() else {
            return;
        };
        let gives_up = self.gives_up.borrow().clone();
        let page = cx.new(|cx| Saving::new(shell.downgrade(), waits, gives_up, cx));
        let focus = page.read(cx).focus_handle(cx);
        let cover = Some((page.into(), focus));
        shell.update(cx, |shell, cx| shell.set_cover(cover, window, cx));
    }

    fn give_up_saving(&self) {
        if let Some(gives_up) = &*self.gives_up.borrow() {
            let _ = gives_up.try_send(());
        }
    }

    /// Whether the window stays because the app ends with it. It says so if saving takes long.
    /// Whoever closes it once more, after it said that this may never end, doesn't wait. For what is
    /// `agreed`, see [`Self::end`].
    fn stays_to_save(self: &Rc<Self>, agreed: Stake, cx: &mut App) -> bool {
        let last = self.windows.count() <= 1;
        let stays = last && self.writes(cx) && Settings::get(cx).quits_on_close();
        if stays {
            if self.saving.get() == Some(Waits::Late) {
                self.give_up_saving();
            }
            self.restarting.set(false);
            self.end(agreed, cx);
        }
        stays
    }

    /// Quits, after asking if that would end a call or lose work.
    pub fn request_quit(self: &Rc<Self>, cx: &mut App) {
        if self.leaving.get() {
            // It has begun, and somebody has agreed to what goes with it.
            return;
        }
        self.settled.set(false);
        self.restarting.set(false);
        self.leave(cx);
    }

    /// Quits, or restarts if that is what somebody wants.
    fn leave(self: &Rc<Self>, cx: &mut App) {
        if self.restarting.get() && self.in_call(cx) {
            // It began while the question was open.
            self.restarting.set(false);
            return;
        }
        if self.losing(None, cx).1.loss == Loss::default() {
            self.end(Stake::default(), cx);
            return;
        }
        session::asks();
        let desktop = self.clone();
        // The Dock and the system ask an app that is behind others or hidden.
        cx.activate(true);
        // The request can come from the window that has to ask.
        cx.defer(move |cx| match desktop.front(cx) {
            Some(window) => {
                // Without its shell, which the question can then read.
                let _ = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                    window.activate_window();
                    if !desktop.ask(None, window, cx) {
                        desktop.end(Stake::default(), cx);
                    }
                });
            }
            None => {
                // The question needs a window, so bring it back first.
                desktop.quitting.set(true);
                desktop.show(cx);
            }
        });
    }

    /// Asks before something is lost by closing this window or else by
    /// quitting, and then goes ahead. False if nothing is, and there was no
    /// need to ask.
    fn ask(
        self: &Rc<Self>,
        closing: Option<&Entity<Shell>>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let (ending, asked) = self.losing(closing, cx);
        let Some((mut question, mut leave)) = asked.loss.question(ending) else {
            return false;
        };
        if ending == Ending::App && self.restarting.get() {
            // Only something that is still on its way has other words.
            let loss = asked.loss;
            let only_busy = loss.busy && !loss.work && !loss.drafts && !loss.refused;
            (question, leave) = if only_busy {
                (
                    "Restart Aulora before everything has arrived?",
                    "Restart anyway",
                )
            } else {
                (
                    "Restart Aulora without saving your changes?",
                    "Discard and restart",
                )
            };
        }
        let handle = window.window_handle();
        if let Some(other) = self.asking.get() {
            // It can be behind this one.
            if other != handle {
                cx.activate(true);
                let _ = other.update(cx, |_, window, _| window.activate_window());
            }
            return true;
        }
        // The window can also be asking about one of its tabs.
        if window.has_active_prompt() {
            return true;
        }
        let ends = match ending {
            Ending::App => true,
            Ending::LastWindow => Settings::get(cx).quits_on_close(),
            Ending::Window => false,
        };
        if ends && !self.pieces(cx).is_empty() {
            // One by one first. After that this goes on with the rest. Those that nobody may read now
            // are only in the question itself.
            self.quitting.set(true);
            return self.show_refused(None, window, cx);
        }
        self.asking.set(Some(handle));
        // Cancel comes first, so it is the default as well as Escape.
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new(leave)];
        let detail = asked.detail();
        let detail = detail.as_deref();
        let answer = window.prompt(PromptLevel::Warning, question, detail, &answers, cx);
        let (desktop, closing) = (self.clone(), closing.map(|shell| shell.downgrade()));
        cx.spawn(async move |cx| {
            // Closing the window counts as Cancel.
            let chosen = answer.await;
            desktop.asking.set(None);
            let agreed = matches!(chosen, Ok(1));
            if !agreed || closing.is_some() {
                // Otherwise the system goes on waiting until the disk has everything.
                session::stay();
            }
            if !agreed {
                desktop.restarting.set(false);
                return cx.update(|cx| desktop.go_on(cx));
            }
            let Some(closing) = closing else {
                return cx.update(|cx| {
                    if asked.covers(&desktop.losing(None, cx).1) {
                        desktop.end(asked, cx);
                    } else {
                        desktop.leave(cx);
                    }
                });
            };
            let _ = handle.update(cx, |_, window, cx| {
                let Some(shell) = closing.upgrade() else {
                    return;
                };
                let (_, now) = desktop.losing(Some(&shell), cx);
                if asked.covers(&now) || !desktop.ask(Some(&shell), window, cx) {
                    let work = asked.work.clone().into_iter();
                    let work = work.filter(|(id, _)| *id == shell.entity_id());
                    if !desktop.stays_to_save(asked, cx) {
                        // It can have become the last window, which the next one goes on with. Only
                        // now: a window that stays until the disk has everything can stay for good, and
                        // then nobody has agreed to anything.
                        shell.update(cx, |it, _| it.let_go(work.map(|(_, work)| work)));
                        window.remove_window();
                    }
                }
            });
        })
        .detach();
        true
    }

    /// Brings a window to the front, with the permission that came for that.
    fn bring(&self, window: &Window) {
        let activation = self.activation.take();
        #[cfg(target_os = "linux")]
        if activation.is_some_and(|token| aulora_ui_gpui::activate_with(&token, window)) {
            return;
        }
        #[cfg(not(target_os = "linux"))]
        drop(activation);
        window.activate_window();
    }

    /// Brings Aulora to the front, in a new window if it has none.
    pub fn show(self: &Rc<Self>, cx: &mut App) {
        cx.activate(true);
        if let Some(window) = self.front(cx) {
            // The one that a link opens in comes forward instead.
            if self.links.borrow().is_empty() {
                let _ = window.update(cx, |_, window, _| self.bring(window));
            }
        } else if self.windows.count() == 0 {
            let saved = self.windows.saved().into_iter().next();
            open(self.clone(), saved, &[], crate::DEFAULT_SIZE, None, cx);
        }
    }

    pub fn follow(self: &Rc<Self>, url: &str, cx: &mut App) {
        /// The browser comes back with this after signing in there.
        const BACK: &str = "aulora://auth/";
        let start = url.get(..BACK.len());
        if start.is_some_and(|start| start.eq_ignore_ascii_case(BACK)) {
            self.show(cx);
            // Only an answer to this app's own question does anything.
            if let Some(people) = self.people.get() {
                people.update(cx, |people, cx| people.returned(url, cx));
            }
            return;
        }
        match url.parse::<Link>() {
            Ok(link) => {
                self.links.borrow_mut().push(link);
                self.show(cx);
                self.deliver(cx);
            }
            Err(error) => {
                // Never log the link itself. It can hold anything.
                record(Level::Warning, "links", format!("refused: {error:?}"));
                self.show(cx);
            }
        }
    }

    /// Call before the first window opens in an app that saves nothing.
    pub fn warn_unsaved(&self) {
        self.notices.borrow_mut().push_back(Notice::Beside);
    }

    /// Shows what waits for a reader, one after the other. False once there is
    /// nothing more, and true while something else is on screen too.
    fn tell(self: &Rc<Self>, cx: &mut App) -> bool {
        let Some(window) = self.front(cx) else {
            return false;
        };
        let desktop = self.clone();
        let told = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            if window.has_active_prompt() || desktop.asking.get().is_some() {
                return true;
            }
            let Some(notice) = desktop.notices.borrow_mut().pop_front() else {
                return !desktop.later.get() && desktop.show_refused(None, window, cx);
            };
            let ready;
            let (message, detail) = match &notice {
                Notice::Update {
                    version,
                    ready: true,
                } => {
                    ready = format!(
                        "Aulora {version} is here. It closes for a moment and opens again. Your \
                         messages and drafts stay."
                    );
                    ("An update is ready", ready.as_str())
                }
                Notice::Update { version, .. } => {
                    ready = format!(
                        "Aulora {version} is out. This computer saves data or battery, so \
                         Aulora hasn’t downloaded it yet."
                    );
                    ("There is an update", ready.as_str())
                }
                Notice::Account(text) => ("About your account", text.as_str()),
                Notice::Beside => (
                    "Aulora is already running",
                    "The other one doesn’t answer, so this one works without its files. It won’t \
                     save settings, windows or what you write, and you have to sign in again. To \
                     change that, quit both and start Aulora once more.",
                ),
                Notice::Unasked => (
                    "Aulora is still running",
                    "It should have quit, and couldn’t open a window to ask about what would be \
                     lost.",
                ),
                Notice::Kept => (
                    "Your windows won’t be saved",
                    "Aulora can’t read the ones from last time, and couldn’t put that file \
                     aside. It leaves the file alone until the next start.",
                ),
            };
            let (level, answers) = match &notice {
                Notice::Update { ready, .. } => {
                    let agree = if *ready { "Restart now" } else { "Download" };
                    let answers = vec![PromptButton::cancel("Later"), PromptButton::new(agree)];
                    (PromptLevel::Info, answers)
                }
                _ => (PromptLevel::Warning, vec![PromptButton::cancel("Continue")]),
            };
            let answer = window.prompt(level, message, Some(detail), &answers, cx);
            cx.spawn(async move |cx| {
                let answer = answer.await;
                // If its window closed, whatever was to come after this isn't
                // wanted any more.
                if answer.is_err() || !desktop.quitting.get() {
                    desktop.give_up();
                }
                cx.update(|cx| {
                    if let (Ok(1), Notice::Update { ready, version }) = (answer, notice) {
                        if ready {
                            return desktop.request_restart_to(version, cx);
                        }
                        let updating = desktop.updating.get();
                        if updating.is_some_and(|it| it.read(cx).offered() != Some(version)) {
                            desktop.tell_of_update(cx);
                        } else if let Some(updating) = updating {
                            updating.update(cx, |it, cx| it.load(cx));
                        }
                    }
                    desktop.go_on(cx);
                });
            })
            .detach();
            true
        });
        told.unwrap_or_default()
    }

    /// Shows the first piece of work that a new screen refused, after what has
    /// just been `said` about the one before. Only its own Copy or Discard takes
    /// it away. False if there is none.
    fn show_refused(
        self: &Rc<Self>,
        said: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        /// Enough to recognize it. Copy has all of it.
        const SHOWN: usize = 1_000;
        let all = self.pieces(cx);
        let left = all.len();
        let Some(piece) = all.into_iter().next() else {
            return false;
        };
        let text = piece.text.clone();
        let handle = window.window_handle();
        self.asking.set(Some(handle));
        self.offered.replace(Some(piece.server.clone()));
        self.later.set(false);
        let stays = match left {
            1 => "One piece is left. It stays here until you copy or discard it.".to_owned(),
            _ => format!("{left} pieces are left. Each stays here until you copy or discard it."),
        };
        let mut shown: String = text.chars().take(SHOWN).collect();
        if shown.len() < text.len() {
            shown.push('…');
        }
        let detail: Vec<_> = said.into_iter().chain([&*stays, &*shown]).collect();
        let answers = [
            PromptButton::cancel("Not now"),
            PromptButton::new("Copy"),
            PromptButton::new("Discard"),
        ];
        let answer = window.prompt(
            PromptLevel::Warning,
            "Some of your work couldn’t come along",
            Some(&detail.join("\n\n")),
            &answers,
            cx,
        );
        let desktop = self.clone();
        cx.spawn(async move |cx| {
            let answer = answer.await;
            desktop.offered.take();
            let said = match answer {
                Ok(1) => {
                    // On Wayland the clipboard goes with the app.
                    desktop.give_up();
                    Some(if copy(&text, cx).await {
                        desktop.drop_refused(&piece);
                        "The last piece is on the clipboard. Paste it before you copy this one."
                    } else {
                        "This couldn’t be copied. Try it again."
                    })
                }
                Ok(2) => {
                    desktop.drop_refused(&piece);
                    if !desktop.quitting.get() {
                        // The system can have asked in the meantime.
                        session::stay();
                    }
                    None
                }
                // Escape, or its window closed. Or nobody may read it any more, and then the others
                // still can be.
                _ => {
                    desktop.give_up();
                    let puts_off = cx.update(|cx| desktop.may_read(&piece.server, cx));
                    desktop.later.set(puts_off);
                    None
                }
            };
            desktop.asking.set(None);
            let next = !desktop.later.get()
                && handle
                    .update(cx, |_, window, cx| desktop.show_refused(said, window, cx))
                    .unwrap_or_default();
            if !next {
                cx.update(|cx| desktop.go_on(cx));
            }
        })
        .detach();
        true
    }

    fn drop_refused(&self, piece: &Piece) {
        let mut refused = self.refused.borrow_mut();
        if let Some(at) = refused.iter().position(|it| it == piece) {
            refused.remove(at);
        }
    }

    /// The app doesn't quit after all.
    fn give_up(&self) {
        self.quitting.set(false);
        self.restarting.set(false);
        session::stay();
    }

    /// Goes on with what waited for a window, once it has said what it has to.
    fn go_on(self: &Rc<Self>, cx: &mut App) {
        if !self.tell(cx) && self.front(cx).is_some() && self.quitting.take() {
            self.leave(cx);
        }
    }

    /// A window couldn't be created. Whatever needed it doesn't try again by
    /// itself, because that would go on for ever.
    pub fn failed(&self) {
        if self.quitting.take() {
            session::stay();
            self.say_unasked();
        }
    }

    fn say_unasked(&self) {
        let mut notices = self.notices.borrow_mut();
        if !notices.contains(&Notice::Unasked) {
            notices.push_back(Notice::Unasked);
        }
    }

    /// Does what another start asked for, unless this app is about to end. The
    /// other one then does it.
    pub fn take(self: &Rc<Self>, mut handed: Handed, cx: &mut App) {
        let activation = handed.activation.take();
        if !session::has_agreed()
            && let Some(event) = handed.take()
        {
            self.activation.replace(activation);
            self.handle(event, cx);
        }
    }

    /// A window has opened. Does what was waiting for one.
    pub fn opened(self: &Rc<Self>, cx: &mut App) {
        self.later.set(false);
        self.deliver(cx);
        if self.activation.borrow().is_some()
            && let Some(window) = self.front(cx)
        {
            let _ = window.update(cx, |_, window, _| self.bring(window));
        }
        if self.windows.keeps_file() && !self.kept.replace(true) {
            self.notices.borrow_mut().push_back(Notice::Kept);
        }
        self.go_on(cx);
    }

    /// Opens waiting links once there is a window: in the one that already
    /// shows the destination, or else the one in front.
    fn deliver(&self, cx: &mut App) {
        let Some(front) = self.front(cx) else { return };
        for link in self.links.take() {
            let shows = |window: &AnyWindowHandle| {
                let window = window.downcast::<Shell>()?;
                let shell = window.read(cx).ok()?;
                shell.shows(&link, cx).then_some(window)
            };
            let first = Some(AnyWindowHandle::from(front)).into_iter();
            let window = first
                .chain(self.windows.handles())
                .find_map(|window| shows(&window))
                .unwrap_or(front);
            let _ = window.update(cx, |shell, window, cx| {
                // The shell says so itself if it can't.
                if let Err(error) = shell.follow_link(&link, window, cx) {
                    record(Level::Warning, "links", format!("{error:?}"));
                }
                self.bring(window);
            });
        }
    }

    pub fn handle(self: &Rc<Self>, event: Event, cx: &mut App) {
        match event {
            Event::Show => self.show(cx),
            Event::Open(url) => self.follow(&url, cx),
            Event::Quit => self.request_quit(cx),
            Event::Notice(id) => {
                // Also if it leads nowhere any more: someone wants to see Aulora.
                self.show(cx);
                if let Some(alerts) = self.alerts() {
                    alerts.update(cx, |alerts, cx| alerts.clicked(&id, cx));
                }
            }
            #[cfg(target_os = "linux")]
            Event::SessionEnds => {
                // It has to look at the app, which is busy with this event until here.
                cx.spawn(async move |_| session::answer()).detach();
            }
            Event::ReducedMotion(reduce_motion) => {
                let system = Settings::get(cx).system();
                Settings::set_system(
                    System {
                        reduce_motion,
                        ..system
                    },
                    cx,
                );
            }
            Event::TrayPresent(tray) => {
                let system = Settings::get(cx).system();
                Settings::set_system(System { tray, ..system }, cx);
                // Never run with nothing on screen (I-14 Window).
                if !tray && self.windows.count() == 0 {
                    self.show(cx);
                }
            }
            Event::Tray(choice) => match choice {
                tray::Choice::Mute => self.call_command("mute", cx),
                tray::Choice::Deafen => self.call_command("deafen", cx),
                tray::Choice::LeaveCall => self.call_command("leave-call", cx),
                tray::Choice::Show => self.show(cx),
                tray::Choice::Quit => self.request_quit(cx),
            },
        }
    }

    /// What waits for everyone who is signed in here.
    pub fn alerts(&self) -> Option<Entity<aulora_for_you::Model>> {
        self.alerts.get().cloned()
    }

    /// The notices of an app that ends would lead nowhere. Calls `then` once they are gone.
    fn close_alerts(&self, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
        let alerts = self.alerts();
        let gone = alerts.and_then(|alerts| alerts.update(cx, |alerts, cx| alerts.close(cx)));
        let Some(gone) = gone else {
            return then(cx);
        };
        cx.spawn(async move |cx| {
            gone.await;
            cx.update(then);
        })
        .detach();
    }

    /// The number on the app's icon. False if it is what it was.
    pub fn set_badge(&self, badge: Badge, cx: &App) -> bool {
        if self.badge.replace(badge) == badge {
            return false;
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(tray) = &*self.tray.borrow() {
            tray.update(self.call(cx), badge);
        }
        #[cfg(target_os = "macos")]
        let _ = cx;
        true
    }

    /// The numbers of an account are others.
    pub fn count(&self, account: u64, cx: &mut App) {
        let (people, alerts) = (self.people.get().cloned(), self.alerts());
        if let (Some(people), Some(alerts)) = (people, alerts) {
            // The model may be changing right now.
            cx.defer(move |cx| {
                let total = alerts.read(cx).waiting(account, cx);
                people.update(cx, |people, cx| people.set_waiting(account, total, cx));
            });
        }
    }

    /// Says why something didn't work, in the next window that comes to the front.
    pub fn say(&self, words: &str, cx: &mut App) {
        if let Some(people) = self.people.get().cloned() {
            let words = words.to_owned();
            cx.defer(move |cx| people.update(cx, |people, cx| people.say(&words, cx)));
        }
    }

    fn call_command(&self, id: &str, cx: &mut App) {
        if let Some(shell) = self.peer() {
            shell.update(cx, |shell, cx| shell.call_command(id, cx));
        }
        self.refresh(cx);
    }

    /// Brings the tray and the native menus up to date. Shells change with
    /// every frame, so do nothing unless something they show has changed.
    fn refresh(&self, cx: &mut App) {
        let tab_open = self
            .front(cx)
            .and_then(|window| Some(window.read(cx).ok()?.menu_state(cx).tab_open))
            .unwrap_or_default();
        let state = MenuState {
            call: self.call(cx),
            tab_open,
        };
        let before = self.menus.replace(Some(state));
        if before == Some(state) {
            return;
        }
        if let Some(updating) = self.updating.get() {
            updating.update(cx, |it, cx| it.set_call(state.call.active, cx));
        }
        if state.call.active && !before.is_some_and(|it| it.call.active) {
            aulora_player::pause_all(cx);
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if before.map(|it| it.call) != Some(state.call)
            && let Some(tray) = &*self.tray.borrow()
        {
            tray.update(state.call, self.badge.get());
        }
        if cfg!(target_os = "macos") {
            self.set_menus(state, cx);
        }
    }

    fn set_menus(&self, state: MenuState, cx: &mut App) {
        let keys = Some(Settings::get(cx).saved().keys);
        if self.menu_keys.replace(keys.clone()) != keys {
            bind_menu_keys(cx);
        }
        cx.set_menus(menu_bar(state));
        cx.set_dock_menu(dock_menu(state.call));
    }

    /// Runs what the menu bar and the Dock menu ask for.
    fn take_commands(self: Rc<Self>, cx: &mut App) {
        cx.on_action(move |command: &RunCommand, cx| {
            let (desktop, id) = (self.clone(), command.id);
            // A window may be handling the key that chose the item.
            cx.defer(move |cx| desktop.run(id, cx));
        });
    }

    fn run(self: &Rc<Self>, id: &'static str, cx: &mut App) {
        match id {
            "hide" => cx.hide(),
            "hide-others" => cx.hide_other_apps(),
            "show-all" => cx.unhide_other_apps(),
            "quit" => self.request_quit(cx),
            _ => match self.front(cx) {
                Some(window) => {
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.run_command(id, window, cx);
                    });
                }
                None => self.call_command(id, cx),
            },
        }
    }

    /// Loads the preferences and writes every change to them.
    fn keep_settings(self: Rc<Self>, cx: &mut App) {
        let Some(file) = SettingsFile::for_this_run().map(Arc::new) else {
            return;
        };
        let loaded = file.load().unwrap_or_else(|error| {
            record(Level::Warning, "settings", format!("load: {error}"));
            SavedSettings::default()
        });
        Settings::load(
            &Saved {
                text_size: loaded.text_size,
                reduce_motion: loaded.reduce_motion,
                quit_on_close: loaded.quit_on_close,
                keys: loaded.keys,
            },
            cx,
        );
        let written = RefCell::new(Settings::get(cx).saved());
        cx.observe_global::<Settings>(move |cx| {
            let now = Settings::get(cx).saved();
            if *written.borrow() == now {
                return;
            }
            let settings = SavedSettings {
                text_size: now.text_size,
                reduce_motion: now.reduce_motion,
                quit_on_close: now.quit_on_close,
                keys: now.keys.clone(),
            };
            let file = file.clone();
            disk::write("settings", cx, move || {
                if let Err(error) = file.save(&settings) {
                    record(Level::Error, "settings", format!("save: {error}"));
                }
            });
            let keys_changed = written.borrow().keys != now.keys;
            written.replace(now);
            if keys_changed && cfg!(target_os = "macos") {
                self.menus.set(None);
                self.refresh(cx);
            }
        })
        .detach();
    }
}

/// Whether the clipboard has the text now. Writing says nothing when it fails, and
/// Wayland takes a moment to give back what it got.
async fn copy(text: &str, cx: &mut AsyncApp) -> bool {
    const EVERY: Duration = Duration::from_millis(50);
    // What Windows makes of it.
    let plain = |text: &str| text.replace('\0', " ").replace("\r\n", "\n");
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned())));
    for _ in 0..20 {
        let there = cx.update(|cx| cx.read_from_clipboard());
        let there = there.and_then(|item| item.text());
        if there.is_some_and(|there| plain(&there) == plain(text)) {
            return true;
        }
        cx.background_executor().timer(EVERY).await;
    }
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aulora_ui_gpui::features::{self, Feature, Host, Manifest, Screen};
    use aulora_workspace::Route;
    use gpui::{
        AnyView, AppContext, Context, Empty, FocusHandle, IntoElement, Render, SharedString,
        TestAppContext, VisualTestContext,
    };

    #[test]
    fn only_a_loss_needs_a_question() {
        let loss = |call, work| Loss {
            call,
            work,
            ..Loss::default()
        };
        // The tray keeps everything but work that can't move.
        let stuck = Loss {
            stuck: true,
            ..loss(true, true)
        };
        let lost = Loss::closing(true, false, stuck);
        assert!(lost.work && !lost.call);
        // The last window, closing quits, what there is and what would go.
        for (last, quits, has, lost) in [
            (true, true, loss(true, false), loss(true, false)),
            (true, true, loss(false, true), loss(false, true)),
            (true, true, loss(false, false), loss(false, false)),
            // The tray or the Dock keeps both.
            (true, false, loss(true, true), loss(false, false)),
            // Another window keeps the call, but not this one's tabs.
            (false, true, loss(true, true), loss(false, true)),
            (false, false, loss(true, true), loss(false, true)),
        ] {
            assert_eq!(Loss::closing(last, quits, has), lost);
        }
        let drafts = Loss {
            drafts: true,
            ..Loss::default()
        };
        assert_eq!(Loss::closing(true, true, drafts), drafts);
        for (last, quits) in [(true, false), (false, true), (false, false)] {
            // The other windows and the next one have them too.
            assert_eq!(Loss::closing(last, quits, drafts), Loss::default());
        }
        assert!(drafts.question(Ending::App).is_some());
        assert_eq!(drafts.detail(), Some("Unsent messages will be lost."));
        let busy = Loss {
            busy: true,
            ..Loss::default()
        };
        assert_eq!(Loss::closing(true, true, busy), busy);
        for (last, quits) in [(true, false), (false, true), (false, false)] {
            assert_eq!(Loss::closing(last, quits, busy), Loss::default());
        }
        let (question, _) = busy.question(Ending::App).unwrap();
        assert_eq!(question, "Quit Aulora before everything has arrived?");
        for ending in [Ending::Window, Ending::LastWindow, Ending::App] {
            assert_eq!(loss(false, false).question(ending), None);
            let (question, _) = loss(true, true).question(ending).unwrap();
            assert!(question.starts_with("Leave the call"));
            assert!(loss(true, true).detail().is_some());
        }
    }

    #[test]
    fn an_answer_counts_only_for_what_it_was_about() {
        let stake = |call, text: Option<u64>| Stake {
            loss: Loss {
                call,
                drafts: text.is_some(),
                ..Loss::default()
            },
            texts: text.into_iter().collect(),
            ..Stake::default()
        };
        let asked = stake(true, Some(1));
        for less in [
            stake(true, Some(1)),
            stake(false, Some(1)),
            stake(true, None),
        ] {
            assert!(asked.covers(&less), "{less:?}");
        }
        assert!(
            !asked.covers(&stake(true, Some(2))),
            "someone went on writing"
        );
        assert!(!stake(true, None).covers(&stake(true, Some(1))));
        assert!(!stake(false, Some(1)).covers(&stake(true, Some(1))));
    }

    /// The disk refused a message, and couldn't say what notes there are. The first question only
    /// names messages, and a new note only turns out to be lost once the disk has answered.
    #[test]
    fn a_question_about_messages_covers_no_note() {
        let refused = |answered: bool, others: Vec<u64>| {
            let mut stake = Stake {
                loss: Loss {
                    drafts: true,
                    ..Loss::default()
                },
                ..Stake::default()
            };
            stake.add_unwritten(answered, [vec![1], others]);
            stake
        };
        let asked = refused(false, vec![2]);
        assert_eq!(
            asked.detail().as_deref(),
            Some("Unsent messages will be lost.")
        );
        // The same message is no news.
        assert!(asked.covers(&refused(true, vec![])));
        let now = refused(true, vec![2]);
        assert!(!asked.covers(&now));
        assert!(now.detail().unwrap().contains(REFUSED));
        // Before the disk has answered, nobody is told that something is lost.
        let mut early = Stake::default();
        early.add_unwritten(false, [vec![1], vec![2]]);
        assert_eq!(early, Stake::default());
    }

    /// How the screen behaves, for the test on this thread.
    #[derive(Clone, Copy)]
    struct Manner {
        /// Changes with its work.
        revision: u64,
        /// Hands its work over to another window.
        gives: bool,
        /// Takes such work, and doesn't change it.
        takes: bool,
    }
    impl Default for Manner {
        fn default() -> Self {
            Self {
                revision: 0,
                gives: true,
                takes: true,
            }
        }
    }
    thread_local! {
        static MANNER: Cell<Manner> = Cell::default();
    }

    thread_local! {
        /// What the editor has on its way.
        pub(crate) static BUSY: Cell<Option<&'static str>> = const { Cell::new(None) };
        /// Runs each time that the app looks what would be lost, before it asks the stores.
        pub(crate) static ON_LOOK: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    }
    /// A feature whose screen always has something to lose.
    struct Editor;
    impl Feature for Editor {
        fn manifest(&self) -> Manifest {
            Manifest {
                id: "editor",
                name: "Editor",
                glyph: "notes",
            }
        }
        fn title(&self, _: &Route) -> Option<SharedString> {
            Some("Editor".into())
        }
        fn busy(&self, _: &str, _: &App) -> Option<SharedString> {
            if let Some(mut looks) = ON_LOOK.take() {
                looks();
                ON_LOOK.set(Some(looks));
            }
            BUSY.get().map(Into::into)
        }
        fn open(&self, _: &Route, _: Host, cx: &mut App) -> Rc<dyn Screen> {
            let takes = MANNER.get().takes;
            let draft = if takes { "half a thought" } else { "" };
            let draft = RefCell::new(draft.into());
            Rc::new(Page(cx.new(|_| Blank), cx.focus_handle(), draft))
        }
    }
    struct Page(Entity<Blank>, FocusHandle, RefCell<SharedString>);
    impl Screen for Page {
        fn view(&self) -> AnyView {
            self.0.clone().into()
        }
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.1.clone()
        }
        fn draft(&self, _: &App) -> Option<SharedString> {
            MANNER.get().gives.then(|| self.2.borrow().clone())
        }
        fn unsaved(&self, _: &App) -> bool {
            !self.2.borrow().is_empty()
        }
        fn revision(&self, _: &App) -> u64 {
            MANNER.get().revision
        }
    }
    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    pub(crate) fn windows(
        desktop: &Rc<Desktop>,
        cx: &mut TestAppContext,
    ) -> Vec<WindowHandle<Shell>> {
        cx.run_until_parked();
        let handles = desktop.windows.handles().into_iter();
        handles.map(|it| it.downcast().unwrap()).collect()
    }
    fn answer(button: &str, cx: &mut TestAppContext) {
        cx.simulate_prompt_answer(button);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
    }
    /// What the window manager does. True if the window may go.
    pub(crate) fn close(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
        let goes = VisualTestContext::from_window(window.into(), cx).simulate_close();
        if goes {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        cx.run_until_parked();
        goes
    }
    fn leave_call(shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) {
        shell.call_command("leave-call", cx);
    }
    fn work(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
        window.update(cx, |shell, _, cx| shell.unsaved(cx)).unwrap()
    }

    #[gpui::test]
    fn unsaved_work_survives_every_way_out(cx: &mut TestAppContext) {
        cx.update(aulora_ui_gpui::init);
        features::register(Editor);
        let desktop = cx.update(|cx| {
            let (events, _) = async_channel::unbounded();
            Desktop::idle(Windows::new(None, Shell::snapshot, cx), events, false)
        });
        let new_window = |cx: &mut TestAppContext| {
            let desktop = desktop.clone();
            cx.update(|cx| open(desktop, None, &[], crate::DEFAULT_SIZE, None, cx));
        };
        let edit = |cx: &mut TestAppContext| {
            let desktop = desktop.clone();
            cx.update(|cx| desktop.follow("aulora://open/RS/editor", cx));
            cx.run_until_parked();
        };
        new_window(cx);
        let first = windows(&desktop, cx)[0];
        edit(cx);
        assert!(work(first, cx));
        first.update(cx, leave_call).unwrap();

        // One of two windows.
        new_window(cx);
        let second = windows(&desktop, cx)[1];
        assert!(!close(first, cx));
        answer("Cancel", cx);
        assert_eq!(windows(&desktop, cx).len(), 2);
        assert!(!close(first, cx));
        answer("Discard and close", cx);
        assert_eq!(windows(&desktop, cx), [second]);

        // The tray or the Dock keeps it for the next window.
        let tray = System {
            tray: true,
            ..System::default()
        };
        cx.update(|cx| Settings::set_system(tray, cx));
        edit(cx);
        assert!(close(second, cx));
        assert!(windows(&desktop, cx).is_empty());
        cx.update(|cx| desktop.show(cx));
        let third = windows(&desktop, cx)[0];
        assert!(work(third, cx));

        // Quitting without a window brings one back to ask in.
        assert!(close(third, cx));
        cx.update(|cx| desktop.request_quit(cx));
        let fourth = windows(&desktop, cx)[0];
        answer("Cancel", cx);
        assert!(work(fourth, cx));

        // Without a tray, the app ends with its last window.
        cx.update(|cx| Settings::set_system(System::default(), cx));
        if !cfg!(target_os = "macos") {
            assert!(!close(fourth, cx));
            answer("Discard and close", cx);
            assert!(windows(&desktop, cx).is_empty());
        }
    }
    /// Until the disk has everything that was asked for so far. The store has a thread of its own,
    /// and the app waits for it before it ends or changes. Afterwards it has gone on, or it never
    /// will: whoever waited before this hears it first.
    pub(crate) fn settle(people: &Entity<People>, cx: &mut TestAppContext) {
        // The app looks twice before it ends, and goes on after that.
        for _ in 0..3 {
            settle_once(people, cx);
        }
    }
    fn settle_once(people: &Entity<People>, cx: &mut TestAppContext) {
        cx.run_until_parked();
        let ended = Rc::new(Cell::new(false));
        let ends = ended.clone();
        cx.update(|cx| {
            let saved = people.read(cx).saved();
            cx.spawn(async move |_| {
                saved.await;
                ends.set(true);
            })
            .detach();
        });
        for _ in 0..2_000 {
            cx.run_until_parked();
            if ended.get() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the disk never had everything");
    }

    pub(crate) fn start(cx: &mut TestAppContext) -> (Rc<Desktop>, async_channel::Receiver<Event>) {
        session::reset();
        MANNER.set(Manner::default());
        BUSY.set(None);
        ON_LOOK.set(None);
        cx.update(aulora_ui_gpui::init);
        features::register(Editor);
        cx.update(|cx| {
            let (events, received) = async_channel::unbounded();
            let windows = Windows::new(None, Shell::snapshot, cx);
            (Desktop::idle(windows, events, false), received)
        })
    }
    /// A new window with `text` in its composer, or none.
    fn write(desktop: &Rc<Desktop>, text: &str, cx: &mut TestAppContext) -> WindowHandle<Shell> {
        let before = windows(desktop, cx);
        let opener = desktop.clone();
        cx.update(|cx| open(opener, None, &[], crate::DEFAULT_SIZE, None, cx));
        let after = windows(desktop, cx);
        let window = *after.iter().find(|it| !before.contains(it)).unwrap();
        type_in(window, text, cx);
        window
    }
    pub(crate) fn type_in(window: WindowHandle<Shell>, text: &str, cx: &mut TestAppContext) {
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_input(text);
        view.run_until_parked();
    }

    /// An input method shows this unfinished word, or is done with it.
    pub(crate) fn compose(
        window: WindowHandle<Shell>,
        word: Option<&str>,
        cx: &mut TestAppContext,
    ) {
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.update(|w, cx| aulora_ui_gpui::fixtures::compose(word, w, cx));
        view.run_until_parked();
    }
    fn unsent(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
        window.update(cx, |shell, _, _| shell.unsent()).unwrap()
    }

    #[gpui::test]
    fn a_restart_asks_about_unsaved_work_and_never_ends_a_call(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "lamp", cx);
        let updating = cx.update(crate::update::tests::played);
        cx.update(|cx| {
            desktop.keep_updated(updating.clone(), cx);
            crate::update::tests::make_ready(&updating, cx);
            let news = updating.update(cx, |it, _| it.take_news());
            assert_eq!(news, Some((Phase::Ready, "2.0.1".to_owned())));
        });
        let phase = |cx: &mut TestAppContext| updating.read_with(cx, |it, _| it.phase());
        let restart = |cx: &mut TestAppContext| {
            cx.update(|cx| desktop.request_restart(cx));
            cx.run_until_parked();
        };
        // The sample is in a call.
        restart(cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(phase(cx), Phase::Ready);
        window.update(cx, leave_call).unwrap();
        cx.run_until_parked();

        restart(cx);
        let (question, _) = cx.pending_prompt().unwrap();
        assert_eq!(question, "Restart Aulora without saving your changes?");
        answer("Cancel", cx);
        assert_eq!(phase(cx), Phase::Ready);
        // After that, to quit means to quit.
        cx.update(|cx| desktop.request_quit(cx));
        cx.run_until_parked();
        let (question, _) = cx.pending_prompt().unwrap();
        assert_eq!(question, "Quit Aulora without saving your changes?");
        answer("Cancel", cx);

        restart(cx);
        answer("Discard and restart", cx);
        assert_eq!(phase(cx), Phase::Installing);
        // It ends only once the new version is in its place.
        assert!(!session::has_agreed());
        assert!(unsent(window, cx));
    }

    #[test]
    fn a_server_that_someone_left_or_lost_is_named_once() {
        let profile = |servers: &[(&'static str, bool)]| {
            let sample = Profile::default().servers.remove(0);
            let servers = servers.iter().map(|(id, member)| Server {
                id: (*id).into(),
                member: *member,
                ..sample.clone()
            });
            let mut profile = Profile::nobody();
            profile.servers = servers.collect();
            profile
        };
        let both = profile(&[("a", true), ("b", true)]);
        let lost = profile(&[("a", true), ("b", false)]);
        let none: [SharedString; 0] = [];
        assert_eq!(left(&both, &both), none);
        assert_eq!(left(&both, &lost), ["b"]);
        assert_eq!(left(&lost, &lost), none);
        assert_eq!(left(&lost, &both), none);
        assert_eq!(left(&lost, &profile(&[])), ["a", "b"]);
    }

    /// Each window can go alone, but not both on the strength of that.
    #[gpui::test]
    fn an_answer_that_has_become_too_small_is_asked_for_again(cx: &mut TestAppContext) {
        if cfg!(target_os = "macos") {
            // The Dock keeps everything once the last window has gone.
            return;
        }
        let (desktop, _events) = start(cx);
        for first in [0, 1] {
            let both = [write(&desktop, "lamp", cx), write(&desktop, "", cx)];
            let (asks, goes) = (both[first], both[1 - first]);
            assert!(unsent(asks, cx) && unsent(goes, cx));
            asks.update(cx, leave_call).unwrap();
            asks.update(cx, |shell, window, cx| {
                shell.follow_link(&"aulora://open/RS/editor".parse().unwrap(), window, cx)
            })
            .unwrap()
            .unwrap();
            cx.run_until_parked();
            assert!(work(asks, cx) && !work(goes, cx));
            assert!(!close(asks, cx));
            // Nothing in this one is lost, while the other is still there.
            assert!(close(goes, cx));
            cx.simulate_prompt_answer("Discard and close");
            cx.run_until_parked();
            assert_eq!(windows(&desktop, cx), [asks], "the message was not in it");
            let (question, detail) = cx.pending_prompt().unwrap();
            assert_eq!(question, "Close Aulora without saving your changes?");
            assert!(detail.contains("Unsent messages"), "{detail}");
            answer("Discard and close", cx);
            assert!(windows(&desktop, cx).is_empty());
        }
    }

    #[gpui::test]
    fn writing_on_while_quitting_asks_is_noticed(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "One", cx);
        let other = write(&desktop, "", cx);
        let quit = |cx: &mut TestAppContext| {
            let desktop = desktop.clone();
            cx.update(|cx| desktop.request_quit(cx));
            cx.run_until_parked();
        };
        window.update(cx, leave_call).unwrap();
        quit(cx);
        let asking = desktop.asking.get().unwrap();
        let free = if asking == AnyWindowHandle::from(window) {
            other
        } else {
            window
        };
        type_in(free, "more", cx);
        // Quit in the other window finds the question instead of nothing.
        let _ = free.update(cx, |_, window, _| window.activate_window());
        quit(cx);
        assert_eq!(cx.update(|cx| cx.active_window()), Some(asking));
        cx.simulate_prompt_answer("Discard and quit");
        cx.run_until_parked();
        assert!(!session::has_agreed() && cx.has_pending_prompt());
        answer("Discard and quit", cx);
        assert!(session::has_agreed());
    }

    fn show_editor(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
        window.update(cx, leave_call).unwrap();
        let link = "aulora://open/RS/editor".parse().unwrap();
        let opened = window.update(cx, |shell, window, cx| shell.follow_link(&link, window, cx));
        opened.unwrap().unwrap();
        cx.run_until_parked();
    }
    fn in_the_tray(cx: &mut TestAppContext) {
        let tray = System {
            tray: true,
            ..System::default()
        };
        cx.update(|cx| Settings::set_system(tray, cx));
    }

    /// Only the screen itself knows that its work has changed.
    #[gpui::test]
    fn work_that_nobody_can_compare_counts_by_its_revision(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "", cx);
        show_editor(window, cx);
        MANNER.set(Manner {
            gives: false,
            ..Manner::default()
        });
        cx.update(|cx| desktop.request_quit(cx));
        cx.run_until_parked();
        MANNER.set(Manner {
            revision: 1,
            ..MANNER.get()
        });
        cx.simulate_prompt_answer("Discard and quit");
        cx.run_until_parked();
        assert!(!session::has_agreed(), "it was about the work before");
        answer("Discard and quit", cx);
        assert!(session::has_agreed());
    }

    #[gpui::test]
    fn discarded_work_is_not_asked_about_again(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "", cx);
        show_editor(window, cx);
        in_the_tray(cx);
        // It can't move, so closing asks, also with a tray or a Dock.
        MANNER.set(Manner {
            gives: false,
            ..Manner::default()
        });
        assert!(!close(window, cx));
        answer("Discard and close", cx);
        assert!(windows(&desktop, cx).is_empty());
        let stake = cx.update(|cx| desktop.losing(None, cx).1);
        assert_eq!(stake, Stake::default(), "not from the tray either");
        MANNER.set(Manner {
            gives: false,
            takes: false,
            ..Manner::default()
        });
        cx.update(|cx| desktop.show(cx));
        assert_eq!(windows(&desktop, cx).len(), 1);
        assert!(!cx.has_pending_prompt());
        cx.update(|cx| desktop.request_quit(cx));
        cx.run_until_parked();
        assert!(session::has_agreed());
    }

    #[gpui::test]
    fn work_that_a_new_screen_refuses_can_be_copied_once(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "", cx);
        show_editor(window, cx);
        in_the_tray(cx);
        assert!(close(window, cx), "it can move, so nothing is lost yet");
        MANNER.set(Manner {
            takes: false,
            ..Manner::default()
        });
        cx.update(|cx| desktop.show(cx));
        let window = windows(&desktop, cx)[0];
        let (message, detail) = cx.pending_prompt().unwrap();
        assert_eq!(message, "Some of your work couldn’t come along");
        assert!(detail.contains("half a thought"), "{detail}");
        assert!(detail.contains("One piece is left"), "{detail}");
        assert!(loses(&desktop, cx), "until someone has decided");
        answer("Copy", cx);
        let copied = cx.update(|cx| cx.read_from_clipboard());
        assert_eq!(copied.unwrap().text().unwrap(), "half a thought");
        assert!(!loses(&desktop, cx));
        // The other window's shell has gone, and nothing asks again.
        assert!(close(window, cx));
        cx.update(|cx| desktop.show(cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
    }
    fn loses(desktop: &Rc<Desktop>, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| desktop.losing(None, cx).1.loss != Loss::default())
    }
    /// An app in the tray without unsaved work of its own, and with these pieces
    /// that a new screen has refused.
    fn with_refused(pieces: &[&'static str], cx: &mut TestAppContext) -> Rc<Desktop> {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "", cx);
        window.update(cx, leave_call).unwrap();
        in_the_tray(cx);
        assert!(close(window, cx));
        let pieces = pieces.iter().map(|it| Piece {
            server: "studio".into(),
            text: (*it).into(),
        });
        desktop.refused.borrow_mut().extend(pieces);
        desktop
    }
    fn quit(desktop: &Rc<Desktop>, cx: &mut TestAppContext) {
        cx.update(|cx| desktop.request_quit(cx));
        cx.run_until_parked();
    }
    fn piece(cx: &mut TestAppContext) -> String {
        let (message, detail) = cx.pending_prompt().unwrap();
        assert_eq!(message, "Some of your work couldn’t come along");
        detail
    }
    fn on_the_clipboard(cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| cx.read_from_clipboard())?.text()
    }

    #[gpui::test]
    fn each_refused_piece_has_its_own_answer(cx: &mut TestAppContext) {
        let desktop = with_refused(&["lamp", "rope", "maps"], cx);
        cx.update(|cx| desktop.show(cx));
        cx.run_until_parked();
        let first = piece(cx);
        assert!(first.contains("3 pieces") && first.contains("lamp"));
        assert!(!first.contains("rope"), "Discard isn't about that one");
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        let second = piece(cx);
        assert!(second.contains("2 pieces") && second.contains("rope"));
        cx.simulate_prompt_answer("Copy");
        cx.run_until_parked();
        assert_eq!(on_the_clipboard(cx).as_deref(), Some("rope"));
        let third = piece(cx);
        assert!(third.contains("on the clipboard") && third.contains("maps"));
        answer("Discard", cx);
        assert_eq!(on_the_clipboard(cx).as_deref(), Some("rope"));
        assert!(!loses(&desktop, cx));
    }

    #[gpui::test]
    fn escape_only_puts_refused_work_off(cx: &mut TestAppContext) {
        let desktop = with_refused(&["lamp"], cx);
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("mine".into())));
        cx.update(|cx| desktop.show(cx));
        let window = windows(&desktop, cx)[0];
        answer("Not now", cx);
        assert_eq!(on_the_clipboard(cx).as_deref(), Some("mine"));
        assert!(loses(&desktop, cx));
        // Before the app ends, and it goes on only after that.
        quit(&desktop, cx);
        assert!(piece(cx).contains("lamp"));
        quit(&desktop, cx);
        assert!(!session::has_agreed() && cx.has_pending_prompt());
        answer("Not now", cx);
        assert!(!session::has_agreed() && !desktop.quitting.get());
        // With the next window.
        assert!(close(window, cx));
        cx.update(|cx| desktop.show(cx));
        let window = windows(&desktop, cx)[0];
        assert!(piece(cx).contains("lamp"));
        answer("Not now", cx);
        // When someone comes back to the window.
        VisualTestContext::from_window(window.into(), cx).deactivate_window();
        cx.run_until_parked();
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.run_until_parked();
        assert!(piece(cx).contains("lamp"));
        answer("Discard", cx);
        quit(&desktop, cx);
        assert!(session::has_agreed());
    }

    /// Wayland's clipboard ends with the app.
    #[gpui::test]
    fn copied_work_keeps_the_app_that_was_about_to_quit(cx: &mut TestAppContext) {
        let desktop = with_refused(&["lamp"], cx);
        quit(&desktop, cx);
        assert!(piece(cx).contains("lamp"));
        answer("Copy", cx);
        assert!(!session::has_agreed() && !desktop.quitting.get());
        assert_eq!(on_the_clipboard(cx).as_deref(), Some("lamp"));
        quit(&desktop, cx);
        assert!(session::has_agreed());
    }

    #[gpui::test]
    fn quitting_goes_on_once_all_refused_work_is_discarded(cx: &mut TestAppContext) {
        let desktop = with_refused(&["lamp", "rope"], cx);
        quit(&desktop, cx);
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!session::has_agreed() && piece(cx).contains("rope"));
        answer("Discard", cx);
        assert!(session::has_agreed());
    }

    #[gpui::test]
    fn closing_the_window_of_a_notice_gives_quitting_up(cx: &mut TestAppContext) {
        let desktop = with_refused(&["lamp"], cx);
        // As in the app, where a question ends with its window.
        cx.update(aulora_ui_gpui::use_own_dialogs);
        let asks = |window: WindowHandle<Shell>, cx: &mut TestAppContext| {
            window.update(cx, |_, window, _| window.has_active_prompt())
        };
        for other_notice in [false, true] {
            if other_notice {
                desktop.warn_unsaved();
            }
            quit(&desktop, cx);
            let window = windows(&desktop, cx)[0];
            assert!(desktop.quitting.get() && asks(window, cx).unwrap());
            let _ = window.update(cx, |_, window, _| window.remove_window());
            cx.run_until_parked();
            assert!(windows(&desktop, cx).is_empty() && !desktop.quitting.get());
            // The next window still has it, and nobody wants to quit any more.
            cx.update(|cx| desktop.show(cx));
            let window = windows(&desktop, cx)[0];
            assert!(asks(window, cx).unwrap() && !desktop.quitting.get());
            assert_eq!(desktop.refused.borrow().len(), 1);
            let _ = window.update(cx, |_, window, _| window.remove_window());
            cx.run_until_parked();
        }
        assert!(!session::has_agreed());
    }

    /// The window becomes the last one while it asks, and is kept as a whole.
    #[gpui::test]
    fn discarded_work_does_not_come_back_from_the_tray(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let asks = write(&desktop, "lamp", cx);
        let clean = write(&desktop, "", cx);
        show_editor(asks, cx);
        in_the_tray(cx);
        assert!(work(asks, cx) && !work(clean, cx));
        assert!(!close(asks, cx));
        assert!(close(clean, cx));
        answer("Discard and close", cx);
        assert!(windows(&desktop, cx).is_empty());
        MANNER.set(Manner {
            takes: false,
            ..Manner::default()
        });
        cx.update(|cx| desktop.show(cx));
        let window = windows(&desktop, cx)[0];
        assert!(!cx.has_pending_prompt(), "nor as words");
        assert!(!work(window, cx));
        assert!(unsent(window, cx), "that was no part of the question");
    }

    /// Until a new window has taken its tab, closing the other one is closing the
    /// last one.
    #[gpui::test]
    fn a_window_that_refuses_its_tab_never_counts(cx: &mut TestAppContext) {
        let shared: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::default();
        let counted = Rc::new(RefCell::new(vec![]));
        let (seen, group) = (counted.clone(), shared.clone());
        // Before the app's own, which forgets the window.
        let _watching = cx.update(|cx| {
            cx.on_window_closed(move |_, _| {
                let group = group.borrow();
                if let Some(desktop) = &*group {
                    seen.borrow_mut().push(desktop.windows.handles().len());
                }
            })
        });
        let (desktop, _events) = start(cx);
        shared.replace(Some(desktop.clone()));
        let window = write(&desktop, "", cx);
        show_editor(window, cx);
        MANNER.set(Manner {
            takes: false,
            ..Manner::default()
        });
        window
            .update(cx, |shell, window, cx| {
                shell.run_command("move-tab", window, cx);
            })
            .unwrap();
        assert_eq!(windows(&desktop, cx), [window]);
        assert_eq!(*counted.borrow(), [1], "it came and went");
        assert!(work(window, cx), "the tab is still there");
        shared.take();
    }

    /// A window that is still opening can fail, and then it takes nothing over.
    #[gpui::test]
    fn the_last_real_window_asks_while_another_one_opens(cx: &mut TestAppContext) {
        if cfg!(target_os = "macos") {
            // The Dock keeps everything.
            return;
        }
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "lamp", cx);
        window.update(cx, leave_call).unwrap();
        let size = crate::DEFAULT_SIZE;
        let place = cx.update(|cx| {
            let opening = desktop.windows.start_opening(None, &[], size, None, cx);
            opening.place
        });
        assert!(!close(window, cx));
        answer("Discard and close", cx);
        assert!(!session::has_agreed(), "the other one can still come");
        cx.update(|cx| desktop.windows.finish_opening(place, cx));
        assert!(session::has_agreed());
    }

    #[gpui::test]
    fn a_question_without_a_window_is_given_up_and_said_later(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let window = write(&desktop, "lamp", cx);
        window.update(cx, leave_call).unwrap();
        in_the_tray(cx);
        assert!(close(window, cx));
        // As when the platform can't create the window for it.
        desktop.quitting.set(true);
        desktop.failed();
        cx.update(|cx| desktop.opened(cx));
        assert!(windows(&desktop, cx).is_empty(), "it would try for ever");
        assert!(!desktop.quitting.get() && !session::has_agreed());
        cx.update(|cx| desktop.show(cx));
        let window = windows(&desktop, cx)[0];
        assert!(unsent(window, cx), "nothing was lost");
        assert_eq!(cx.pending_prompt().unwrap().0, "Aulora is still running");
        answer("Continue", cx);
    }

    #[gpui::test]
    fn an_app_that_ends_leaves_a_link_to_the_next(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        let hand = |cx: &mut TestAppContext| {
            let (handed, waiting) = crate::instance::handed(Event::Show, Some("token".into()));
            cx.update(|cx| desktop.take(handed, cx));
            waiting.taken_within(std::time::Duration::ZERO)
        };
        assert!(hand(cx));
        assert_eq!(windows(&desktop, cx).len(), 1);
        // Outside Wayland the window comes forward without the token.
        assert!(desktop.activation.borrow().is_none());
        session::agree();
        assert!(!hand(cx));
    }

    #[gpui::test]
    fn an_app_that_saves_nothing_says_so_once(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        desktop.warn_unsaved();
        write(&desktop, "", cx);
        let (notice, detail) = cx.pending_prompt().unwrap();
        assert_eq!(notice, "Aulora is already running");
        assert!(detail.contains("won’t save"), "{detail}");
        answer("Continue", cx);
        write(&desktop, "", cx);
        assert!(!cx.has_pending_prompt());
    }

    #[gpui::test]
    fn the_system_can_not_end_the_app_without_asking(cx: &mut TestAppContext) {
        let (desktop, events) = start(cx);
        cx.update(|cx| desktop.watch_session(cx));
        assert_eq!(session::may_end(), Ends::Now, "nothing is open yet");
        let window = write(&desktop, "", cx);
        window.update(cx, leave_call).unwrap();
        cx.run_until_parked();
        assert_eq!(session::may_end(), Ends::Now);
        type_in(window, "lamp", cx);
        let asked = |cx: &mut TestAppContext| {
            assert_eq!(session::may_end(), Ends::Asks);
            // A window that comes to the front asks about motion, on the same way.
            loop {
                let desktop = desktop.clone();
                let event = events.try_recv().expect("the system's request");
                let asks = event == Event::Quit;
                cx.update(|cx| desktop.handle(event, cx));
                cx.run_until_parked();
                if asks {
                    break;
                }
            }
        };
        asked(cx);
        answer("Cancel", cx);
        // Without a window too.
        let tray = System {
            tray: true,
            ..System::default()
        };
        cx.update(|cx| Settings::set_system(tray, cx));
        assert!(close(window, cx));
        asked(cx);
        answer("Discard and quit", cx);
        assert_eq!(session::may_end(), Ends::Now);
    }

    /// Without a server, a key store or files.
    #[gpui::test]
    fn a_window_waits_for_someone_to_sign_in(cx: &mut TestAppContext) {
        let (desktop, _events) = start(cx);
        cx.executor().allow_parking();
        let people = cx.update(|cx| People::start(None, cx)).unwrap();
        cx.update(|cx| desktop.connect(people.clone(), cx));
        let opener = desktop.clone();
        cx.update(|cx| open(opener, None, &[], crate::DEFAULT_SIZE, None, cx));
        let window = windows(&desktop, cx)[0];
        let covered = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            window.update(cx, |shell, _, _| shell.has_cover()).unwrap()
        };
        assert!(covered(cx), "nothing of the sample shows meanwhile");
        // The key store has a thread of its own.
        for _ in 0..500 {
            cx.run_until_parked();
            if cx.update(|cx| people.read(cx).accounts().is_ready()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let problem = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| {
                let enter = people.read(cx).accounts().enter().unwrap();
                enter.problem().map(|problem| problem.message().to_owned())
            })
        };
        assert_eq!(problem(cx), None);
        // An address that nothing is ever sent to.
        type_in(window, "http://chat.example.org", cx);
        VisualTestContext::from_window(window.into(), cx).simulate_keystrokes("enter");
        assert!(problem(cx).unwrap().contains("https://"));

        // A link from anywhere changes nothing.
        let link = "aulora://auth/callback?code=x&tx=y&server=https%3A%2F%2Fchat.example.org";
        cx.update(|cx| desktop.follow(link, cx));
        assert!(covered(cx) && problem(cx).is_some());

        // Someone who can't sign in can still make a report, and then come back.
        let id = AnyWindowHandle::from(window).window_id();
        cx.update(|cx| people.update(cx, |people, cx| people.lift(id, cx)));
        assert!(!covered(cx));
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.shown_server(cx), None);
                cx.emit(AccountRequest::Add);
            })
            .unwrap();
        assert!(covered(cx));
        assert!(close(window, cx), "there is nothing to lose");
    }
}
