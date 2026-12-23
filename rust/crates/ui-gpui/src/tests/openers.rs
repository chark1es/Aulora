//! Every menu button follows I-4: a second click closes its menu, and only
//! a press outside both the menu and its button dismisses it.
use super::*;
use core::prelude::v1::test;

fn state(v: &mut VisualTestContext, shell: &Entity<Shell>, menu: Menu) -> (Option<Menu>, bool) {
    v.update(|w, cx| {
        let shell = shell.read(cx);
        let opener = shell.opener_of(menu).unwrap();
        (shell.menu(), opener.focus.is_focused(w))
    })
}

fn centre(v: &mut VisualTestContext, shell: &Entity<Shell>, menu: Menu) -> Point<Pixels> {
    v.update(|_, cx| shell.read(cx).opener_of(menu).unwrap().at.get().center())
}

/// A click, which is also what an accessibility Click sends: a pointer
/// press and release at the middle of the button.
fn click(v: &mut VisualTestContext, at: Point<Pixels>) {
    v.simulate_click(at, Modifiers::default());
    v.run_until_parked();
}

/// Checks the button of `menu`, then a press on the button of `other`, which
/// the panel of `menu` must not cover.
pub(crate) fn check_opener(
    v: &mut VisualTestContext,
    shell: &Entity<Shell>,
    menu: Menu,
    other: Menu,
) {
    let (open, closed) = ((Some(menu), false), (None, true));
    let button = centre(v, shell, menu);
    click(v, button);
    assert_eq!(state(v, shell, menu), open, "a click opens it");
    click(v, button);
    assert_eq!(state(v, shell, menu), closed, "a second click closes it");
    click(v, button);
    let border = v.update(|_, cx| shell.read(cx).opener_of(menu).unwrap().at.get().origin);
    click(v, border - point(px(0.5), px(0.5)));
    assert_eq!(state(v, shell, menu), closed, "a click on its border too");
    check_abandoned_presses(v, shell, menu, button);
    for key in ["enter", "space", "down", "up"] {
        press(v, key);
        assert_eq!(state(v, shell, menu), open, "{key}");
        press(v, "escape");
        assert_eq!(state(v, shell, menu), closed, "escape after {key}");
    }
    click(v, button);
    click(v, point(px(900.), px(600.)));
    assert_eq!(v.update(|_, cx| shell.read(cx).menu()), None, "outside");
    click(v, button);
    let next = centre(v, shell, other);
    click(v, next);
    assert_eq!(
        state(v, shell, other),
        (Some(other), false),
        "another opener"
    );
    press(v, "escape");
    assert_eq!(state(v, shell, other), closed);
}

/// A drag off the button, or another mouse button on it, leaves the menu
/// open with focus still inside.
fn check_abandoned_presses(
    v: &mut VisualTestContext,
    shell: &Entity<Shell>,
    menu: Menu,
    button: Point<Pixels>,
) {
    click(v, button);
    let item = v.update(|w, cx| w.focused(cx));
    let away = point(px(900.), px(600.));
    let none = Modifiers::default();
    v.simulate_mouse_down(button, MouseButton::Left, none);
    v.simulate_mouse_move(away, MouseButton::Left, none);
    v.simulate_mouse_up(away, MouseButton::Left, none);
    v.simulate_mouse_down(button, MouseButton::Right, none);
    v.simulate_mouse_up(button, MouseButton::Right, none);
    v.run_until_parked();
    assert_eq!(state(v, shell, menu), (Some(menu), false), "abandoned");
    assert_eq!(v.update(|w, cx| w.focused(cx)), item, "focus stays put");
    click(v, button);
    assert_eq!(
        state(v, shell, menu),
        (None, true),
        "then a click closes it"
    );
}

#[test]
fn a_second_click_closes_every_menu() {
    for (menu, other) in [
        (Menu::Servers, Menu::Elsewhere),
        (Menu::Elsewhere, Menu::Tabs(DRIVE)),
        (Menu::Account, Menu::Tabs(CHAT)),
        (Menu::Tabs(CHAT), Menu::Tabs(DRIVE)),
        (Menu::Tabs(DRIVE), Menu::Compose(DESIGN)),
        (Menu::Compose(DESIGN), Menu::Servers),
    ] {
        let (mut v, shell) = shell();
        check_opener(&mut v, &shell, menu, other);
    }
}
