//! Menus opened by a right click, the menu key or Shift+F10. They are the
//! shell's own menus (I-4), so they read, look and close like the others.
use super::*;

/// What a text field's menu does, through the actions its keys use.
#[derive(Clone, Copy)]
pub(super) enum Edit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

pub(super) fn field_items() -> Vec<Item> {
    [
        ("Cut", Edit::Cut),
        ("Copy", Edit::Copy),
        ("Paste", Edit::Paste),
        ("Select all", Edit::SelectAll),
    ]
    .map(|(label, edit)| Item::new(label, Action::Edit(edit)))
    .into()
}

impl Edit {
    pub(super) fn run(self, w: &mut Window, cx: &mut App) {
        let action: Box<dyn gpui::Action> = match self {
            Self::Cut => Box::new(input::Cut),
            Self::Copy => Box::new(input::Copy),
            Self::Paste => Box::new(input::Paste),
            Self::SelectAll => Box::new(input::SelectAll),
        };
        w.dispatch_action(action, cx);
    }
}

impl Shell {
    fn open_context_menu(
        &mut self,
        menu: Menu,
        origin: FocusHandle,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(w, cx);
        self.context = Opener::new(cx);
        self.context.focus = origin;
        self.context.at.set(Bounds::new(at, Size::default()));
        self.open_menu(menu, None, w, cx);
    }

    pub(crate) fn open_tab_menu(
        &mut self,
        tab: Tab,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = self.views.tabs[&tab].clone();
        self.open_context_menu(Menu::Tab(tab), origin, at, w, cx);
    }

    /// A right click that no element took. In a text field, which has taken
    /// focus by now, it opens the field's menu.
    pub(crate) fn context_click(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_field_menu(e.position, w, cx);
    }

    fn open_field_menu(
        &mut self,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Only text fields take Paste. The palette owns its own field (I-6).
        if self.popup.is_some() || !w.is_action_available(&input::Paste, cx) {
            return false;
        }
        let Some(field) = w.focused(cx) else {
            return false;
        };
        self.open_context_menu(Menu::Field, field, at, w, cx);
        true
    }

    /// The menu key or Shift+F10 on a tab, its close button or a field.
    pub(crate) fn context_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let plain = m == Modifiers::default();
        if !(key == "menu" && plain || key == "f10" && m == Modifiers::shift()) {
            return false;
        }
        if let Some(tab) = self.focused_tab(w) {
            let leaf = self.workspace.current();
            let before = leaf.tabs().iter().take_while(|it| **it != tab);
            let x: f32 = before
                .map(|it| navigation::tabs::tab_width(self.views.routes[it]))
                .sum();
            let left = self.pane_start(leaf.id, w) + x;
            self.open_tab_menu(tab, point(d(left), s(22)), w, cx);
            return true;
        }
        if let Some(menu) = self.focused_opener(w) {
            self.open_menu(menu, Some(false), w, cx);
            return true;
        }
        self.open_field_menu(w.mouse_position(), w, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{focused, press, shell, tree, type_text};
    use core::prelude::v1::test;

    fn right_click(v: &mut VisualTestContext, at: Point<Pixels>) {
        v.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        v.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        v.run_until_parked();
    }

    #[test]
    fn a_tab_menu_copies_its_link_and_returns_to_the_tab() {
        let (mut v, s) = shell();
        let tab = v.debug_bounds("tab.1").unwrap();
        right_click(&mut v, tab.center());
        assert_eq!(focused(&mut v), "menu.0");
        press(&mut v, "down");
        press(&mut v, "enter");
        assert_eq!(focused(&mut v), "tab.1");
        v.update(|_, cx| {
            let copied = cx.read_from_clipboard().and_then(|it| it.text());
            assert_eq!(
                copied.as_deref(),
                Some("aulora://open/RS/board/board/launch")
            );
            // The active tab is still the one the reader was in.
            assert_eq!(s.read(cx).workspace.current().active(), DESIGN);
        });
        press(&mut v, "shift-f10");
        press(&mut v, "enter");
        v.update(|_, cx| assert!(s.read(cx).workspace.root().owner(BOARD).is_none()));
    }

    #[test]
    fn a_field_menu_edits_that_field_and_keeps_focus_in_it() {
        let (mut v, s) = shell();
        type_text(&mut v, "map");
        press(&mut v, "menu");
        let page = tree(&mut v);
        let labels: Vec<_> = crate::tests::manifest::controls(&page)
            .into_iter()
            .filter(|(id, _)| id.starts_with("menu."))
            .map(|(_, node)| node["label"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(labels, ["Cut", "Copy", "Paste", "Select all"]);
        press(&mut v, "end");
        press(&mut v, "enter");
        press(&mut v, "menu");
        press(&mut v, "enter");
        assert_eq!(focused(&mut v), "composer");
        v.update(|_, cx| {
            assert_eq!(s.read(cx).input.read(cx).content.as_ref(), "");
            let cut = cx.read_from_clipboard().and_then(|it| it.text());
            assert_eq!(cut.as_deref(), Some("map"));
        });
    }
}
