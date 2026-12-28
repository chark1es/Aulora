//! The app around its windows: what closing and quitting mean, the tray, the
//! menus and links from outside.
use crate::{Event, motion, open, tray, window::Windows};
use async_channel::Sender;
use aulora_preferences::{SavedSettings, SettingsFile, diagnostic_run};
use aulora_ui_gpui::{
    CallState, CloseRequested, MenuState, QuitRequested, RunCommand, Shell,
    diagnostics::{Level, record},
    dock_menu, menu_bar, menu_keys,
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
    /// The last window's shell after it closed to the background. It keeps
    /// the call, drafts and sent messages for the window that comes next.
    parked: RefCell<Option<Entity<Shell>>>,
    /// Links that wait for a window.
    links: RefCell<Vec<Link>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    tray: RefCell<Option<tray::Tray>>,
    menus: Cell<Option<MenuState>>,
    /// A question about the call is on screen, so don't ask it twice.
    asking: Rc<Cell<bool>>,
    /// Quit was chosen without a window, and the question needs one.
    quitting: Cell<bool>,
    events: Sender<Event>,
}

/// What to do when a window should close (I-14 Window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closing {
    /// Close it. The app goes on in another window, the tray or the Dock, or
    /// ends because this was all there was.
    Close,
    /// Ask first, since the call would end.
    Ask,
}

fn closing(last: bool, quits: bool, in_call: bool) -> Closing {
    if last && quits && in_call {
        Closing::Ask
    } else {
        Closing::Close
    }
}

impl Desktop {
    pub fn new(windows: Rc<Windows<Shell>>, events: Sender<Event>, cx: &mut App) -> Rc<Self> {
        let desktop = Rc::new(Self {
            windows,
            parked: RefCell::default(),
            links: RefCell::default(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            tray: RefCell::default(),
            menus: Cell::default(),
            asking: Rc::default(),
            quitting: Cell::default(),
            events,
        });
        let this = Rc::downgrade(&desktop);
        desktop.windows.when_empty(move |view, cx| {
            this.upgrade().is_some_and(|desktop| desktop.park(view, cx))
        });
        if !diagnostic_run() {
            desktop.clone().keep_settings(cx);
            desktop.clone().take_commands(cx);
            motion::watch(&desktop.events);
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            match tray::Tray::start(CallState::default(), desktop.events.clone()) {
                Ok(tray) => {
                    desktop.tray.replace(Some(tray));
                }
                Err(error) => record(Level::Warning, "tray", error),
            }
        }
        desktop
    }

    /// The last window closed. Keeps the app running if there is a way back.
    fn park(&self, view: Option<Entity<Shell>>, cx: &mut App) -> bool {
        if diagnostic_run() || Settings::get(cx).quits_on_close() {
            return false;
        }
        if let Some(view) = view {
            self.parked.replace(Some(view));
        }
        self.refresh(cx);
        self.parked.borrow().is_some()
    }

    /// A shell whose session the next window goes on with.
    pub fn peer(&self) -> Option<Entity<Shell>> {
        let open = self.windows.views().into_iter().next();
        open.or_else(|| self.parked.borrow().clone())
    }

    fn shells(&self) -> Vec<Entity<Shell>> {
        let mut all = self.windows.views();
        all.extend(self.parked.borrow().clone());
        all
    }

    /// The state of the call, whichever window has it.
    fn call(&self, cx: &App) -> CallState {
        self.shells()
            .iter()
            .map(|shell| shell.read(cx).call_state())
            .find(|call| call.active)
            .unwrap_or_default()
    }

    /// The window in front, or else any.
    fn front(&self, cx: &App) -> Option<WindowHandle<Shell>> {
        let active = cx.active_window().and_then(|it| it.downcast::<Shell>());
        active.or_else(|| self.windows.handles().first()?.downcast())
    }

    /// Follows a new window's shell.
    pub fn attach(self: &Rc<Self>, shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
        if diagnostic_run() {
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
        if let Some(parked) = parked {
            let call = parked.read(cx).call_state();
            shell.update(cx, |shell, cx| shell.resume_call(call, cx));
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
            .subscribe(shell, cx, move |_, _: &CloseRequested, window, cx| {
                if desktop.request_close(window, cx) {
                    window.remove_window();
                }
            })
            .detach();
        // The window manager's own ways to close, such as Alt+F4.
        let desktop = self.clone();
        window.on_window_should_close(cx, move |window, cx| desktop.request_close(window, cx));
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
    fn request_close(self: &Rc<Self>, window: &mut Window, cx: &mut App) -> bool {
        let last = self.windows.count() <= 1;
        let quits = Settings::get(cx).quits_on_close();
        match closing(last, quits, self.call(cx).active) {
            Closing::Close => true,
            Closing::Ask => {
                self.ask(
                    "Leave the call and close Aulora?",
                    "Leave and close",
                    window,
                    cx,
                );
                false
            }
        }
    }

    /// Quits, after asking if that would end a call.
    pub fn request_quit(self: &Rc<Self>, cx: &mut App) {
        if !self.call(cx).active {
            cx.quit();
            return;
        }
        let desktop = self.clone();
        // The request can come from the window that has to ask.
        cx.defer(move |cx| match desktop.front(cx) {
            Some(window) => {
                let _ = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    desktop.ask(
                        "Leave the call and quit Aulora?",
                        "Leave and quit",
                        window,
                        cx,
                    );
                });
            }
            None => {
                // The question needs a window, so bring it back first.
                desktop.quitting.set(true);
                desktop.show(cx);
            }
        });
    }

    fn ask(&self, question: &str, leave: &str, window: &mut Window, cx: &mut App) {
        if self.asking.replace(true) {
            return;
        }
        // Cancel comes first, so it is the default as well as Escape.
        let answers = [
            PromptButton::cancel("Cancel"),
            PromptButton::new(leave.to_owned()),
        ];
        let answer = window.prompt(PromptLevel::Warning, question, None, &answers, cx);
        let asking = self.asking.clone();
        cx.spawn(async move |cx| {
            // Closing the window counts as Cancel.
            let chosen = answer.await;
            asking.set(false);
            if matches!(chosen, Ok(1)) {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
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
        let shell = self
            .shells()
            .into_iter()
            .find(|shell| shell.read(cx).call_state().active);
        if let Some(shell) = shell {
            shell.update(cx, |shell, cx| shell.call_command(id, cx));
        }
        self.refresh(cx);
    }

    /// Brings the tray and the native menus up to date. Shells change with
    /// every frame, so do nothing unless something they show has changed.
    fn refresh(&self, cx: &mut App) {
        let tab_open = self
            .front(cx)
            .and_then(|window| Some(window.read(cx).ok()?.menu_state().tab_open))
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
        let keys = menu_keys(Settings::get(cx).keymap(), state.call.active);
        cx.bind_keys(keys);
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

    #[test]
    fn only_ending_a_call_needs_a_question() {
        // The last window, closing quits, in a call.
        for (last, quits, in_call, expected) in [
            (true, true, true, Closing::Ask),
            (true, true, false, Closing::Close),
            // The tray or the Dock keeps the call.
            (true, false, true, Closing::Close),
            // Another window does.
            (false, true, true, Closing::Close),
        ] {
            assert_eq!(closing(last, quits, in_call), expected);
        }
    }
}
