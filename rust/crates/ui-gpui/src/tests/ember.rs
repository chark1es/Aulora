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
    v.shell_keys("ctrl-k");
    assert_focus(&mut v, "query");
    v.shell_keys("n e x t");
    v.shell_keys("ctrl-w ctrl-tab f6 tab alt-enter");
    assert_focus(&mut v, "query");
    v.update(|_, cx| assert_eq!(s.read(cx).workspace.current().active(), DESIGN));
    v.shell_keys("enter");
    assert_focus(&mut v, "tab.2");
    v.shell_keys("ctrl-t");
    type_query(&mut v, &s, "previous");
    v.shell_keys("enter");
    assert_focus(&mut v, "query");
    v.shell_keys("ctrl-k enter");
    assert_focus(&mut v, "tab.1");
    v.shell_keys("ctrl-shift-tab ctrl-shift-tab");
    assert_focus(&mut v, "tab.3");
}
#[test]
fn switcher_and_account() {
    let (mut v, s) = shell();
    v.simulate_click(point(px(180.), px(24.)), Modifiers::default());
    assert_focus(&mut v, "menu.0");
    v.shell_keys("up");
    assert_focus(&mut v, "menu.5");
    v.shell_keys("home n");
    assert_focus(&mut v, "menu.1");
    v.shell_keys("enter");
    v.update(|_, cx| assert_eq!(s.read(cx).server, 1));
    v.shell_keys("ctrl-shift-1");
    assert_focus(&mut v, "composer");
    v.simulate_click(point(px(32.), px(866.)), Modifiers::default());
    assert_focus(&mut v, "menu.1");
    v.shell_keys("end up up enter");
    v.update(|_, cx| assert!(s.read(cx).server_list));
    assert_focus(&mut v, "account");
}
#[test]
fn preedit_precedes_commands() {
    let (mut v, s) = shell();
    for palette in [false, true] {
        if palette {
            v.shell_keys("ctrl-k")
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
        v.shell_keys("ctrl-shift-m f6 ctrl-w escape enter");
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
        v.shell_keys(key);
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
    v.shell_keys("ctrl-w ctrl-w ctrl-w");
    v.update(|_, cx| assert_eq!(s.read(cx).workspace.focused(), CHAT));
    v.shell_keys("ctrl-w ctrl-w ctrl-w ctrl-w");
    assert_focus(&mut v, "open");
    v.shell_keys("ctrl-k");
    type_query(&mut v, &s, "next");
    v.shell_keys("enter");
    assert_focus(&mut v, "open");
    v.shell_keys("ctrl-t");
    type_query(&mut v, &s, "roadmap");
    v.shell_keys("shift-enter");
    v.update(|_, cx| assert!(matches!(s.read(cx).workspace.root(), Node::Leaf(_))));
}

#[test]
fn four_leaf_limit_and_collapse() {
    let (mut v, s) = shell();
    v.shell_keys("alt-2 alt-shift-down");
    v.update(|w, cx| assert_eq!(s.read(cx).columns(s.read(cx).width(w)).count, 3));
    v.shell_keys("shift-f6 alt-2 alt-shift-down");
    v.update(|w, cx| assert_eq!(s.read(cx).columns(s.read(cx).width(w)).count, 4));
    v.shell_keys("shift-f6 alt-1 alt-shift-down");
    v.update(|w, cx| assert_eq!(s.read(cx).columns(s.read(cx).width(w)).count, 4));
    v.shell_keys("f6 ctrl-w");
    v.update(|w, cx| assert_eq!(s.read(cx).columns(s.read(cx).width(w)).count, 3));
}
#[test]
fn drafts_follow_conversation_and_server() {
    let (mut v, s) = shell();
    v.shell_keys("m a p");
    let value = |v: &mut VisualTestContext| {
        v.update(|_, cx| {
            let shell = s.read(cx);
            shell
                .editor(shell.workspace.current().active())
                .read(cx)
                .content
                .clone()
        })
    };
    v.update(|w, cx| s.update(cx, |s, cx| s.show_other(CHAT, w, cx)));
    v.run_until_parked();
    assert_eq!(value(&mut v), "map");
    v.shell_keys("s f6");
    assert_eq!(value(&mut v), "maps");
    v.update(|w, cx| s.update(cx, |s, cx| s.navigate(GENERAL, w, cx)));
    v.run_until_parked();
    assert_eq!(value(&mut v), "");
    v.shell_keys("alt-left");
    assert_eq!(value(&mut v), "maps");
    v.shell_keys("ctrl-shift-2");
    v.update(|w, cx| s.update(cx, |s, cx| s.navigate(DESIGN, w, cx)));
    v.run_until_parked();
    assert_eq!(value(&mut v), "");
    v.shell_keys("ctrl-shift-1");
    assert_eq!(value(&mut v), "maps");
}

#[test]
fn palette_reveals_folded_tabs_and_wraps() {
    let (mut view, shell) = shell();
    view.update(|w, cx| shell.update(cx, |s, cx| s.resize(400., w, cx)));
    view.run_until_parked();
    view.update(|w, cx| assert!(!shell.read(cx).tabs[&NOTES].is_rendered(w)));
    for (query, expected) in [("previous", "tab.3"), ("next", "tab.0")] {
        view.shell_keys("ctrl-k");
        type_query(&mut view, &shell, query);
        view.shell_keys("enter");
        assert_focus(&mut view, expected);
        view.update(|w, cx| assert!(w.focused(cx).unwrap().is_rendered(w)));
    }
}

#[test]
fn menu_shortcuts_and_typeahead() {
    let (mut view, _) = shell();
    view.simulate_click(point(px(32.), px(866.)), Modifiers::default());
    view.shell_keys("s");
    assert_focus(&mut view, "menu.6");
    view.shell_keys("s");
    assert_focus(&mut view, "menu.7");
    view.shell_keys("ctrl-tab");
    assert_focus(&mut view, "tab.1");
}
