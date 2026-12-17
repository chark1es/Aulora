use super::*;
use core::prelude::v1::test;
use gpui_renderer_wgpu::{CosmicTextSystem, WgpuHeadlessRenderer};
use std::sync::Arc;

trait ShellKeys {
    fn shell_keys(&mut self, sequence: &str);
}
impl ShellKeys for VisualTestContext {
    fn shell_keys(&mut self, sequence: &str) {
        if cfg!(target_os = "macos") {
            let keys = sequence
                .split_whitespace()
                .map(|key| match key {
                    "ctrl-k" => "cmd-k",
                    "ctrl-t" => "cmd-t",
                    "ctrl-w" => "cmd-w",
                    "ctrl-shift-m" => "cmd-shift-m",
                    "ctrl-shift-1" => "ctrl-cmd-1",
                    "ctrl-shift-2" => "ctrl-cmd-2",
                    "alt-1" => "cmd-1",
                    "alt-2" => "cmd-2",
                    "alt-left" => "cmd-[",
                    other => other,
                })
                .collect::<Vec<_>>()
                .join(" ");
            self.simulate_keystrokes(&keys)
        } else {
            self.simulate_keystrokes(sequence)
        }
    }
}

#[test]
#[ignore = "Requires a wgpu adapter. Writes an offscreen diagnostic."]
fn screenshot() {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(CosmicTextSystem::new(t::BODY)),
        Arc::new(()),
        || Ok(Some(Box::new(WgpuHeadlessRenderer::new()?))),
    );
    cx.update(init);
    let window = cx
        .open_window(size(px(1440.), px(900.)), Shell::open)
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    for state in ["initial", "switcher", "server-list"] {
        window
            .update(&mut cx, |shell, w, cx| {
                shell.dismiss(w, cx);
                match state {
                    "switcher" => shell.open_menu(Menu::Servers, None, w, cx),
                    "server-list" => {
                        shell.server_list = true;
                        w.focus(&shell.input.focus_handle(cx), cx);
                        cx.notify()
                    }
                    _ => {}
                }
            })
            .unwrap();
        for _ in 0..5 {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, w, cx| {
                w.simulate_mouse_move(
                    if state == "initial" {
                        point(px(573.), px(525.))
                    } else {
                        point(px(180.), px(24.))
                    },
                    cx,
                );
                w.draw(cx).clear(cx);
            })
            .unwrap();
        }
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(format!("../../target/gpui-01g-{state}.png"))
            .unwrap();
    }
}

pub(super) fn shell() -> (VisualTestContext, Entity<Shell>) {
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(CosmicTextSystem::new(t::BODY)),
    );
    cx.update(init);
    let win = cx.open_window(size(px(1440.), px(900.)), Shell::new);
    let entity = win.update(&mut cx, |_, _, cx| cx.entity()).unwrap();
    let mut view = VisualTestContext::from_window(win.into(), &cx);
    view.simulate_accessibility_activation();
    view.run_until_parked();
    view.update(|w, cx| w.draw(cx).clear(cx));
    (view, entity)
}

fn tree(view: &mut VisualTestContext) -> serde_json::Value {
    view.update(|w, _| serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap())
}
fn assert_focus(view: &mut VisualTestContext, expected: &str) {
    let t = tree(view);
    assert_eq!(
        t["nodes"][t["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"],
        expected
    );
}
#[test]
fn focus_drag_trace() {
    let (mut view, shell) = shell();
    let mut count = 0;
    for step in replay::script() {
        view.executor().advance_clock(step.delay);
        view.update(|w, cx| {
            step.dispatch(w, cx);
            assert!(step.observe(shell.read(cx), w, cx, step.delay));
        });
        view.run_until_parked();
        assert_focus(&mut view, step.expected);
        count += 1;
    }
    assert_eq!(count, 603);
}

#[test]
fn marked_text_replacement() {
    let (mut view, shell) = shell();
    let strings = include_str!("../fixtures/ime.txt");
    assert_eq!(strings.lines().count(), 20);
    view.update(|w, cx| {
        let input = shell.read(cx).input.clone();
        for expected in strings.lines() {
            input.update(cx, |field, cx| {
                field.reset(w, cx);
                field.replace_text_in_range(None, "⛰️ ", w, cx);
                field.replace_and_mark_text_in_range(None, "仮", Some(1..1), w, cx);
                field.replace_and_mark_text_in_range(None, expected, None, w, cx);
                assert_eq!(
                    field.marked_text_range(w, cx),
                    Some(3..3 + expected.encode_utf16().count())
                );
                field.replace_text_in_range(None, expected, w, cx);
                assert_eq!(field.content.as_ref(), format!("⛰️ {expected}"));
                assert_eq!(field.marked_text_range(w, cx), None);
            });
        }
    });
}

#[test]
fn keyboard_sequence() {
    let (mut view, shell) = shell();
    let mut sequence = String::new();
    for key in ["shift-tab", "tab"] {
        view.update(|w, cx| w.focus(&shell.read(cx).input.focus_handle(cx), cx));
        view.run_until_parked();
        for _ in 0..120 {
            let frame = tree(&mut view);
            let focused = &frame["nodes"][frame["gpui_focus"].as_str().unwrap()];
            let name = focused["aria"]["label"].as_str().unwrap();

            sequence.push_str(&format!("{key} · {name}\n"));
            if name == "Resize panes" {
                break;
            }
            view.shell_keys(key);
        }
    }
    assert_eq!(sequence, include_str!("../fixtures/focus.txt"));
}

#[test]
fn tab_interactions() {
    let (mut view, shell) = shell();
    let at = |x| point(px(x), px(70.));
    let active = |view: &mut VisualTestContext| {
        view.update(|_, cx| shell.read(cx).workspace.current().active())
    };
    let board = replay::script().find(|s| s.action == "board").unwrap();
    view.update(|w, cx| board.dispatch(w, cx));
    view.run_until_parked();
    assert_eq!(active(&mut view), BOARD);
    view.shell_keys("alt-shift-left");
    view.update(|_, cx| assert_eq!(shell.read(cx).workspace.current().tabs()[0], BOARD));
    view.simulate_mouse_down(at(110.), MouseButton::Left, Modifiers::default());
    for x in [120., 210., 300., 390., 416.] {
        view.simulate_mouse_move(at(x), MouseButton::Left, Modifiers::default());
    }
    view.simulate_mouse_up(at(416.), MouseButton::Left, Modifiers::default());
    view.update(|_, cx| assert_eq!(shell.read(cx).workspace.current().tabs()[1], BOARD));
    assert_focus(&mut view, "tab.1");
    // The left edge of Design is boundary 0.
    view.simulate_mouse_down(at(262.), MouseButton::Left, Modifiers::default());
    for x in [240., 190., 110.] {
        view.simulate_mouse_move(at(x), MouseButton::Left, Modifiers::default());
    }
    view.simulate_mouse_up(at(110.), MouseButton::Left, Modifiers::default());
    view.update(|_, cx| {
        assert_eq!(
            shell.read(cx).workspace.current().tabs(),
            [BOARD, DESIGN, THEO, NOTES]
        )
    });
    assert_focus(&mut view, "tab.1");
    view.simulate_click(at(416.), Modifiers::default());
    assert_eq!(active(&mut view), THEO);
    view.shell_keys("ctrl-w");
    assert_eq!(active(&mut view), BOARD);
    assert_focus(&mut view, "tab.1");
}

#[cfg(debug_assertions)]
#[test]
fn inactive_close_reserves_space_without_reflow() {
    let (mut view, shell) = shell();
    let tab = view.debug_bounds("tab.1").unwrap();
    let close = view.debug_bounds("close.1").unwrap();
    assert_eq!(close.size, size(px(24.), px(24.)));
    assert!(close.left() >= tab.right());
    let next = view.debug_bounds("tab.2").unwrap();
    view.update(|w, cx| w.focus(&shell.read(cx).closes[&BOARD].clone(), cx));
    view.run_until_parked();
    assert_focus(&mut view, "close.1");
    assert_eq!(view.debug_bounds("tab.2"), Some(next));
    assert_eq!(view.debug_bounds("close.1"), Some(close));
    view.simulate_click(close.center(), Modifiers::default());
    view.update(|_, cx| assert!(shell.read(cx).workspace.root().owner(BOARD).is_none()));
}

#[test]
fn virtualized_message_focus() {
    let (mut view, shell) = shell();
    view.update(|w, cx| {
        let shell = shell.read(cx);
        assert_eq!(shell.timeline.item_count(), 1000);
        w.focus(&shell.rows[996].clone(), cx);
    });
    view.shell_keys("up up up");
    view.update(|w, cx| {
        let shell = shell.read(cx);
        assert!(shell.rows[993].is_focused(w));
        assert!(shell.timeline.logical_scroll_top().item_ix <= 993);
    });
}

mod manifest;
use manifest::check_manifest;

#[test]
fn scripted_manifest() {
    for (state, tab) in [
        ("initial", None),
        ("servers", None),
        ("scrolled", None),
        ("general", Some(GENERAL)),
        ("board", Some(BOARD)),
        ("notes", Some(NOTES)),
        ("roadmap", Some(ROADMAP)),
        ("guide", Some(GUIDE)),
        ("reorder", Some(BOARD)),
        ("close", Some(BOARD)),
    ] {
        let (mut view, shell) = shell();
        if let Some(tab) = tab {
            view.update(|w, cx| {
                shell.update(cx, |shell, cx| {
                    if tab == GENERAL {
                        shell.navigate(GENERAL, w, cx)
                    } else {
                        shell.command(Command::SelectTab(tab), w, cx)
                    }
                })
            });
            view.run_until_parked();
        }
        match state {
            "servers" => view.update(|_, cx| {
                shell.update(cx, |s, cx| {
                    s.server_list = true;
                    cx.notify()
                })
            }),
            "scrolled" => {
                view.update(|w, cx| w.focus(&shell.read(cx).rows[996].clone(), cx));
                view.shell_keys("up up up");
                assert_focus(&mut view, "row.993");
            }
            "reorder" => view.shell_keys("alt-shift-left"),
            "close" => view.shell_keys("alt-shift-left ctrl-w"),
            _ => {}
        }
        view.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        check_manifest(&mut view, state, &shell);
    }
}

#[test]
fn scoped_shortcuts_and_reopen() {
    let (mut view, shell) = shell();
    view.shell_keys("alt-shift-right");
    assert_focus(&mut view, "composer");
    view.update(|w, cx| {
        assert_eq!(
            shell.read(cx).workspace.current().tabs(),
            [DESIGN, BOARD, THEO, NOTES]
        );
        w.focus(&shell.read(cx).closes[&BOARD].clone(), cx);
    });
    view.shell_keys("alt-shift-right");
    assert_focus(&mut view, "tab.1");
    view.update(|w, cx| {
        shell.update(cx, |shell, cx| {
            assert_eq!(
                shell.workspace.current().tabs(),
                [DESIGN, THEO, BOARD, NOTES]
            );
            shell.resize(633., w, cx);
            shell.command(Command::Close(ROADMAP), w, cx);
            shell.command(Command::Close(GUIDE), w, cx);
            assert_eq!(shell.workspace.split(1376.), None);
            shell.visit(ROADMAP, false, false, true, w, cx);
            assert_eq!(shell.workspace.split(1376.), Some(633.));
        })
    });
    view.run_until_parked();
    assert_focus(&mut view, "paper");
}

#[test]
fn feature_and_directory_destinations() {
    for activation in ["enter", "space"] {
        for (name, tab, destination) in [
            ("Chat & Calls", DESIGN, "composer"),
            ("design-review", DESIGN, "composer"),
            ("general", GENERAL, "composer"),
            ("Board", BOARD, "preview.1"),
            ("Notes", NOTES, "preview.3"),
            ("Drive", ROADMAP, "paper"),
            ("Meetings", MEETINGS, "preview.11"),
            ("GitHub", GITHUB, "preview.11"),
            ("Calendar", CALENDAR, "preview.11"),
        ] {
            let (mut view, shell) = shell();
            view.update(|w, cx| {
                shell.update(cx, |shell, cx| {
                    w.focus(&shell.divider, cx);
                })
            });
            view.run_until_parked();
            for _ in 0..56 {
                view.shell_keys("tab");
                let t = tree(&mut view);
                if t["nodes"][t["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"] == name {
                    break;
                }
            }
            assert_focus(&mut view, name);
            view.shell_keys(activation);
            view.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse_with_os(
                    activation,
                    view.read(|cx| cx.platform_info().os),
                )
                .unwrap(),
            });
            assert_focus(&mut view, destination);
            view.update(|_, cx| {
                assert_eq!(
                    shell.read(cx).routes[&shell.read(cx).workspace.current().active()],
                    tab
                )
            });
        }
    }
}

fn check_table(table: &serde_json::Value, nodes: &serde_json::Map<String, serde_json::Value>) {
    assert_eq!(table["aria"]["row_count"], 4);
    assert_eq!(table["aria"]["column_count"], 3);
    let rows = table["children"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (i, id) in rows.iter().enumerate() {
        let row = &nodes[id.as_str().unwrap()];
        assert_eq!(row["aria"]["role"], "Row");
        assert_eq!(row["aria"]["row_index"], i);
        let cells = row["children"].as_array().unwrap();
        assert_eq!(cells.len(), 3);
        for (j, id) in cells.iter().enumerate() {
            let cell = &nodes[id.as_str().unwrap()]["aria"];
            assert_eq!(cell["role"], if i == 0 { "ColumnHeader" } else { "Cell" });
            assert_eq!(cell["column_index"], j);
            assert_eq!(cell["row_index"], i);
        }
    }
}
#[test]
fn document_structure_and_timeline() {
    let (mut view, _) = shell();
    let tree = tree(&mut view);
    let nodes = tree["nodes"].as_object().unwrap();
    let role = |r: &str| {
        nodes
            .values()
            .filter(|n| n["aria"]["role"] == r)
            .cloned()
            .collect::<Vec<_>>()
    };
    let tables = role("Table");
    assert_eq!(tables.len(), 1);
    let table = &tables[0];
    check_table(table, nodes);
    let headings = role("Heading");
    assert_eq!(headings.len(), 4);
    for heading in headings {
        let a = &heading["aria"];
        assert_eq!(
            a["level"],
            if a["label"] == "Q3 roadmap" || a["label"] == "design-review" {
                1
            } else {
                2
            }
        );
    }
    let lists = role("List");
    assert_eq!(lists.len(), 1);
    let children = lists[0]["children"].as_array().unwrap();
    assert_eq!(children.len(), 4);
    for (i, child) in children.iter().enumerate() {
        let a = &nodes[child.as_str().unwrap()]["aria"];
        assert_eq!(a["role"], "ListItem");
        assert_eq!(a["position_in_set"], 997 + i);
        assert_eq!(a["size_of_set"], 1000);
    }
}

#[test]
fn caret_and_selection_offsets() {
    let (mut view, shell) = shell();
    let input = view.update(|w, cx| {
        let input = shell.read(cx).input.clone();
        input.update(cx, |field, cx| {
            field.replace_text_in_range(None, "Map", w, cx)
        });
        input
    });
    for (key, range, reversed) in [
        ("home", 0..0, false),
        ("right", 1..1, false),
        ("shift-right", 1..2, false),
        ("right", 2..2, false),
        ("shift-left", 1..2, true),
        ("shift-right", 2..2, false),
        ("shift-right", 2..3, false),
        ("left", 2..2, false),
    ] {
        view.shell_keys(key);
        let snapshot = tree(&mut view);
        let nodes = &snapshot["nodes"];
        let composer = &nodes[snapshot["gpui_focus"].as_str().unwrap()];
        let run = &nodes[composer["children"][0].as_str().unwrap()]["aria"];
        assert_eq!(run["role"], "TextRun");
        assert_eq!(run["value"], "Map");
        let (anchor, focus) = if reversed {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        assert_eq!(
            composer["aria"]["role_description"],
            format!("{anchor}:{focus}"),
            "{key}"
        );
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let selection = field.selected_text_range(false, w, cx).unwrap();
                assert_eq!(selection.range, range, "{key}");
                if !range.is_empty() {
                    assert_eq!(selection.reversed, reversed, "{key}");
                }
            })
        });
    }
}

fn live_label(snapshot: &serde_json::Value) -> &str {
    let nodes = snapshot["nodes"].as_object().unwrap();
    let live: Vec<_> = nodes
        .values()
        .filter(|node| node["aria"]["role_description"] == "Polite")
        .collect();
    assert_eq!(live.len(), 1);
    let label = live[0]["aria"]["label"].as_str().unwrap();
    assert_eq!(live[0]["aria"]["value"].as_str().unwrap_or_default(), label);
    label
}
#[test]
fn reader_live_events() {
    let (mut view, shell) = shell();
    let mut changes = vec![];
    let mut previous = String::new();
    for (key, count) in [
        ("", 1000),
        ("f8", 1001),
        ("f8", 1001),
        ("f9", 1002),
        ("f9", 1002),
    ] {
        if !key.is_empty() {
            view.shell_keys(key);
        }
        assert_focus(&mut view, "composer");
        let snapshot = tree(&mut view);
        let label = live_label(&snapshot);
        if previous != label {
            changes.push(label.to_owned());
            previous = label.to_owned();
        }
        view.update(|_, cx| {
            let shell = shell.read(cx);
            assert_eq!(shell.timeline.item_count(), count);
            assert_eq!(shell.messages.len(), count);
        });
    }
    assert_eq!(changes, ["Mira Solen, Looks good!"]);
    view.update(|w, cx| {
        let shell = shell.read(cx);
        shell.timeline.scroll_to_reveal_item(0);
        w.focus(&shell.rows[0].clone(), cx);
        w.refresh();
    });
    view.run_until_parked();
    assert_focus(&mut view, "row.1001");
    let snapshot = tree(&mut view);
    let row = &snapshot["nodes"][snapshot["gpui_focus"].as_str().unwrap()]["aria"];
    assert_eq!(row["position_in_set"], 1);
    assert_eq!(
        row["label"],
        "Theo Park, June 2 · 23:30. Earlier trail notes."
    );
}
mod ember;
