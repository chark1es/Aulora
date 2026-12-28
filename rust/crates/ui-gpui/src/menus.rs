//! The macOS menu bar and Dock menu. Items name commands in the registry, so
//! they do what the keys do and show the keys in force. Other systems have no
//! menu bar in 01g. They reach the same commands through Jump and the keys.
use super::*;
use aulora_workspace::commands::{COMMANDS, Keymap};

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
            ],
        ),
        bar("Call", call_items(state.call)),
        bar(
            "Window",
            vec![named("Minimize", "minimize"), named("Zoom", "zoom-window")],
        ),
        bar("Help", vec![item("diagnostics")]),
    ]
}

/// The Dock menu has the call's controls, which work without a window.
pub fn dock_menu(call: CallState) -> Vec<MenuItem> {
    call_items(call)
}

/// Bindings that let macOS show and match the menu items' keys. Mute and
/// Deafen are bound only during a call (I-15).
pub fn menu_keys(keymap: &Keymap, call: bool) -> Vec<KeyBinding> {
    COMMANDS
        .iter()
        .filter(|command| call || !matches!(command.id, "mute" | "deafen"))
        .filter_map(|command| {
            let chord = keymap.chord(command.id)?.to_string();
            let action = RunCommand { id: command.id };
            // GPUI keeps bindings for the life of the app and asks for a
            // static string. There are a few dozen.
            Some(KeyBinding::new(
                Box::leak(chord.into_boxed_str()),
                action,
                None,
            ))
        })
        .collect()
}

impl Shell {
    pub fn call_state(&self) -> CallState {
        CallState {
            active: self.call,
            muted: self.muted,
            deafened: self.deafened,
        }
    }

    pub fn menu_state(&self) -> MenuState {
        MenuState {
            call: self.call_state(),
            tab_open: !self.detached,
        }
    }

    /// The tray's and the Dock's call commands, also without a window.
    pub fn call_command(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.call {
            return;
        }
        match id {
            "mute" | "deafen" => self.call_key(id == "mute", cx),
            "leave-call" => {
                self.call = false;
                self.feedback.toast = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Goes on with the call of a window that was closed to the background.
    pub fn resume_call(&mut self, call: CallState, cx: &mut Context<Self>) {
        self.call = call.active;
        self.muted = call.muted;
        self.deafened = call.deafened;
        cx.notify();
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
        let keymap = Keymap::default();
        assert_eq!(
            menu_keys(&keymap, true).len(),
            menu_keys(&keymap, false).len() + 2
        );
    }
}
