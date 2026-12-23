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

/// Whether the last frame drew the ring, which only the focused item may.
fn ringed(v: &mut VisualTestContext, shell: &Entity<Shell>) -> bool {
    let (rings, scale) = v.update(|w, cx| {
        w.draw(cx).clear(cx);
        let marker = Background::from(crate::overlay::TEST_RING);
        let rings: Vec<_> = w
            .painted_quads()
            .into_iter()
            .filter(|q| q.background == marker)
            .map(|q| q.bounds)
            .collect();
        (rings, w.scale_factor())
    });
    if rings.is_empty() {
        return false;
    }
    let index = v.update(|_, cx| shell.read(cx).popup.as_ref().unwrap().index);
    let item = bounds(v, format!("menu.{index}").leak());
    let item = item.scale(scale);
    assert!(
        rings.iter().all(|ring| *ring == item),
        "the ring is on the focused item: {rings:?} {item:?}"
    );
    true
}

/// A pointer open rings nothing until the keyboard is used, and a keyboard
/// open rings the focused item at once.
fn check_rings(v: &mut VisualTestContext, shell: &Entity<Shell>, button: Point<Pixels>) {
    click(v, button);
    assert!(!ringed(v, shell), "no ring after a pointer open");
    press(v, "down");
    assert!(ringed(v, shell), "the first arrow key shows it");
    press(v, "escape");
    for key in ["enter", "space", "down", "up"] {
        press(v, key);
        assert!(ringed(v, shell), "{key} opens with a ring");
        press(v, "escape");
    }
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
    check_rings(v, shell, button);
    check_focus_leaving(v, shell, menu, button);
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

/// Focus moved elsewhere, as an assistive technology's Focus action does,
/// dismisses the menu and stays there.
fn check_focus_leaving(
    v: &mut VisualTestContext,
    shell: &Entity<Shell>,
    menu: Menu,
    button: Point<Pixels>,
) {
    click(v, button);
    let elsewhere = v.update(|_, cx| shell.read(cx).divider.clone());
    v.update(|w, cx| w.focus(&elsewhere, cx));
    v.run_until_parked();
    assert_eq!(v.update(|_, cx| shell.read(cx).menu()), None, "{menu:?}");
    assert!(v.update(|w, _| elsewhere.is_focused(w)), "{menu:?}");
    // Back on the button, as the checks that follow expect.
    click(v, button);
    click(v, button);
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

/// Asserts `inner` sits `inset` inside the panel's 1px border on both sides.
pub(crate) fn assert_across(panel: Bounds<Pixels>, inner: Bounds<Pixels>, inset: f32) {
    let edge = px(1. + inset);
    assert_eq!(
        (inner.left(), inner.right()),
        (panel.left() + edge, panel.right() - edge)
    );
}

fn bounds(v: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    v.debug_bounds(selector).expect(selector)
}

#[test]
fn every_menu_insets_its_items_by_four_pixels() {
    for menu in [
        Menu::Servers,
        Menu::Elsewhere,
        Menu::Account,
        Menu::Tabs(CHAT),
        Menu::Tabs(DRIVE),
        Menu::Compose(DESIGN),
    ] {
        let (mut v, shell) = shell();
        let button = centre(&mut v, &shell, menu);
        click(&mut v, button);
        let panel = bounds(&mut v, "menu");
        if menu == Menu::Account {
            // The header keeps the panel's width, so its rule does too.
            assert_across(panel, bounds(&mut v, "menu.header"), 0.);
            assert_across(panel, bounds(&mut v, "menu.1"), 4.);
        } else {
            let first = bounds(&mut v, "menu.0");
            assert_across(panel, first, 4.);
            assert_eq!(first.top(), panel.top() + px(5.));
        }
    }
}

#[test]
fn switcher_rules_cross_the_panel_between_inset_rows() {
    let (mut v, shell) = shell();
    let button = centre(&mut v, &shell, Menu::Servers);
    click(&mut v, button);
    let panel = bounds(&mut v, "menu");
    for (above, rule, row) in [
        ("menu.3", "menu.rule.4", "menu.4"),
        ("menu.4", "menu.rule.5", "menu.5"),
    ] {
        let (above, rule, row) = (
            bounds(&mut v, above),
            bounds(&mut v, rule),
            bounds(&mut v, row),
        );
        assert_across(panel, rule, 0.);
        assert_across(panel, row, 4.);
        assert_eq!(rule.size.height, px(1.));
        assert_eq!(rule.top(), above.bottom() + px(4.));
        assert_eq!(row.top(), rule.bottom() + px(4.));
    }
    assert_eq!(bounds(&mut v, "menu.4").size.height, px(40.));
    // 01g's `.hint-row`.
    assert_eq!(bounds(&mut v, "menu.5").size.height, px(36.));
}
