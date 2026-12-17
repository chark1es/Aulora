use super::*;
use core::prelude::v1::test;

fn type_query(view: &mut VisualTestContext, shell: &Entity<Shell>, text: &str) {
    view.update(|w, cx| {
        shell
            .read(cx)
            .query
            .clone()
            .update(cx, |f, cx| f.replace_text_in_range(None, text, w, cx))
    });
    view.run_until_parked();
}
#[test]
fn palette_cycles_from_focused_button_and_obeys_modality() {
    let (mut v, s) = shell();
    v.update(|w, cx| w.focus(&s.read(cx).tabs[&BOARD].clone(), cx));
    v.simulate_keystrokes("ctrl-k");
    assert_focus(&mut v, "query");
    v.simulate_keystrokes("n e x t");
    v.simulate_keystrokes("ctrl-w ctrl-tab f6 tab alt-enter");
    assert_focus(&mut v, "query");
    v.update(|_, cx| assert_eq!(s.read(cx).workspace.current().active(), DESIGN));
    v.simulate_keystrokes("enter");
    assert_focus(&mut v, "tab.2");
    v.simulate_keystrokes("ctrl-t");
    type_query(&mut v, &s, "previous");
    v.simulate_keystrokes("enter");
    assert_focus(&mut v, "query");
    v.simulate_keystrokes("ctrl-k enter");
    assert_focus(&mut v, "tab.1");
    v.simulate_keystrokes("ctrl-shift-tab ctrl-shift-tab");
    assert_focus(&mut v, "tab.3");
}
#[test]
fn switcher_and_account() {
    let (mut v, s) = shell();
    v.simulate_click(point(px(180.), px(24.)), Modifiers::default());
    assert_focus(&mut v, "menu.0");
    v.simulate_keystrokes("up");
    assert_focus(&mut v, "menu.5");
    v.simulate_keystrokes("home n");
    assert_focus(&mut v, "menu.1");
    v.simulate_keystrokes("enter");
    v.update(|_, cx| assert_eq!(s.read(cx).server, 1));
    v.simulate_keystrokes("ctrl-shift-1");
    assert_focus(&mut v, "composer");
    v.simulate_click(point(px(32.), px(866.)), Modifiers::default());
    assert_focus(&mut v, "menu.1");
    v.simulate_keystrokes("end up up enter");
    v.update(|_, cx| assert!(s.read(cx).server_list));
    assert_focus(&mut v, "account");
}
#[test]
fn preedit_precedes_commands() {
    let (mut v, s) = shell();
    for palette in [false, true] {
        if palette {
            v.simulate_keystrokes("ctrl-k")
        }
        let field = v.update(|_, cx| {
            if palette {
                s.read(cx).query.clone()
            } else {
                s.read(cx).input.clone()
            }
        });
        v.update(|w, cx| {
            field.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(None, "仮", None, w, cx)
            })
        });
        v.simulate_keystrokes("ctrl-shift-m f6 ctrl-w escape enter");
        assert_focus(&mut v, if palette { "query" } else { "composer" });
        v.update(|w, cx| {
            assert!(!s.read(cx).muted);
            field.update(cx, |f, cx| f.replace_text_in_range(None, "確定", w, cx))
        });
    }
}
#[test]
fn divider_and_directory_limits() {
    let (mut v, s) = shell();
    v.update(|w, cx| w.focus(&s.read(cx).divider.clone(), cx));
    for (key, width) in [
        ("home", 400.),
        ("right", 416.),
        ("shift-right", 416.),
        ("end", 976.),
        ("left", 960.),
    ] {
        v.simulate_keystrokes(key);
        v.update(|w, cx| assert_eq!(s.read(cx).pane_width(CHAT, w), width));
    }
    for (width, visible) in [(743., false), (744., true), (745., true)] {
        v.update(|w, cx| s.update(cx, |s, cx| s.resize(width, w, cx)));
        v.run_until_parked();
        let frame = tree(&mut v);
        assert_eq!(
            frame["nodes"]
                .as_object()
                .unwrap()
                .values()
                .any(|n| n["aria"]["tooltip"] == "filter"),
            visible
        );
    }
}
#[test]
fn show_and_close_preserve_both_stacks() {
    let (mut v, s) = shell();
    v.update(|w, cx| s.update(cx, |s, cx| s.show_other(CHAT, w, cx)));
    v.run_until_parked();
    v.update(|_, cx| {
        let s = s.read(cx);
        assert_eq!(s.workspace.current().tabs().len(), 3);
        assert_eq!(s.routes[&s.workspace.current().active()], DESIGN);
        assert_eq!(s.workspace.root().leaf(CHAT).unwrap().tabs().len(), 4);
    });
    v.simulate_keystrokes("ctrl-w ctrl-w ctrl-w");
    v.update(|_, cx| assert_eq!(s.read(cx).workspace.focused(), CHAT));
    v.simulate_keystrokes("ctrl-w ctrl-w ctrl-w ctrl-w");
    assert_focus(&mut v, "open");
    v.simulate_keystrokes("ctrl-k");
    type_query(&mut v, &s, "next");
    v.simulate_keystrokes("enter");
    assert_focus(&mut v, "open");
    v.simulate_keystrokes("ctrl-t");
    type_query(&mut v, &s, "roadmap");
    v.simulate_keystrokes("shift-enter");
    v.update(|_, cx| assert!(matches!(s.read(cx).workspace.root(), Node::Leaf(_))));
}
