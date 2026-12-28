use super::*;
use core::prelude::v1::test;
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
    assert_eq!(children.len(), 5);
    for (i, child) in children.iter().enumerate() {
        let a = &nodes[child.as_str().unwrap()]["aria"];
        assert_eq!(a["role"], "ListItem");
        assert_eq!(a["position_in_set"], 996 + i);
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

pub(crate) fn live_label<'a>(snapshot: &'a serde_json::Value, id: Option<&str>) -> &'a str {
    let nodes = snapshot["nodes"].as_object().unwrap();
    let live: Vec<_> = nodes
        .values()
        .filter(|node| {
            node["aria"]["role_description"] == "Polite" && node["aria"]["tooltip"].as_str() == id
        })
        .collect();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0]["aria"]["role"], "Status");
    assert!(live[0]["aria"]["on_action"].is_null());
    let label = live[0]["aria"]["label"].as_str().unwrap();
    assert_eq!(live[0]["aria"]["value"].as_str().unwrap_or_default(), label);
    label
}
#[test]
fn reader_live_events() {
    let (mut view, shell) = shell();
    // Only the diagnosis has these keys.
    view.shell_keys("f8 f9");
    view.update(|_, cx| {
        shell.update(cx, |s, _| {
            assert_eq!(s.messages.len(), 1000);
            s.reader = true;
        })
    });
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
        let label = live_label(&snapshot, Some("incoming"));
        if previous != label {
            changes.push(label.to_owned());
            previous = label.to_owned();
        }
        view.update(|_, cx| {
            let shell = shell.read(cx);
            assert_eq!(shell.views.timelines[&DESIGN].list.item_count(), count);
            assert_eq!(shell.messages.len(), count);
        });
    }
    assert_eq!(changes, ["Mira Solen, Looks good!"]);
    view.update(|w, cx| {
        let shell = shell.read(cx);
        shell.views.timelines[&DESIGN].list.scroll_to_reveal_item(0);
        w.focus(&shell.views.timelines[&DESIGN].rows[0].focus.clone(), cx);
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

fn advance(view: &mut VisualTestContext, seconds: u64) {
    view.executor()
        .advance_clock(std::time::Duration::from_secs(seconds));
    view.run_until_parked();
}

#[test]
fn repeated_announcements_clear_for_one_frame_and_expire_independently() {
    let (mut view, shell) = shell();
    let message = "Microphone muted";
    let announce = |view: &mut VisualTestContext| {
        view.update(|_, cx| shell.update(cx, |s, cx| s.announce(message, cx)));
        view.run_until_parked();
    };
    assert_eq!(live_label(&tree(&mut view), None), "");
    announce(&mut view);
    assert_eq!(live_label(&tree(&mut view), None), message);
    advance(&mut view, 1);
    announce(&mut view);
    assert_eq!(live_label(&tree(&mut view), None), "");
    view.update(|w, cx| w.simulate_next_frame(cx));
    view.run_until_parked();
    assert_eq!(live_label(&tree(&mut view), None), message);
    advance(&mut view, 2);
    assert_eq!(live_label(&tree(&mut view), None), message);
    advance(&mut view, 1);
    assert_eq!(live_label(&tree(&mut view), None), "");
}

#[test]
fn document_find_keeps_the_call_toast_until_its_own_deadline() {
    let (mut view, shell) = shell();
    let toast = |v: &mut VisualTestContext| v.update(|_, cx| shell.read(cx).feedback.toast);
    view.shell_keys("f6 shift-tab end left ctrl-shift-m");
    assert_eq!(live_label(&tree(&mut view), None), "Microphone muted");
    assert_eq!(toast(&mut view), Some("Microphone muted"));
    assert_focus(&mut view, "find-document");
    advance(&mut view, 1);
    press(&mut view, "space");
    assert_eq!(live_label(&tree(&mut view), None), "Microphone muted");
    assert_eq!(toast(&mut view), Some("Microphone muted"));
    advance(&mut view, 2);
    assert_eq!(toast(&mut view), None);
    assert_eq!(live_label(&tree(&mut view), None), "");
}
