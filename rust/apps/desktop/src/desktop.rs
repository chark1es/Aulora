//! The app around its windows: what closing and quitting mean, the tray, the
//! menus and links from outside.
use crate::{Event, instance::Handed, motion, open, session, tray, window::Windows};
use async_channel::Sender;
use aulora_preferences::{SavedSettings, SettingsFile, diagnostic_run};
use aulora_ui_gpui::{
    CallState, CloseRequested, MenuState, QuitRequested, RunCommand, Shell, bind_menu_keys,
    diagnostics::{Level, record},
    dock_menu, menu_bar,
    settings::{Saved, Settings, System},
};
use aulora_workspace::Link;
use gpui::{AnyWindowHandle, App, Entity, PromptButton, PromptLevel, Window, WindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

pub struct Desktop {
    pub windows: Rc<Windows<Shell>>,
    /// A run without the reader's files, tray and questions.
    diagnostic: bool,
    /// The last window's shell after it closed to the background. It keeps
    /// the call and everything typed for the window that comes next.
    parked: RefCell<Option<Entity<Shell>>>,
    /// Shells without a window whose work the next one couldn't take over.
    stranded: RefCell<Vec<Entity<Shell>>>,
    /// Lets the next window that comes forward do so on Wayland.
    activation: RefCell<Option<String>>,
    /// Links that wait for a window.
    links: RefCell<Vec<Link>>,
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
    /// The first window has to say that this app saves nothing.
    unsaved: Cell<bool>,
    /// Whether quitting would lose anything, as of the last change without a
    /// window. The system can ask when nothing else can be read.
    loses: Cell<bool>,
    events: Sender<Event>,
}

/// What ends with a window or with the app. Ask before either (I-14 Window).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Loss {
    call: bool,
    /// Unfinished forms and message edits.
    work: bool,
    /// Some of that work can't move to another window.
    stuck: bool,
    /// Unsent messages, which all windows share. `crates/account` will store
    /// them, and then this goes away.
    drafts: bool,
}

/// What the reader agrees to lose. Windows close and people go on writing while
/// the question is open, so an answer counts only for what it was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stake {
    loss: Loss,
    /// Changes with the work and the messages themselves. `None` without any.
    mark: Option<u64>,
}

impl Stake {
    /// Whether whoever agreed to this has agreed to `now` as well.
    fn covers(self, now: Self) -> bool {
        let call = self.loss.call || !now.loss.call;
        call && (now.mark.is_none() || now.mark == self.mark)
    }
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
        }
    }

    /// The question, what else to say, and the answer that goes ahead.
    /// `None` if nothing is lost.
    fn question(
        self,
        ending: Ending,
    ) -> Option<(&'static str, Option<&'static str>, &'static str)> {
        let detail = match (self.work, self.drafts) {
            (true, true) => Some("Unsent messages and unfinished changes will be lost."),
            (true, false) => Some("Unfinished forms and message edits will be lost."),
            (false, true) => Some("Unsent messages will be lost."),
            (false, false) => None,
        };
        let (question, answer) = match (self.call, ending) {
            _ if self == Self::default() => return None,
            (true, Ending::App) => ("Leave the call and quit Aulora?", "Leave and quit"),
            (true, _) => ("Leave the call and close Aulora?", "Leave and close"),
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
        };
        Some((question, detail, answer))
    }
}

impl Desktop {
    pub fn new(windows: Rc<Windows<Shell>>, events: Sender<Event>, cx: &mut App) -> Rc<Self> {
        let desktop = Self::idle(windows, events, diagnostic_run());
        if !desktop.diagnostic {
            desktop.clone().keep_settings(cx);
            desktop.clone().take_commands(cx);
            desktop.watch_session(cx);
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
            parked: RefCell::default(),
            stranded: RefCell::default(),
            activation: RefCell::default(),
            links: RefCell::default(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            tray: RefCell::default(),
            menus: Cell::default(),
            menu_keys: RefCell::default(),
            asking: Cell::default(),
            quitting: Cell::default(),
            unsaved: Cell::default(),
            loses: Cell::default(),
            events,
        });
        let this = Rc::downgrade(&desktop);
        desktop.windows.when_empty(move |view, cx| {
            this.upgrade().is_some_and(|desktop| desktop.park(view, cx))
        });
        desktop
    }

    /// Asks before the system ends the app, too.
    fn watch_session(self: &Rc<Self>, cx: &App) {
        let (desktop, app) = (Rc::downgrade(self), cx.to_async());
        let loses = move || {
            let Some(desktop) = desktop.upgrade() else {
                return false;
            };
            let Some(window) = desktop.windows.handles().into_iter().next() else {
                return desktop.loses.get();
            };
            // While the app is busy this can't be known. Asking for a moment
            // to look is safe, since nothing is asked if nothing is lost.
            window
                .update(&mut app.clone(), |_, _, cx| {
                    desktop.losing(None, cx).1.loss != Loss::default()
                })
                .unwrap_or(true)
        };
        session::watch(loses, self.events.clone());
    }

    /// The last window closed. Keeps the app running if there is a way back,
    /// and otherwise lets it end.
    fn park(&self, view: Option<Entity<Shell>>, cx: &mut App) -> bool {
        let goes_on = self.keep(view, cx);
        if !goes_on {
            session::agree();
        }
        goes_on
    }

    fn keep(&self, view: Option<Entity<Shell>>, cx: &mut App) -> bool {
        if self.diagnostic || Settings::get(cx).quits_on_close() {
            return false;
        }
        if let Some(view) = view {
            self.parked.replace(Some(view));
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

    fn shells(&self) -> Vec<Entity<Shell>> {
        let mut all = self.windows.views();
        all.extend(self.parked.borrow().clone());
        all.extend(self.stranded.borrow().iter().cloned());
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

    /// Follows a new window's shell. `complete` says whether it has all the work
    /// of the parked one.
    pub fn attach(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        complete: bool,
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
        let parked = self.parked.take();
        if !complete {
            // Quitting asks about it. Until then nothing is lost.
            self.stranded.borrow_mut().extend(parked);
            shell.update(cx, |shell, cx| shell.say_left_behind(cx));
        }
        let desktop = self.clone();
        cx.observe(shell, move |_, cx| desktop.refresh(cx)).detach();
        let desktop = self.clone();
        cx.subscribe(shell, move |_, _: &QuitRequested, cx| {
            desktop.request_quit(cx)
        })
        .detach();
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
        let events = self.events.clone();
        shell.update(cx, |_, cx| {
            cx.observe_window_activation(window, move |_, window, _| {
                if window.is_window_active() {
                    motion::watch(&events);
                }
            })
            .detach();
        });
        self.refresh(cx);
    }

    /// Whether the window may close now. If not, a question is on screen.
    fn request_close(
        self: &Rc<Self>,
        shell: &Entity<Shell>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        // The last look can be a few seconds old. Never vanish into a tray
        // that has gone since.
        #[cfg(target_os = "windows")]
        if self.windows.count() <= 1 && self.tray.borrow().as_ref().is_some_and(|it| !it.check()) {
            let system = Settings::get(cx).system();
            Settings::set_system(
                System {
                    tray: false,
                    ..system
                },
                cx,
            );
        }
        !self.ask(Some(shell), window, cx)
    }

    /// What closing this window would lose now, or else quitting.
    fn losing(&self, closing: Option<&Entity<Shell>>, cx: &App) -> (Ending, Stake) {
        let last = self.windows.count() <= 1;
        let quits = Settings::get(cx).quits_on_close();
        let (ending, shells) = match closing {
            None => (Ending::App, self.shells()),
            // The app ends with it, and whatever is kept without a window.
            Some(_) if last && quits => (Ending::LastWindow, self.shells()),
            Some(shell) if last => (Ending::LastWindow, vec![shell.clone()]),
            Some(shell) => (Ending::Window, vec![shell.clone()]),
        };
        let any = |f: fn(&Shell, &App) -> bool| shells.iter().any(|it| f(it.read(cx), cx));
        let mut loss = Loss {
            call: self.call(cx).active,
            work: any(Shell::unsaved),
            stuck: any(Shell::stuck),
            drafts: any(|shell, _| shell.unsent()),
        };
        if closing.is_some() {
            loss = Loss::closing(last, quits, loss);
        }
        let mut mark = DefaultHasher::new();
        let mut drafts = BTreeSet::new();
        for shell in &shells {
            let (id, shell) = (shell.entity_id(), shell.read(cx));
            if loss.work && shell.unsaved(cx) {
                (id, shell.unsaved_mark(cx)).hash(&mut mark);
            }
            // Windows have the same ones, so another window changes nothing.
            if loss.drafts && shell.unsent() {
                drafts.insert(shell.unsent_mark());
            }
        }
        drafts.hash(&mut mark);
        let mark = (loss.work || loss.drafts).then(|| mark.finish());
        (ending, Stake { loss, mark })
    }

    /// The reader knows what goes with the app.
    fn end(&self, cx: &App) {
        session::agree();
        cx.quit();
    }

    /// Quits, after asking if that would end a call or lose work.
    pub fn request_quit(self: &Rc<Self>, cx: &mut App) {
        if self.losing(None, cx).1.loss == Loss::default() {
            return self.end(cx);
        }
        let desktop = self.clone();
        // The request can come from the window that has to ask.
        cx.defer(move |cx| match desktop.front(cx) {
            Some(window) => {
                // Without its shell, which the question can then read.
                let _ = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                    window.activate_window();
                    if !desktop.ask(None, window, cx) {
                        desktop.end(cx);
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
        let Some((question, detail, leave)) = asked.loss.question(ending) else {
            return false;
        };
        let handle = window.window_handle();
        if let Some(other) = self.asking.get() {
            // It can be behind this one.
            if other != handle {
                let _ = other.update(cx, |_, window, _| window.activate_window());
            }
            return true;
        }
        // The window can also be asking about one of its tabs.
        if window.has_active_prompt() {
            return true;
        }
        self.asking.set(Some(handle));
        // Cancel comes first, so it is the default as well as Escape.
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new(leave)];
        let answer = window.prompt(PromptLevel::Warning, question, detail, &answers, cx);
        let (desktop, closing) = (self.clone(), closing.map(|shell| shell.downgrade()));
        cx.spawn(async move |cx| {
            // Closing the window counts as Cancel.
            let chosen = answer.await;
            desktop.asking.set(None);
            session::settle();
            if !matches!(chosen, Ok(1)) {
                return;
            }
            let Some(closing) = closing else {
                return cx.update(|cx| {
                    if asked.covers(desktop.losing(None, cx).1) {
                        desktop.end(cx);
                    } else {
                        desktop.request_quit(cx);
                    }
                });
            };
            let _ = handle.update(cx, |_, window, cx| {
                let Some(shell) = closing.upgrade() else {
                    return;
                };
                let (_, now) = desktop.losing(Some(&shell), cx);
                if asked.covers(now) || !desktop.ask(Some(&shell), window, cx) {
                    // The app ends with its last window.
                    window.remove_window();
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
        self.unsaved.set(true);
    }

    /// Says so where nobody can miss it. Diagnostics alone knows otherwise.
    fn say_unsaved(&self, window: &mut Window, cx: &mut App) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Aulora is already running",
            Some(
                "The other one doesn’t answer, so this one works without its files. It won’t \
                 save settings or windows. To change that, quit both and start Aulora again.",
            ),
            &[PromptButton::cancel("Continue")],
            cx,
        );
        // Without someone waiting for the answer, the question goes away.
        cx.spawn(async move |_| {
            let _ = answer.await;
        })
        .detach();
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
        if self.unsaved.get()
            && let Some(window) = self.front(cx)
        {
            self.unsaved.set(false);
            let _ = AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| self.say_unsaved(window, cx));
        }
        self.deliver(cx);
        if self.activation.borrow().is_some()
            && let Some(window) = self.front(cx)
        {
            let _ = window.update(cx, |_, window, _| self.bring(window));
        }
        if self.quitting.take() {
            self.request_quit(cx);
        }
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

    fn call_command(&self, id: &str, cx: &mut App) {
        if let Some(shell) = self.peer() {
            shell.update(cx, |shell, cx| shell.call_command(id, cx));
        }
        self.refresh(cx);
    }

    /// Brings the tray and the native menus up to date. Shells change with
    /// every frame, so do nothing unless something they show has changed.
    fn refresh(&self, cx: &mut App) {
        if self.windows.handles().is_empty() {
            let (_, stake) = self.losing(None, cx);
            self.loses.set(stake.loss != Loss::default());
        }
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
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if before.map(|it| it.call) != Some(state.call)
            && let Some(tray) = &*self.tray.borrow()
        {
            tray.update(state.call);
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
        let Some(file) = SettingsFile::for_this_run() else {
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
            let saved = file.save(&SavedSettings {
                text_size: now.text_size,
                reduce_motion: now.reduce_motion,
                quit_on_close: now.quit_on_close,
                keys: now.keys.clone(),
            });
            if let Err(error) = saved {
                record(Level::Error, "settings", format!("save: {error}"));
            }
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

#[cfg(test)]
mod tests {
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
        let (_, detail, _) = drafts.question(Ending::App).unwrap();
        assert_eq!(detail, Some("Unsent messages will be lost."));
        for ending in [Ending::Window, Ending::LastWindow, Ending::App] {
            assert_eq!(loss(false, false).question(ending), None);
            let (question, detail, _) = loss(true, true).question(ending).unwrap();
            assert!(question.starts_with("Leave the call"));
            assert!(detail.is_some());
        }
    }

    #[test]
    fn an_answer_counts_only_for_what_it_was_about() {
        let stake = |call, mark: Option<u64>| Stake {
            loss: Loss {
                call,
                work: mark.is_some(),
                ..Loss::default()
            },
            mark,
        };
        let asked = stake(true, Some(1));
        for less in [
            stake(true, Some(1)),
            stake(false, Some(1)),
            stake(true, None),
        ] {
            assert!(asked.covers(less), "{less:?}");
        }
        assert!(
            !asked.covers(stake(true, Some(2))),
            "someone went on writing"
        );
        assert!(!stake(true, None).covers(stake(true, Some(1))));
        assert!(!stake(false, Some(1)).covers(stake(true, Some(1))));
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
        fn open(&self, _: &Route, _: Host, cx: &mut App) -> Rc<dyn Screen> {
            Rc::new(Page(cx.new(|_| Blank), cx.focus_handle()))
        }
    }
    struct Page(Entity<Blank>, FocusHandle);
    impl Screen for Page {
        fn view(&self) -> AnyView {
            self.0.clone().into()
        }
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.1.clone()
        }
        fn draft(&self, _: &App) -> Option<SharedString> {
            Some("half a thought".into())
        }
    }
    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    fn windows(desktop: &Rc<Desktop>, cx: &mut TestAppContext) -> Vec<WindowHandle<Shell>> {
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
    fn close(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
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
    fn start(cx: &mut TestAppContext) -> (Rc<Desktop>, async_channel::Receiver<Event>) {
        session::reset();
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
    fn type_in(window: WindowHandle<Shell>, text: &str, cx: &mut TestAppContext) {
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_input(text);
        view.run_until_parked();
    }
    fn unsent(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
        window.update(cx, |shell, _, _| shell.unsent()).unwrap()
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
        assert!(session::may_end(), "nothing is open yet");
        let window = write(&desktop, "", cx);
        window.update(cx, leave_call).unwrap();
        cx.run_until_parked();
        assert!(session::may_end());
        type_in(window, "lamp", cx);
        let asked = |cx: &mut TestAppContext| {
            assert!(!session::may_end());
            let desktop = desktop.clone();
            let event = events.try_recv().unwrap();
            cx.update(|cx| desktop.handle(event, cx));
            cx.run_until_parked();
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
        assert!(session::may_end());
    }
}
