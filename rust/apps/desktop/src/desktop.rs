//! The app around its windows: what closing and quitting mean, the tray, the
//! menus and links from outside.
use crate::{Event, motion, open, tray, window::Windows};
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
    /// Links that wait for a window.
    links: RefCell<Vec<Link>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    tray: RefCell<Option<tray::Tray>>,
    menus: Cell<Option<MenuState>>,
    /// The changed shortcuts that the menu items show now.
    menu_keys: RefCell<Option<String>>,
    /// A question about closing is on screen, so don't ask it twice.
    asking: Rc<Cell<bool>>,
    /// Quit was chosen without a window, and the question needs one.
    quitting: Cell<bool>,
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
            links: RefCell::default(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            tray: RefCell::default(),
            menus: Cell::default(),
            menu_keys: RefCell::default(),
            asking: Rc::default(),
            quitting: Cell::default(),
            events,
        });
        let this = Rc::downgrade(&desktop);
        desktop.windows.when_empty(move |view, cx| {
            this.upgrade().is_some_and(|desktop| desktop.park(view, cx))
        });
        desktop
    }

    /// The last window closed. Keeps the app running if there is a way back.
    fn park(&self, view: Option<Entity<Shell>>, cx: &mut App) -> bool {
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
    fn request_close(&self, shell: &Entity<Shell>, window: &mut Window, cx: &mut App) -> bool {
        let last = self.windows.count() <= 1;
        // The last look can be a few seconds old. Never vanish into a tray
        // that has gone since.
        #[cfg(target_os = "windows")]
        if last && self.tray.borrow().as_ref().is_some_and(|it| !it.check()) {
            let system = Settings::get(cx).system();
            Settings::set_system(
                System {
                    tray: false,
                    ..system
                },
                cx,
            );
        }
        let quits = Settings::get(cx).quits_on_close();
        let has = Loss {
            call: self.call(cx).active,
            work: shell.read(cx).unsaved(cx),
            stuck: shell.read(cx).stuck(cx),
            drafts: shell.read(cx).unsent(),
        };
        let ending = if last {
            Ending::LastWindow
        } else {
            Ending::Window
        };
        let loss = Loss::closing(last, quits, has);
        !self.ask(loss, ending, window, cx)
    }

    fn quitting_loses(&self, cx: &App) -> Loss {
        Loss {
            call: self.call(cx).active,
            work: self.shells().iter().any(|it| it.read(cx).unsaved(cx)),
            stuck: self.shells().iter().any(|it| it.read(cx).stuck(cx)),
            drafts: self.shells().iter().any(|it| it.read(cx).unsent()),
        }
    }

    /// Quits, after asking if that would end a call or lose work.
    pub fn request_quit(self: &Rc<Self>, cx: &mut App) {
        let loss = self.quitting_loses(cx);
        if loss == Loss::default() {
            cx.quit();
            return;
        }
        let desktop = self.clone();
        // The request can come from the window that has to ask.
        cx.defer(move |cx| match desktop.front(cx) {
            Some(window) => {
                // Without its shell, which the question can then read.
                let _ = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                    window.activate_window();
                    desktop.ask(loss, Ending::App, window, cx);
                });
            }
            None => {
                // The question needs a window, so bring it back first.
                desktop.quitting.set(true);
                desktop.show(cx);
            }
        });
    }

    /// Asks before something is lost, and then goes ahead. False if nothing
    /// is, and there was no need to ask.
    fn ask(&self, loss: Loss, ending: Ending, window: &mut Window, cx: &mut App) -> bool {
        let Some((question, detail, leave)) = loss.question(ending) else {
            return false;
        };
        // The window can also be asking about one of its tabs.
        if window.has_active_prompt() || self.asking.replace(true) {
            return true;
        }
        // Cancel comes first, so it is the default as well as Escape.
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new(leave)];
        let answer = window.prompt(PromptLevel::Warning, question, detail, &answers, cx);
        let (asking, handle) = (self.asking.clone(), window.window_handle());
        cx.spawn(async move |cx| {
            // Closing the window counts as Cancel.
            let chosen = answer.await;
            asking.set(false);
            if !matches!(chosen, Ok(1)) {
                return;
            }
            if ending == Ending::App {
                cx.update(|cx| cx.quit());
            } else {
                // The app ends with its last window.
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
        true
    }

    /// Brings Aulora to the front, in a new window if it has none.
    pub fn show(self: &Rc<Self>, cx: &mut App) {
        cx.activate(true);
        if let Some(window) = self.front(cx) {
            let _ = window.update(cx, |_, window, _| window.activate_window());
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

    /// A window has opened. Does what was waiting for one.
    pub fn opened(self: &Rc<Self>, cx: &mut App) {
        self.deliver(cx);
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
                window.activate_window();
            });
        }
    }

    pub fn handle(self: &Rc<Self>, event: Event, cx: &mut App) {
        match event {
            Event::Show => self.show(cx),
            Event::Open(url) => self.follow(&url, cx),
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
}
