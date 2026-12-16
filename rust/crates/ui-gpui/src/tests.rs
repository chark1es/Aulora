use super::*;
use core::prelude::v1::test;
use gpui_renderer_wgpu::{CosmicTextSystem, WgpuHeadlessRenderer};
use std::sync::Arc;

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
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.simulate_mouse_move(point(px(573.), px(513.)), cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }
    cx.capture_screenshot(window.into())
        .unwrap()
        .save("../../target/m0a-offscreen.png")
        .unwrap();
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
            view.simulate_keystrokes(key);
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
    view.simulate_keystrokes("alt-shift-left");
    view.update(|_, cx| assert_eq!(shell.read(cx).workspace.current().tabs()[0], BOARD));
    view.simulate_mouse_down(at(335.), MouseButton::Left, Modifiers::default());
    for x in [340., 370., 420., 510., 620.] {
        view.simulate_mouse_move(at(x), MouseButton::Left, Modifiers::default());
    }
    view.simulate_mouse_up(at(620.), MouseButton::Left, Modifiers::default());
    view.update(|_, cx| assert_eq!(shell.read(cx).workspace.current().tabs()[1], BOARD));
    assert_focus(&mut view, "tab.1");
    // The left edge of Design is boundary 0.
    view.simulate_mouse_down(at(490.), MouseButton::Left, Modifiers::default());
    for x in [470., 410., 345.] {
        view.simulate_mouse_move(at(x), MouseButton::Left, Modifiers::default());
    }
    view.simulate_mouse_up(at(345.), MouseButton::Left, Modifiers::default());
    view.update(|_, cx| {
        assert_eq!(
            shell.read(cx).workspace.current().tabs(),
            [BOARD, DESIGN, GENERAL, NOTES]
        )
    });
    assert_focus(&mut view, "tab.1");
    view.simulate_click(at(620.), Modifiers::default());
    assert_eq!(active(&mut view), GENERAL);
    view.simulate_keystrokes("ctrl-w");
    assert_eq!(active(&mut view), NOTES);
    assert_focus(&mut view, "tab.3");
}

#[cfg(debug_assertions)]
#[test]
fn inactive_close_overlays_label_without_reflow() {
    let (mut view, shell) = shell();
    let tab = view.debug_bounds("tab.1").unwrap();
    let close = view.debug_bounds("close.1").unwrap();
    assert_eq!(close.size, size(px(24.), px(24.)));
    assert!(close.center().x < tab.right());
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
    view.simulate_keystrokes("up up up");
    view.update(|w, cx| {
        let shell = shell.read(cx);
        assert!(shell.rows[993].is_focused(w));
        assert!(shell.timeline.logical_scroll_top().item_ix <= 993);
    });
}

const MANIFEST: &str = include_str!("../fixtures/controls.txt");
fn expand(group: &str, lines: &mut Vec<String>) {
    let (group, row) = group.split_once('.').unwrap_or((group, ""));
    let heading = format!("[{group}]");
    let body = MANIFEST.split_once(&heading).unwrap().1;
    for line in body.trim().lines().take_while(|l| !l.starts_with('[')) {
        if let Some(names) = line.strip_prefix('+') {
            for name in names.split_whitespace() {
                expand(name, lines);
            }
        } else {
            lines.push(if row.is_empty() {
                line.to_owned()
            } else {
                line.replace('%', row)
            });
        }
    }
}
fn check_manifest(view: &mut VisualTestContext, state: &str, shell: &Entity<Shell>) {
    let spec = MANIFEST
        .lines()
        .find_map(|line| line.strip_prefix(&format!("@{state} ")))
        .unwrap();
    let parts: Vec<_> = spec.split_whitespace().collect();
    let mut expected = Vec::new();
    for group in &parts[4..] {
        expand(group, &mut expected);
    }
    let tree = tree(view);
    fn visit<'a>(nodes: &'a serde_json::Value, id: &str, order: &mut Vec<&'a str>) {
        let node = &nodes[id];
        if let Some(id) = node["aria"]["tooltip"].as_str() {
            order.push(id);
        }
        for child in node["children"].as_array().into_iter().flatten() {
            visit(nodes, child.as_str().unwrap(), order);
        }
    }
    check_tab_groups(&tree["nodes"]);
    let mut order = Vec::new();
    visit(&tree["nodes"], tree["root"].as_str().unwrap(), &mut order);
    let expected_order: Vec<_> = expected
        .iter()
        .map(|line| line.split('|').next().unwrap())
        .collect();
    assert_eq!(order, expected_order, "{state} control order");
    let mut actual = std::collections::BTreeMap::new();
    for node in tree["nodes"].as_object().unwrap().values() {
        let a = &node["aria"];
        if let Some(id) = a["tooltip"].as_str() {
            assert!(actual.insert(id, a).is_none(), "duplicate {id}");
        } else {
            assert!(
                a["on_action"].is_null()
                    && !matches!(
                        a["role"].as_str(),
                        Some("Button" | "Tab" | "CheckBox" | "Splitter" | "TextInput" | "ListItem")
                    ),
                "unidentified control {a}"
            );
        }
    }
    for line in &expected {
        let fields: Vec<_> = line.split('|').collect();
        let [id, role, actions, description] = fields[0..4] else {
            unreachable!()
        };
        let Some(a) = actual.remove(id) else {
            panic!("{state} missing {id}")
        };
        assert_eq!(
            a["label"],
            fields.get(4).copied().unwrap_or(id),
            "{state} {id}"
        );
        assert_eq!(a["role"], role, "{state} {id}");
        let mut allowed = vec![];
        if actions.contains('F') {
            allowed.push("Focus");
        }
        if actions.contains('C') {
            allowed.push("Click");
        }
        if actions.contains('S') {
            allowed.push("SetTextSelection");
        }
        if actions.contains('V') {
            allowed.extend(["SetValue", "Increment", "Decrement"]);
        }
        let mut observed: Vec<_> = a["on_action"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| a.as_str().unwrap())
            .collect();
        allowed.sort();
        observed.sort();
        assert_eq!(observed, allowed, "{state} {id}");
        let expected_state = if let Some((key, target)) = description
            .split_once('.')
            .filter(|(k, _)| k.starts_with('$'))
        {
            let selected = match key {
                "$section" => parts[0],
                "$active" => parts[1],
                "$chat" => parts[2],
                "$drive" => parts[3],
                _ => unreachable!(),
            };
            if selected == target {
                "selected"
            } else {
                "unselected"
            }
        } else {
            description
        };
        let mut states = vec![];
        match a["role_description"].as_str() {
            Some("disabled") => states.push("disabled"),
            Some("disabled-popup") => states.push("disabled-popup"),
            Some("Polite") => states.push("polite"),
            _ => {}
        }
        if role == "Heading" {
            assert_eq!(a["level"], 1);
            states.push("level1");
        }
        if let Some(v) = a["selected"].as_bool() {
            states.push(if v { "selected" } else { "unselected" });
        }
        if let Some(v) = a["toggled"].as_str() {
            states.push(match v {
                "True" => "on",
                "False" => "off",
                _ => "mixed",
            });
        }
        if let Some(v) = a["expanded"].as_bool() {
            states.push(if v { "expanded" } else { "collapsed" });
        }
        if let Some(v) = a["value"].as_str() {
            states.push(if v.is_empty() { "empty" } else { v });
        }
        if let Some(v @ ("online" | "idle" | "offline")) = a["description"].as_str() {
            states.push(v);
        }
        let actual_state = if states.is_empty() {
            "-".to_string()
        } else {
            states.join("-")
        };
        assert_eq!(actual_state, expected_state, "{state} {id}");
        if role == "Splitter" {
            let value = a["numeric_value"].as_f64().unwrap();
            assert!((value - 58400. / 1144.).abs() < 0.001);
            assert!(
                a["min_numeric_value"].as_f64().unwrap() <= value
                    && value <= a["max_numeric_value"].as_f64().unwrap()
            );
        }
    }
    assert!(actual.is_empty(), "{state} extra {:?}", actual.keys());
    // Follow the manifest, including entries whose Focus action might
    // erroneously be missing or whose GPUI tab stop might be disabled.
    view.update(|w, cx| w.focus(&shell.read(cx).divider.clone(), cx));
    view.run_until_parked();
    let mut stops = 0;
    for line in &expected {
        let mut fields = line.split('|');
        let id = fields.next().unwrap();
        if fields.nth(1).unwrap().contains('F') {
            view.simulate_keystrokes("tab");
            assert_focus(view, id);
            stops += 1;
        }
    }
    eprintln!("{state}: {} controls, {stops} tab stops", expected.len());
}
#[test]
fn scripted_manifest() {
    for (state, tab) in [
        ("initial", None),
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
                    shell.command(Command::SelectTab(tab), w, cx)
                })
            });
            view.run_until_parked();
        }
        match state {
            "scrolled" => {
                view.update(|w, cx| w.focus(&shell.read(cx).rows[996].clone(), cx));
                view.simulate_keystrokes("up up up");
                assert_focus(&mut view, "row.993");
            }
            "reorder" => view.simulate_keystrokes("alt-shift-left"),
            "close" => view.simulate_keystrokes("alt-shift-left ctrl-w"),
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
    view.simulate_keystrokes("alt-shift-right");
    assert_focus(&mut view, "composer");
    view.update(|w, cx| {
        assert_eq!(
            shell.read(cx).workspace.current().tabs(),
            [DESIGN, BOARD, GENERAL, NOTES]
        );
        w.focus(&shell.read(cx).closes[&BOARD].clone(), cx);
    });
    view.simulate_keystrokes("alt-shift-right");
    assert_focus(&mut view, "tab.1");
    view.update(|w, cx| {
        shell.update(cx, |shell, cx| {
            assert_eq!(
                shell.workspace.current().tabs(),
                [DESIGN, GENERAL, BOARD, NOTES]
            );
            shell.resize(633., w, cx);
            shell.command(Command::Close(ROADMAP), w, cx);
            shell.command(Command::Close(GUIDE), w, cx);
            assert_eq!(shell.workspace.split(1144.), None);
            shell.command(Command::Activate(ROADMAP), w, cx);
            assert_eq!(shell.workspace.split(1144.), Some(633.));
        })
    });
    view.run_until_parked();
    assert_focus(&mut view, "paper");
}

#[test]
fn sidebar_destinations() {
    for activation in ["enter", "space"] {
        for (name, tab, destination) in [
            ("Chat & Calls", DESIGN, "composer"),
            ("design-review", DESIGN, "composer"),
            ("general", GENERAL, "composer"),
            ("Board", BOARD, "preview.1"),
            ("Notes", NOTES, "preview.3"),
            ("Drive", ROADMAP, "paper"),
            ("Launch board", BOARD, "preview.1"),
            ("Field trip", NOTES, "preview.3"),
            ("Q3 roadmap", ROADMAP, "paper"),
            ("Field guide.pdf", GUIDE, "preview.5"),
        ] {
            let (mut view, shell) = shell();
            view.update(|w, cx| {
                shell.update(cx, |shell, cx| {
                    if matches!(
                        name,
                        "Launch board" | "Field trip" | "Q3 roadmap" | "Field guide.pdf"
                    ) {
                        shell.command(Command::SelectTab(tab), w, cx);
                    }
                    w.focus(&shell.divider, cx);
                })
            });
            view.run_until_parked();
            for _ in 0..40 {
                view.simulate_keystrokes("tab");
                let t = tree(&mut view);
                if t["nodes"][t["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"] == name {
                    break;
                }
            }
            assert_focus(&mut view, name);
            view.simulate_keystrokes(activation);
            view.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse_with_os(
                    activation,
                    view.read(|cx| cx.platform_info().os),
                )
                .unwrap(),
            });
            assert_focus(&mut view, destination);
            view.update(|_, cx| assert_eq!(shell.read(cx).workspace.current().active(), tab));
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
        view.simulate_keystrokes(key);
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

fn check_tab_groups(nodes: &serde_json::Value) {
    let nodes = nodes.as_object().unwrap();
    let mut grouped = 0;
    for parent in nodes
        .values()
        .filter(|node| node["aria"]["role"] == "TabList")
    {
        let label = parent["aria"]["label"].as_str().unwrap();
        let tabs: Vec<_> = parent["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| &nodes[id.as_str().unwrap()]["aria"])
            .filter(|a| a["role"] == "Tab")
            .collect();
        assert!(!tabs.is_empty(), "{label}");
        assert_eq!(
            tabs.iter().filter(|tab| tab["selected"] == true).count(),
            1,
            "{label}"
        );
        for (i, tab) in tabs.iter().enumerate() {
            let expected = match tab["tooltip"].as_str().unwrap() {
                "RS" | "NB" | "FW" | "OT" => "Servers",
                "Chat & Calls" | "Meetings" | "Board" | "Notes" | "GitHub" | "Calendar"
                | "Drive" => "Sections",
                "Launch board" => "Board",
                "Field trip" => "Notes",
                "Q3 roadmap" | "Field guide.pdf" => "Drive",
                "tab.4" | "tab.5" => "Drive tabs",
                "tab.0" | "tab.1" | "tab.2" | "tab.3" => "Chat tabs",
                _ => "Channels",
            };
            assert_eq!(label, expected);
            assert_eq!(tab["position_in_set"], i + 1);
            assert_eq!(tab["size_of_set"], tabs.len());
            grouped += 1;
        }
    }
    assert_eq!(
        grouped,
        nodes
            .values()
            .filter(|node| node["aria"]["role"] == "Tab")
            .count()
    );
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
            view.simulate_keystrokes(key);
        }
        assert_focus(&mut view, "composer");
        let snapshot = tree(&mut view);
        let nodes = snapshot["nodes"].as_object().unwrap();
        let live: Vec<_> = nodes
            .values()
            .filter(|node| node["aria"]["role_description"] == "Polite")
            .collect();
        assert_eq!(live.len(), 1);
        let label = live[0]["aria"]["label"].as_str().unwrap();
        assert_eq!(live[0]["aria"]["value"].as_str().unwrap_or_default(), label);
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
