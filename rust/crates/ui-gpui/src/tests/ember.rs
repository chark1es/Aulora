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
    v.update(|w, cx| w.focus(&s.read(cx).views.tabs[&BOARD].clone(), cx));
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
        assert_eq!(s.views.routes[&s.workspace.current().active()], DESIGN);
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
    view.update(|w, cx| assert!(!shell.read(cx).views.tabs[&NOTES].is_rendered(w)));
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

#[test]
fn clipboard_line_endings_are_single_spaces() {
    let (mut v, s) = shell();
    v.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("a\r\nあ\rb\nc".into())));
    v.shell_keys(if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    });
    v.update(|_, cx| assert_eq!(s.read(cx).input.read(cx).content, "a あ b c"));
}

#[test]
fn duplicate_roadmap_scrolls_only_the_focused_copy() {
    let (mut v, s) = shell();
    v.update(|w, cx| s.update(cx, |s, cx| s.show_other(DRIVE, w, cx)));
    v.run_until_parked();
    v.shell_keys("down");
    v.update(|w, cx| {
        let s = s.read(cx);
        let copy = &s.views.papers[&s.workspace.current().active()];
        let original = &s.views.papers[&ROADMAP];
        assert!(copy.focus.is_focused(w));
        assert!(!original.focus.is_focused(w));
        assert!(copy.scroll.offset().y < px(0.));
        assert_eq!(original.scroll.offset().y, px(0.));
    });
    let frame = tree(&mut v);
    let nodes = manifest::controls(&frame);
    for id in ["paper", "anchor", "formatting", "Undo"] {
        assert!(nodes.contains_key(id));
        assert!(nodes.contains_key(format!("{id}.view.11").as_str()));
    }
    v.shell_keys("shift-tab right tab");
    assert_focus(&mut v, "paper.view.11");
    v.update(|w, cx| w.focus(&s.read(cx).views.papers[&ROADMAP].focus.clone(), cx));
    v.run_until_parked();
    v.shell_keys("shift-tab");
    assert_focus(&mut v, "Undo");
    v.update(|w, cx| w.focus(&s.read(cx).views.papers[&Tab(11)].focus.clone(), cx));
    v.run_until_parked();
    v.shell_keys("shift-tab");
    assert_focus(&mut v, "Redo.view.11");
    v.shell_keys("tab tab");
    assert_focus(&mut v, "anchor.view.11");
    v.update(|w, cx| assert!(!s.read(cx).views.papers[&ROADMAP].anchor.is_focused(w)));
    press(&mut v, "enter");
    assert_focus(&mut v, "tick");
    press(&mut v, "enter");
    assert_focus(&mut v, "anchor.view.11");
}

#[test]
fn thread_links_use_the_timeline_and_roadmap_in_the_same_leaf() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.show_other(CHAT, w, cx);
            s.command(Command::Activate(ROADMAP), w, cx);
            s.show_other(DRIVE, w, cx);
        })
    });
    v.run_until_parked();
    for (paper, anchor, tick) in [
        (ROADMAP, "anchor", "tick.view.11"),
        (Tab(12), "anchor.view.12", "tick"),
    ] {
        v.update(|w, cx| w.focus(&s.read(cx).views.papers[&paper].anchor.clone(), cx));
        v.run_until_parked();
        assert_focus(&mut v, anchor);
        press(&mut v, "enter");
        assert_focus(&mut v, tick);
        press(&mut v, "space");
        assert_focus(&mut v, anchor);
    }
}

#[test]
fn duplicate_chat_has_independent_rows_and_menu_focus() {
    let (mut v, s) = shell();
    v.update(|w, cx| s.update(cx, |s, cx| s.show_other(CHAT, w, cx)));
    v.run_until_parked();
    let frame = tree(&mut v);
    let nodes = manifest::controls(&frame);
    for id in ["timeline", "composer", "Add to message"] {
        assert!(nodes.contains_key(id));
        assert!(nodes.contains_key(format!("{id}.view.11").as_str()));
    }
    v.shell_keys("tab down");
    assert_focus(&mut v, "menu.0");
    let frame = tree(&mut v);
    let nodes = manifest::controls(&frame);
    assert_eq!(nodes["Add to message"]["expanded"], false);
    assert_eq!(nodes["Add to message.view.11"]["expanded"], true);
    v.shell_keys("escape");
    assert_focus(&mut v, "Add to message.view.11");
    v.update(|w, cx| {
        w.focus(
            &s.read(cx).views.timelines[&Tab(11)].rows[996].focus.clone(),
            cx,
        )
    });
    v.shell_keys("up up up");
    assert_focus(&mut v, "view.11.row.993");
    v.update(|_, cx| {
        let timelines = &s.read(cx).views.timelines;
        assert!(timelines[&Tab(11)].list.logical_scroll_top().item_ix <= 993);
        assert!(timelines[&DESIGN].list.logical_scroll_top().item_ix > 993);
    });
}

#[test]
fn directory_disclosures_preserve_focus_and_hide_only_their_group() {
    for (name, child, other) in [
        ("Channels", "general", "Mira Solen"),
        ("Direct messages", "Mira Solen", "general"),
    ] {
        let (mut v, s) = shell();
        v.update(|w, cx| w.focus(&s.read(cx).divider.clone(), cx));
        for _ in 0..60 {
            v.shell_keys("tab");
            let frame = tree(&mut v);
            if frame["nodes"][frame["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"] == name {
                break;
            }
        }
        assert_focus(&mut v, name);
        for (key, expanded) in [("enter", false), ("space", true)] {
            press(&mut v, key);
            assert_focus(&mut v, name);
            let frame = tree(&mut v);
            let controls = manifest::controls(&frame);
            assert_eq!(controls[name]["expanded"], expanded);
            assert_eq!(controls.contains_key(child), expanded);
            assert!(controls.contains_key(other));
        }
    }
}

#[test]
fn back_exhausts_the_seeded_history_and_forward_restores_design() {
    let (mut view, shell) = shell();
    for (button, route) in [("Back", GENERAL), ("Forward", DESIGN)] {
        view.update(|w, cx| w.focus(&shell.read(cx).divider.clone(), cx));
        view.shell_keys("tab tab tab");
        assert_focus(&mut view, button);
        press(&mut view, "enter");
        assert_focus(&mut view, "composer");
        view.update(|_, cx| assert_eq!(shell.read(cx).views.routes[&DESIGN], route));
        let frame = tree(&mut view);
        let controls = manifest::controls(&frame);
        assert_eq!(controls[button]["role_description"], "disabled");
        assert!(controls[button]["on_action"].is_null());
    }
}

#[test]
fn read_only_toolbar_is_one_stop_and_never_edits_or_announces() {
    let (mut view, shell) = shell();
    view.shell_keys("f6 shift-tab");
    let frame = tree(&mut view);
    let controls = manifest::controls(&frame);
    let reason = "Read only. Editing isn't available for this document.";
    assert_eq!(controls["formatting"]["description"], reason);
    assert_eq!(controls["formatting"]["orientation"], "Horizontal");
    for name in [
        "Undo",
        "Redo",
        "Paragraph",
        "Bold",
        "Italic",
        "Underline",
        "Insert link",
        "Bulleted list",
    ] {
        assert_focus(&mut view, name);
        assert_eq!(controls[name]["description"], reason);
        for key in ["space", "enter"] {
            press(&mut view, key);
            assert_focus(&mut view, name);
        }
        view.shell_keys("right");
    }
    assert_focus(&mut view, "Undo");
    view.shell_keys("left");
    assert_focus(&mut view, "Bulleted list");
    view.shell_keys("home");
    assert_focus(&mut view, "Undo");
    view.shell_keys("end left tab");
    assert_focus(&mut view, "paper");
    view.shell_keys("shift-tab");
    assert_focus(&mut view, "Insert link");
    view.shell_keys("shift-tab");
    assert_focus(&mut view, "Document options");
    view.shell_keys("tab");
    assert_focus(&mut view, "Insert link");
    view.update(|_, cx| assert_eq!(shell.read(cx).feedback.generation, 0));
    let frame = tree(&mut view);
    let controls = manifest::controls(&frame);
    assert_eq!(controls["Bold"]["toggled"], "True");
    assert_eq!(controls["Italic"]["toggled"], "False");
    assert_eq!(controls["Underline"]["toggled"], "False");
}

#[test]
fn closing_the_last_tab_forgets_history_and_blocks_both_shortcuts() {
    let (mut view, shell) = shell();
    view.shell_keys("f6 ctrl-w ctrl-w alt-2 ctrl-w alt-2 ctrl-w alt-2 ctrl-w");
    view.update(|_, cx| {
        let shell = shell.read(cx);
        assert_eq!(shell.workspace.current().tabs(), &[DESIGN]);
        assert!(shell.views.history.contains_key(&DESIGN));
    });
    view.shell_keys("ctrl-w");
    for key in ["", "alt-left", "alt-right"] {
        if !key.is_empty() {
            view.shell_keys(key);
        }
        assert_focus(&mut view, "open");
        view.update(|_, cx| {
            let shell = shell.read(cx);
            assert!(shell.detached);
            assert!(!shell.views.history.contains_key(&DESIGN));
            assert_eq!(shell.views.routes[&DESIGN], DESIGN);
        });
    }
}
