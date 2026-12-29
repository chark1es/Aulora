//! The macOS menu bar and Dock menu. Items name commands in the registry, so
//! they do what the keys do and show the keys in force. Other systems have no
//! menu bar in 01g. They reach the same commands through Jump and the keys.
use super::*;
use aulora_workspace::commands::COMMANDS;
use std::time::Duration;

/// Runs a command in the window that is in front.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = aulora, no_json)]
pub struct RunCommand {
    /// An ID from the registry, or one of the window commands in
    /// [`Shell::run_command`].
    pub id: &'static str,
}

/// The call as the tray, the menus and the closing rules see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallState {
    pub active: bool,
    pub muted: bool,
    pub deafened: bool,
}

/// A call that the app runs, for the bar at the left and the way back to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub state: CallState,
    /// Where it is, such as the name of the channel.
    pub place: SharedString,
    /// The ID of its server, and what a press on the bar opens there.
    pub server: SharedString,
    pub route: aulora_workspace::Route,
    /// Say it again every second.
    pub elapsed: Duration,
    /// They are only heard while they hold Space down.
    pub push_to_talk: bool,
}

/// What someone wants of the app's call, in the bar, the tray, a menu or with a key. Nothing
/// has changed yet: do it, and tell [`Shell::show_call`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallRequest {
    Mute(bool),
    Deafen(bool),
    /// Space went down or up, for push-to-talk.
    Talk(bool),
    Leave,
}
impl EventEmitter<CallRequest> for Shell {}

/// Every window shares it.
#[derive(Default)]
pub(super) struct CallNow {
    pub state: CallState,
    /// Without one it is the sample's, which the shell changes itself.
    pub real: Option<Call>,
}

/// As a clock shows it, and in words.
pub(super) fn duration(elapsed: Duration) -> (String, String) {
    let seconds = elapsed.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let clock = if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    };
    let words = [(hours, "hour"), (minutes, "minute"), (seconds, "second")];
    let words = words.into_iter().filter(|(count, _)| *count > 0);
    let words = words.map(|(count, one)| match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {one}s"),
    });
    let words = words.collect::<Vec<_>>().join(" ");
    let words = if words.is_empty() {
        "0 seconds".into()
    } else {
        words
    };
    (clock, words)
}

/// What the menu bar depends on. Build it again when this changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    pub call: CallState,
    /// ⌘W closes a tab while there is one, then the window (I-14 Nothing).
    pub tab_open: bool,
}

fn item(id: &'static str) -> MenuItem {
    let label = COMMANDS
        .iter()
        .find(|command| command.id == id)
        .map_or(id, |command| command.label);
    named(label, id)
}
fn named(label: &'static str, id: &'static str) -> MenuItem {
    MenuItem::action(label, RunCommand { id })
}

fn call_items(call: CallState) -> Vec<MenuItem> {
    vec![
        item("mute")
            .checked(call.active && call.muted)
            .disabled(!call.active),
        item("deafen")
            .checked(call.active && call.deafened)
            .disabled(!call.active),
        named("Leave Call", "leave-call").disabled(!call.active),
    ]
}

fn bar(name: &'static str, items: Vec<MenuItem>) -> gpui::Menu {
    gpui::Menu::new(name).items(items)
}

/// The menu bar, in the order macOS apps use.
pub fn menu_bar(state: MenuState) -> Vec<gpui::Menu> {
    let line = MenuItem::separator;
    vec![
        bar(
            "Aulora",
            vec![
                item("settings"),
                line(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                line(),
                named("Hide Aulora", "hide"),
                named("Hide Others", "hide-others"),
                named("Show All", "show-all"),
                line(),
                item("quit"),
            ],
        ),
        bar(
            "File",
            vec![
                item("new-tab"),
                item("move-tab"),
                item("reopen-tab"),
                line(),
                named(
                    if state.tab_open {
                        "Close Tab"
                    } else {
                        "Close Window"
                    },
                    "close-tab",
                ),
            ],
        ),
        bar(
            "Edit",
            vec![
                MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
                line(),
                MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
                line(),
                item("find"),
                item("find-next"),
                item("find-previous"),
                item("search"),
            ],
        ),
        bar(
            "View",
            vec![
                item("text-larger"),
                item("text-smaller"),
                item("text-reset"),
                line(),
                item("full-screen"),
            ],
        ),
        bar(
            "Go",
            vec![
                item("jump"),
                item("back"),
                item("forward"),
                line(),
                item("next-tab"),
                item("previous-tab"),
                item("next-pane"),
                item("previous-pane"),
                item("other-pane"),
                line(),
                item("split-left"),
                item("split-right"),
                item("pane-left"),
                item("pane-right"),
            ],
        ),
        bar("Call", call_items(state.call)),
        bar(
            "Window",
            vec![named("Minimize", "minimize"), named("Zoom", "zoom-window")],
        ),
        bar("Help", vec![item("updates"), item("diagnostics")]),
    ]
}

/// The Dock menu has the call's controls, which work without a window.
pub fn dock_menu(call: CallState) -> Vec<MenuItem> {
    call_items(call)
}

/// Bindings that let macOS show the menu items' keys, and match them while no
/// window is open. Call this again when the shortcuts change, and not more
/// often. It replaces every binding of the app.
///
/// No window has the context they ask for. A binding would run before the
/// shell's own key handler, which knows whether the key is held down, came from
/// an arrow (I-14) or is free outside a call (I-15).
pub fn bind_menu_keys(cx: &mut App) {
    let nowhere = KeyBindingContextPredicate::parse("MenuBar").expect("a valid context");
    let nowhere = std::rc::Rc::new(nowhere);
    let keymap = settings::Settings::get(cx).keymap();
    let keys: Vec<_> = COMMANDS
        .iter()
        .filter_map(|command| {
            let chord = keymap.chord(command.id)?.to_string();
            let action = Box::new(RunCommand { id: command.id });
            KeyBinding::load(&chord, action, Some(nowhere.clone()), false, None, cx).ok()
        })
        .collect();
    cx.clear_key_bindings();
    input::bind(cx);
    cx.bind_keys(keys);
}

impl Shell {
    pub fn call_state(&self, cx: &App) -> CallState {
        self.call.read(cx).state
    }

    /// Shows the app's call in every window, or that there is none any more.
    pub fn show_call(&mut self, call: Option<Call>, cx: &mut Context<Self>) {
        let now = self.call.read(cx);
        // Nothing is different, also if there is none and there was none.
        if now.real == call && (call.is_some() || !now.state.active) {
            return;
        }
        self.call.update(cx, |now, cx| {
            now.state = call.as_ref().map(|call| call.state).unwrap_or_default();
            now.real = call;
            cx.notify();
        });
    }

    /// Asks the app, if the call is its own. False for the sample's.
    pub(super) fn ask_call(&self, request: CallRequest, cx: &mut Context<Self>) -> bool {
        let real = self.call.read(cx).real.is_some();
        if real {
            cx.emit(request);
        }
        real
    }

    /// Changes the sample's call for every window.
    pub(super) fn change_call(
        &mut self,
        change: impl FnOnce(&mut CallState),
        cx: &mut Context<Self>,
    ) {
        self.call.update(cx, |call, cx| {
            change(&mut call.state);
            if !call.state.active {
                call.real = None;
            }
            cx.notify();
        });
    }

    /// Space is the key for push-to-talk in the whole window, before anything in it sees it.
    /// It stays a space wherever someone types, and an answer in a menu or a question.
    pub(super) fn talk_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key != "space" || e.keystroke.modifiers != Modifiers::default() {
            return;
        }
        if !self.talking {
            let call = self.call.read(cx).real.as_ref();
            let is_typing = || {
                let stack = w.context_stack();
                stack.iter().any(|context| context.contains("Typing"))
            };
            if !call.is_some_and(|call| call.push_to_talk)
                || self.popup.is_some()
                || w.has_active_prompt()
                || is_typing()
            {
                return;
            }
            self.talking = true;
            cx.emit(CallRequest::Talk(true));
        }
        // Holding it down sends it again and again.
        cx.stop_propagation();
    }

    pub(super) fn talk_up(&mut self, e: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.talking && e.keystroke.key == "space" {
            self.stop_talking(cx);
            cx.stop_propagation();
        }
    }

    /// Also when another app gets the keyboard, because the key comes up there.
    pub(super) fn stop_talking(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.talking) {
            cx.emit(CallRequest::Talk(false));
        }
    }

    pub fn menu_state(&self, cx: &App) -> MenuState {
        MenuState {
            call: self.call_state(cx),
            tab_open: !self.detached && !self.has_cover() && self.stands_in(cx).is_none(),
        }
    }

    /// The tray's and the Dock's call commands, also without a window.
    pub fn call_command(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.call_state(cx).active {
            return;
        }
        match id {
            "mute" | "deafen" => self.call_key(id == "mute", cx),
            "leave-call" => {
                if self.ask_call(CallRequest::Leave, cx) {
                    return;
                }
                self.change_call(|call| *call = CallState::default(), cx);
                self.feedback.toast = None;
                cx.notify();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn commands(menus: Vec<gpui::Menu>) -> Vec<(String, String, bool)> {
        let mut found = vec![];
        for menu in menus {
            for item in menu.items {
                let disabled = item.is_disabled();
                if let MenuItem::Action { name, action, .. } = item
                    && let Some(run) = action.as_any().downcast_ref::<RunCommand>()
                {
                    found.push((run.id.to_owned(), name.to_string(), disabled));
                }
            }
        }
        found
    }

    #[test]
    fn every_menu_item_names_a_command_that_runs() {
        // These belong to the window or the app rather than the registry.
        let own = [
            "hide",
            "hide-others",
            "show-all",
            "leave-call",
            "minimize",
            "zoom-window",
        ];
        let items = commands(menu_bar(MenuState::default()));
        assert!(items.len() > 25);
        for (id, name, _) in &items {
            let known = COMMANDS.iter().any(|command| command.id == id);
            assert!(known || own.contains(&id.as_str()), "{name}: {id}");
            assert!(!name.is_empty());
        }
    }

    #[test]
    fn the_call_and_close_items_follow_the_state() {
        let find = |state, id: &str| {
            let all = commands(menu_bar(state));
            all.into_iter().find(|it| it.0 == id).unwrap()
        };
        let idle = MenuState::default();
        let call = MenuState {
            call: CallState {
                active: true,
                ..Default::default()
            },
            tab_open: true,
        };
        for id in ["mute", "deafen", "leave-call"] {
            assert!(find(idle, id).2);
            assert!(!find(call, id).2);
        }
        assert_eq!(find(idle, "close-tab").1, "Close Window");
        assert_eq!(find(call, "close-tab").1, "Close Tab");
    }

    /// The menu shows the keys, and the shell's own handler acts on them.
    #[test]
    fn menu_keys_leave_the_rules_to_the_shell() {
        use std::{cell::Cell, rc::Rc};
        let (mut v, s) = crate::tests::shell();
        let (chosen, closing) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        v.update(|_, cx| {
            let count = chosen.clone();
            cx.on_action(move |_: &RunCommand, _| count.set(count.get() + 1));
            let count = closing.clone();
            cx.subscribe(&s, move |_, _: &CloseRequested, _| {
                count.set(count.get() + 1)
            })
            .detach();
            let bound = |cx: &App| cx.key_bindings().borrow().bindings().len();
            let fields = bound(cx);
            bind_menu_keys(cx);
            let once = bound(cx);
            assert!(once > fields + 30);
            bind_menu_keys(cx);
            assert_eq!(bound(cx), once, "they don't pile up");
            let keys = cx.key_bindings();
            let quit = RunCommand { id: "quit" };
            assert!(keys.borrow().bindings_for_action(&quit).next().is_some());
        });
        let mac = cfg!(target_os = "macos");
        let hold = |v: &mut VisualTestContext, key: &str| {
            let os = v.read(|cx| cx.platform_info().os);
            v.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse_with_os(key, os).unwrap(),
                is_held: true,
                prefer_character_input: false,
            });
            v.run_until_parked();
        };
        for _ in 0..10 {
            hold(&mut v, if mac { "cmd-w" } else { "ctrl-w" });
        }
        // Held, the key stops at the empty pane.
        v.update(|_, cx| assert!(s.read(cx).detached));
        assert_eq!((chosen.get(), closing.get()), (0, 0));
        if mac {
            crate::tests::press(&mut v, "cmd-w");
            assert_eq!((chosen.get(), closing.get()), (0, 1));
        }
        // Typing in a field still works.
        crate::tests::press(&mut v, if mac { "cmd-k" } else { "ctrl-k" });
        crate::tests::type_text(&mut v, "map");
        crate::tests::press(&mut v, "backspace");
        v.update(|_, cx| assert_eq!(s.read(cx).query.read(cx).content, "ma"));
    }

    #[test]
    fn the_arrow_keys_stop_at_the_last_pane() {
        if !cfg!(target_os = "macos") {
            return;
        }
        let (mut v, s) = crate::tests::shell();
        v.update(|_, cx| bind_menu_keys(cx));
        let mut pane = |key: &str| {
            crate::tests::press(&mut v, key);
            v.update(|_, cx| s.read(cx).workspace.focused())
        };
        assert_eq!(pane("alt-cmd-right"), DRIVE);
        assert_eq!(pane("alt-cmd-right"), DRIVE);
        assert_eq!(pane("alt-cmd-left"), CHAT);
        assert_eq!(pane("alt-cmd-left"), CHAT);
        assert_eq!(pane("shift-f6"), DRIVE);
    }

    #[test]
    fn a_calls_length_is_a_clock_and_words() {
        for (seconds, clock, words) in [
            (0, "0:00", "0 seconds"),
            (61, "1:01", "1 minute 1 second"),
            (768, "12:48", "12 minutes 48 seconds"),
            (7_205, "2:00:05", "2 hours 5 seconds"),
        ] {
            let (shown, spoken) = duration(Duration::from_secs(seconds));
            assert_eq!((shown.as_str(), spoken.as_str()), (clock, words));
        }
    }
}
