//! The shortcuts in Settings: which keys each command has, and changing them. A change counts on
//! this computer, and at once in every window.
use super::{view::SettingsView, *};
use crate::{
    commands::keys::chord,
    kit::{self, Kind},
};
use aulora_workspace::commands::{COMMANDS, Command, Platform};

const ABOUT: &str = "Choose a command to change its keys. This only counts on this computer.";
const NONE: &str = "No shortcut";
const PRESS: &str = "Press the new keys";
const HOW: &str = "Press the new keys. Escape leaves everything as it is, and Tab goes on.";
const UNUSABLE: &str = "Aulora can’t use this key. Take another one.";
const MODIFIER: &str = if cfg!(target_os = "macos") {
    "Hold ⌘, ⌥ or ⌃ with it, or take a function key together with ⇧. Otherwise you couldn’t type it any more."
} else {
    "Hold Ctrl or Alt with it, or take a function key. Otherwise you couldn’t type it any more."
};

/// The command that somebody changes right now.
struct Open {
    id: &'static str,
    /// It hears the new keys.
    field: FocusHandle,
    /// Why the last ones can’t be.
    problem: Option<SharedString>,
}

pub(super) struct Keys {
    rows: HashMap<&'static str, FocusHandle>,
    open: Option<Open>,
    /// The new keys can still be down, and would do what they do from now on.
    settles: bool,
}

impl Keys {
    pub fn new(cx: &App) -> Self {
        let stop = |command: &Command| (command.id, cx.focus_handle().tab_stop(true));
        Self {
            rows: COMMANDS.iter().map(stop).collect(),
            open: None,
            settles: false,
        }
    }
}

/// Why a command can't have these keys, in words.
fn why(refused: Refused, keys: &str) -> SharedString {
    match refused {
        Refused::NeedsModifier => MODIFIER.into(),
        Refused::Reserved => format!("{keys} belongs to your system. Take other keys.").into(),
        Refused::Writing => {
            format!("{keys} is needed for writing and copying. Take other keys.").into()
        }
        Refused::Taken(owner) => {
            let owner = COMMANDS.iter().find(|command| command.id == owner);
            let owner = owner.map_or("another command", |command| command.label);
            format!("{keys} is already “{owner}”. Take other keys, or change that one first.")
                .into()
        }
        // The page only has those that there are.
        Refused::UnknownCommand => UNUSABLE.into(),
    }
}

impl SettingsView {
    fn open_keys(&mut self, id: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.keys.open.as_ref().is_some_and(|open| open.id == id) {
            return self.close_keys(w, cx);
        }
        let field = cx.focus_handle().tab_stop(true);
        w.focus(&field, cx);
        self.keys.open = Some(Open {
            id,
            field,
            problem: None,
        });
        cx.notify();
    }

    /// The keyboard goes back to the row, which says what it has now.
    fn close_keys(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let open = self.keys.open.take();
        if let Some(row) = open.and_then(|open| self.keys.rows.get(open.id)) {
            w.focus(row, cx);
        }
        cx.notify();
    }

    /// The change has happened, or there is a reason against it.
    fn changed(
        &mut self,
        result: Result<(), SharedString>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.host.announce("Shortcut changed", cx);
                self.close_keys(w, cx);
            }
            Err(problem) => {
                if let Some(open) = &mut self.keys.open {
                    open.problem = Some(problem);
                }
                cx.notify();
            }
        }
    }

    /// Hears every key before the window does, so that keys that are taken say so and do nothing.
    fn record(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.keys.open.as_ref().map(|open| open.id) else {
            return;
        };
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let plain = m == Modifiers::default();
        if key == "tab" && (plain || m == Modifiers::shift()) {
            return;
        }
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        if key == "escape" && plain {
            return self.close_keys(w, cx);
        }
        let keymap = Settings::get(cx).keymap();
        let pressed = chord(key, m).and_then(|pressed| keymap.recorded(&pressed));
        let result = match pressed {
            Some(pressed) => {
                let keys = pressed.label(Platform::current());
                let result = Settings::rebind(id, Some(pressed), cx);
                result.map_err(|refused| why(refused, &keys))
            }
            None => Err(UNUSABLE.into()),
        };
        self.keys.settles = result.is_ok();
        self.changed(result, w, cx);
    }

    /// What is below the row of a command while somebody changes it.
    fn editor(
        &self,
        command: &'static Command,
        open: &Open,
        colors: Colors,
        settings: &Settings,
        cx: &Context<Self>,
    ) -> Div {
        let id = command.id;
        let name = |part: &str| self.host.control_id(&format!("settings.key.{id}.{part}"));
        let button = |part: &str, words: SharedString| {
            kit::button(colors, name(part), words.clone(), Kind::Other, true)
                .aria_label(format!("{words}, {}", command.label))
        };
        let usual = settings.keymap.usual(id);
        let usual: SharedString = if usual.is_empty() {
            "Back to no shortcut".into()
        } else {
            format!("Back to {usual}").into()
        };
        let field = name("new");
        col()
            .w_full()
            .gap_3()
            .p_3()
            .bg(c(colors.surface_1))
            .child(
                row()
                    .id(field.clone())
                    .stable(field)
                    .role(Role::TextInput)
                    .aria_label(format!("New shortcut for {}", command.label))
                    .aria_description(HOW)
                    .track_focus(&open.field)
                    .on_key_down(cx.listener(Self::record))
                    .w_full()
                    .min_h(s(9))
                    .px_3()
                    .rounded(s(1))
                    .border_1()
                    .border_color(c(colors.control))
                    .focus(|x| x.shadow(ring(colors)))
                    .child(div().text_color(c(colors.text_muted)).child(PRESS)),
            )
            .children(
                open.problem
                    .clone()
                    .map(|problem| kit::status(colors, name("problem"), problem, true)),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .when(settings.keymap.is_changed(id), |x| {
                        let back = cx.listener(move |this, _, w, cx| {
                            let usual = Settings::get(cx).keymap().usual(id);
                            let result = Settings::reset(id, cx);
                            let result = result.map_err(|refused| why(refused, &usual));
                            this.changed(result, w, cx);
                        });
                        x.child(button("usual", usual).on_click(back))
                    })
                    .when(settings.keymap.chord(id).is_some(), |x| {
                        let remove = cx.listener(move |this, _, w, cx| {
                            // Nothing can be against that.
                            let result = Settings::rebind(id, None, cx);
                            this.changed(result.map_err(|refused| why(refused, "")), w, cx);
                        });
                        x.child(button("remove", "Remove the shortcut".into()).on_click(remove))
                    })
                    .child(
                        button("cancel", "Cancel".into())
                            .on_click(cx.listener(|this, _, w, cx| this.close_keys(w, cx))),
                    ),
            )
    }

    pub(super) fn shortcuts(
        &self,
        colors: Colors,
        settings: &Settings,
        cx: &Context<Self>,
    ) -> Control {
        let rows = COMMANDS.iter().map(|command| {
            let id = command.id;
            let keys = settings.keymap.label(id);
            let keys = if keys.is_empty() { NONE.into() } else { keys };
            let changed = settings.keymap.is_changed(id);
            let mark = if changed { ", changed" } else { "" };
            let open = self.keys.open.as_ref().filter(|open| open.id == id);
            let name = self.host.control_id(&format!("settings.key.{id}"));
            let head = control(colors, name, format!("{}, {keys}{mark}", command.label))
                .aria_expanded(open.is_some())
                .when_some(self.keys.rows.get(id), |x, row| x.track_focus(row))
                .w_full()
                .min_h(s(8))
                .px_2()
                .gap_3()
                .justify_start()
                .hover(|x| x.bg(c(colors.surface_2)))
                .child(div().flex_1().min_w_0().child(command.label))
                .when(changed, |x| {
                    x.child(tiny("Changed").text_color(c(colors.text_muted)))
                })
                .child(tiny(keys).font_weight(weight(Weight::Semibold)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if !event.is_held {
                        this.keys.settles = false;
                    } else if this.keys.settles {
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |this, _, w, cx| this.open_keys(id, w, cx)));
            col()
                .w_full()
                .border_b_1()
                .border_color(c(colors.border))
                .child(head)
                .children(open.map(|open| self.editor(command, open, colors, settings, cx)))
        });
        let any = !settings.keymap.changes().is_empty();
        let all = self.host.control_id("settings.keys.usual");
        let all = kit::button(
            colors,
            all,
            "Back to all the usual shortcuts",
            Kind::Other,
            any,
        );
        let all = all.when(any, |x| {
            x.on_click(cx.listener(|this, _, w, cx| {
                Settings::reset_all(cx);
                this.keys.open = None;
                this.host.announce("The usual shortcuts are back", cx);
                // The button has nothing more to do.
                let first = COMMANDS.first().and_then(|one| this.keys.rows.get(one.id));
                if let Some(first) = first {
                    w.focus(first, cx);
                }
                cx.notify();
            }))
        });
        col()
            .id("shortcuts")
            .stable(self.host.control_id("settings.shortcuts"))
            .role(Role::Group)
            .aria_label("Keyboard shortcuts")
            .gap_3()
            .child(kit::paragraph(
                self.host.control_id("settings.keys.about"),
                ABOUT,
            ))
            .child(row().child(all))
            .child(col().w_full().children(rows))
    }
}
