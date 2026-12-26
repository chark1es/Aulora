//! The theme choice, how it follows the system, and that a frame never mixes
//! two palettes.
use super::*;
use aulora_tokens::{DARK, LIGHT, Palette};
use core::prelude::v1::test;

fn choice(v: &mut VisualTestContext, s: &Entity<Shell>) -> (Theme, &'static Palette) {
    v.update(|_, cx| (s.read(cx).theme, s.read(cx).colors()))
}
fn system(v: &mut VisualTestContext, s: &Entity<Shell>, appearance: WindowAppearance) {
    v.update(|_, cx| s.update(cx, |s, cx| s.system_changed(appearance, cx)));
    v.run_until_parked();
}
/// Asserts the frame fills surfaces from `on` and none from `off`. The paper
/// is left out because both themes share it.
fn assert_painted(v: &mut VisualTestContext, on: &Palette, off: &Palette) {
    let quads = v.update(|w, cx| {
        w.draw(cx).clear(cx);
        w.painted_quads()
    });
    let painted = |color| {
        let fill = Background::from(c(color));
        quads.iter().any(|q| q.background == fill)
    };
    let surfaces = |p: &Palette| {
        [
            ("bg", p.bg),
            ("surface 1", p.surface_1),
            ("surface 2", p.surface_2),
            ("surface 3", p.surface_3),
            ("rail", p.rail),
            ("chat", p.chat),
            ("call", p.call),
            ("backdrop", p.backdrop),
            ("border", p.border),
            ("accent", p.accent),
        ]
    };
    for (name, color) in surfaces(on) {
        assert!(painted(color), "{name} is missing");
    }
    for (name, color) in surfaces(off) {
        assert!(!painted(color), "{name} is from the other theme");
    }
}

#[test]
fn account_menu_switches_the_theme_from_the_keyboard() {
    let (mut v, s) = shell();
    assert_eq!(choice(&mut v, &s), (Theme::Dark, &DARK));
    assert_painted(&mut v, &DARK, &LIGHT);
    v.update(|w, cx| w.focus(&s.read(cx).openers[&Menu::Account].focus.clone(), cx));
    v.run_until_parked();
    v.shell_keys("down l");
    assert_focus(&mut v, "menu.8");
    v.shell_keys("enter");
    assert_focus(&mut v, "account");
    assert_eq!(choice(&mut v, &s), (Theme::Light, &LIGHT));
    assert_painted(&mut v, &LIGHT, &DARK);
    v.update(|_, cx| assert_eq!(s.read(cx).feedback.announcement, "Light theme on"));

    v.shell_keys("down");
    let frame = tree(&mut v);
    let controls = manifest::controls(&frame);
    for (id, on) in [
        ("menu.1", "True"),
        ("menu.7", "False"),
        ("menu.8", "True"),
        ("menu.9", "False"),
    ] {
        assert_eq!(controls[id]["role"], "MenuItemRadio");
        assert_eq!(controls[id]["toggled"], on, "{id}");
    }
}

#[test]
fn jump_offers_the_themes_and_names_the_current_one() {
    let (mut v, s) = shell();
    v.shell_keys("ctrl-k d a r k");
    let frame = tree(&mut v);
    assert_eq!(
        manifest::controls(&frame)["option.0"]["label"],
        "Dark theme, current"
    );
    v.shell_keys("escape ctrl-k l i g h t enter");
    assert_focus(&mut v, "composer");
    assert_eq!(choice(&mut v, &s), (Theme::Light, &LIGHT));
    v.shell_keys("ctrl-k m a t c h enter");
    assert_eq!(choice(&mut v, &s).0, Theme::System);
}

#[test]
fn only_the_system_theme_follows_the_system() {
    use WindowAppearance::*;
    let (mut v, s) = shell();
    system(&mut v, &s, Light);
    assert_eq!(choice(&mut v, &s), (Theme::Dark, &DARK));
    v.update(|_, cx| s.update(cx, |s, cx| s.use_theme(Theme::System, cx)));
    v.run_until_parked();
    assert_painted(&mut v, &LIGHT, &DARK);
    system(&mut v, &s, VibrantDark);
    assert_painted(&mut v, &DARK, &LIGHT);
    // A change made under an explicit theme counts once System is chosen.
    v.update(|_, cx| s.update(cx, |s, cx| s.use_theme(Theme::Dark, cx)));
    system(&mut v, &s, Light);
    v.update(|_, cx| s.update(cx, |s, cx| s.use_theme(Theme::System, cx)));
    assert_eq!(choice(&mut v, &s), (Theme::System, &LIGHT));
}

#[test]
fn only_a_choice_made_here_is_emitted() {
    let (mut v, s) = shell();
    let chosen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = chosen.clone();
    v.update(|_, cx| {
        cx.subscribe(&s, move |_, event: &ThemeChosen, _| {
            log.borrow_mut().push(event.0);
        })
        .detach();
        s.update(cx, |s, cx| s.restore_theme(Theme::System, cx))
    });
    system(&mut v, &s, WindowAppearance::Light);
    assert_eq!(choice(&mut v, &s), (Theme::System, &LIGHT));
    assert_painted(&mut v, &LIGHT, &DARK);
    v.update(|_, cx| assert_eq!(s.read(cx).feedback.announcement, ""));
    assert!(chosen.borrow().is_empty());

    v.shell_keys("ctrl-k d a r k enter");
    v.shell_keys("ctrl-k m a t c h enter");
    // System is emitted as itself, not as the scheme it resolves to.
    assert_eq!(*chosen.borrow(), [Theme::Dark, Theme::System]);
}
