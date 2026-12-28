use super::*;
use serde_json::Value;
use std::collections::BTreeMap;

const MANIFEST: &str = include_str!("../../fixtures/controls.txt");
fn expand(group: &str, lines: &mut Vec<String>) {
    let (group, row) = group.split_once('.').unwrap_or((group, ""));
    let heading = format!("\n[{group}]\n");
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
fn visit<'a>(nodes: &'a serde_json::Value, id: &str, order: &mut Vec<&'a str>) {
    let node = &nodes[id];
    if let Some(id) = node["aria"]["tooltip"].as_str() {
        order.push(id);
    }
    for child in node["children"].as_array().into_iter().flatten() {
        visit(nodes, child.as_str().unwrap(), order);
    }
}
pub(crate) fn controls(tree: &Value) -> BTreeMap<&str, &Value> {
    let mut actual = BTreeMap::new();
    for node in tree["nodes"].as_object().unwrap().values() {
        let a = &node["aria"];
        if let Some(id) = a["tooltip"].as_str() {
            assert!(actual.insert(id, a).is_none(), "duplicate {id}");
        } else {
            assert!(
                a["on_action"].is_null()
                    && !matches!(
                        a["role"].as_str(),
                        Some(
                            "Button"
                                | "Tab"
                                | "CheckBox"
                                | "Splitter"
                                | "TextInput"
                                | "MultilineTextInput"
                                | "PasswordInput"
                                | "ListItem"
                                | "EditableComboBox"
                                | "Dialog"
                                | "Menu"
                                | "ListBox"
                                | "ListBoxOption"
                                | "MenuItem"
                                | "MenuItemRadio"
                                | "MenuItemCheckBox"
                        )
                    ),
                "unidentified control {a}"
            );
        }
    }
    actual
}
fn check_actions(a: &Value, actions: &str, state: &str, id: &str) {
    let mut allowed = vec![];
    if actions.contains('F') || actions.contains('A') {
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
}
fn expected_state<'a>(description: &'a str, parts: &[&str]) -> &'a str {
    if let Some((key, target)) = description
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
    }
}
fn actual_state(a: &Value, role: &str) -> String {
    let mut states = vec![];
    match a["role_description"].as_str() {
        Some("disabled") => states.push("disabled"),
        Some("hidden") => states.push("hidden"),
        Some("modal") => states.push("modal"),
        Some("Polite") => states.push("polite"),
        _ => {}
    }
    if role == "Heading" {
        states.push(match a["level"].as_u64() {
            Some(1) => "level1",
            Some(2) => "level2",
            other => panic!("unexpected heading level {other:?}"),
        });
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
    if states.is_empty() {
        "-".to_string()
    } else {
        states.join("-")
    }
}
fn check_control(actual: &mut BTreeMap<&str, &Value>, line: &str, parts: &[&str], state: &str) {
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
    if matches!(id, "Mira Solen" | "Theo Park" | "Nina Vale" | "Liv Chen") {
        assert!(a["description"].is_null(), "{state} {id} repeats presence");
    }
    if let Some(description) = fields.get(5) {
        assert_eq!(a["description"], *description, "{state} {id}");
    }
    check_actions(a, actions, state, id);
    let expected_state = expected_state(description, parts);
    let actual_state = actual_state(a, role);
    assert_eq!(actual_state, expected_state, "{state} {id}");
    // The pane divider is an adjustable splitter. A plain separator has no value.
    if role == "Splitter" && actions.contains('V') {
        let value = a["numeric_value"].as_f64().unwrap();
        let (min, expected) = if state == "servers" {
            (31., 58.)
        } else {
            (30., 59.)
        };
        assert_eq!(value, expected);
        assert_eq!(a["min_numeric_value"], min);
        assert_eq!(a["max_numeric_value"], 100. - min);
        assert!(
            a["min_numeric_value"].as_f64().unwrap() <= value
                && value <= a["max_numeric_value"].as_f64().unwrap()
        );
    }
}

/// Checks a live Design group against a GPUI tree. These controls exist only
/// with a scripted connection, so no workspace state lists them.
pub(crate) fn check_live(tree: &Value, group: &str) {
    let mut expected = vec![];
    expand(group, &mut expected);
    let mut actual = controls(tree);
    for line in &expected {
        check_control(&mut actual, line, &[], group);
    }
}

fn background(state: &str) -> (Vec<&'static str>, Vec<String>) {
    let spec = MANIFEST
        .lines()
        .find_map(|line| line.strip_prefix(&format!("@{state} ")))
        .unwrap();
    let parts: Vec<_> = spec.split_whitespace().collect();
    let mut expected = Vec::new();
    for group in &parts[4..] {
        expand(group, &mut expected);
    }
    (parts, expected)
}
fn check_tree(view: &mut VisualTestContext, state: &str, parts: &[&str], expected: &[String]) {
    let tree = tree(view);
    check_tab_groups(&tree["nodes"]);
    let mut order = Vec::new();
    visit(&tree["nodes"], tree["root"].as_str().unwrap(), &mut order);
    let expected_order: Vec<_> = expected
        .iter()
        .map(|line| line.split('|').next().unwrap())
        .collect();
    assert_eq!(order, expected_order, "{state} control order");
    let mut actual = controls(&tree);
    for line in expected {
        check_control(&mut actual, line, parts, state);
    }
    assert!(actual.is_empty(), "{state} extra {:?}", actual.keys());
}
pub(super) fn check_manifest(view: &mut VisualTestContext, state: &str, shell: &Entity<Shell>) {
    let (parts, expected) = background(state);
    check_tree(view, state, &parts, &expected);
    // Follow the manifest, including entries whose Focus action might
    // erroneously be missing or whose GPUI tab stop might be disabled.
    view.update(|w, cx| w.focus(&shell.read(cx).divider.clone(), cx));
    view.run_until_parked();
    let mut stops = 0;
    for line in &expected {
        let mut fields = line.split('|');
        let id = fields.next().unwrap();
        if fields.nth(1).unwrap().contains('F') {
            view.shell_keys("tab");
            assert_focus(view, id);
            stops += 1;
        }
    }
    eprintln!("{state}: {} controls, {stops} tab stops", expected.len());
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
                | "Drive" => "Features",
                "tab.4" | "tab.5" => "Right pane tabs",
                "tab.0" | "tab.1" | "tab.2" | "tab.3" => "Left pane tabs",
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

fn check_subtree(v: &mut VisualTestContext, expected: &[String]) {
    let tree = tree(v);
    let nodes = &tree["nodes"];
    let ids: Vec<_> = expected
        .iter()
        .map(|line| line.split('|').next().unwrap())
        .collect();
    let (root, _) = nodes
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, n)| n["aria"]["tooltip"] == ids[0])
        .unwrap();
    let mut actual = Vec::new();
    visit(nodes, root, &mut actual);
    assert_eq!(actual, ids, "{} descendants", ids[0]);
}
fn check_popup(v: &mut VisualTestContext, state: &str) -> Vec<String> {
    let spec = MANIFEST
        .lines()
        .find_map(|line| line.strip_prefix(&format!("!{state} ")))
        .unwrap();
    let fields: Vec<_> = spec.split_whitespace().collect();
    let [base, opener, trap] = fields[..] else {
        panic!("invalid popup {state}")
    };
    let (parts, mut expected) = background(base);
    if opener != "-" {
        let prefix = format!("{}|Button|FC|", opener.replace('_', " "));
        let line = expected
            .iter_mut()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        assert!(line.contains("|collapsed"));
        *line = line.replace("|collapsed", "|expanded");
    }
    if trap != "-" {
        let mut hidden = vec![];
        expand("inert", &mut hidden);
        hidden.append(&mut expected);
        expected = hidden;
    }
    let start = expected.len();
    expand(state, &mut expected);
    check_tree(v, state, &parts, &expected);
    check_subtree(v, &expected[start..]);
    if trap != "-" {
        check_subtree(v, &expected[..start]);
        check_subtree(v, &expected[start + 2..]);
        for key in ["tab", "shift-tab", "f6", "ctrl-tab"] {
            v.shell_keys(key);
            assert_focus(v, trap);
        }
        check_tree(v, state, &parts, &expected);
    }
    eprintln!(
        "{state}: {} controls, {} popup nodes, trapped focus {trap}",
        expected.len(),
        expected.len() - start
    );
    expected.split_off(start)
}
#[test]
fn popovers_and_modal_commands() {
    for (menu, state) in [
        (Menu::Servers, "switcher"),
        (Menu::Account, "accountMenu"),
        (Menu::Compose(DESIGN), "composeMenu"),
        (Menu::Tabs(CHAT), "leftTabs"),
        (Menu::Tabs(DRIVE), "rightTabs"),
    ] {
        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                if let Menu::Tabs(p) = menu {
                    s.workspace.focus(p)
                }
                s.open_menu(menu, Some(false), w, cx)
            })
        });
        v.run_until_parked();
        let items = check_popup(&mut v, state);
        for item in items.iter().skip(1) {
            assert_focus(&mut v, item.split('|').next().unwrap());
            v.shell_keys("down");
        }
        assert_focus(&mut v, "menu.0");
        v.shell_keys("escape");
    }
    for (keys, state) in [
        ("ctrl-k", "palette"),
        ("ctrl-t", "newTab"),
        ("ctrl-k t a b", "tabCommands"),
        ("ctrl-k s e a r c h", "searchCommand"),
    ] {
        let (mut v, _shell) = shell();
        v.shell_keys(keys);
        assert_focus(&mut v, "query");
        check_popup(&mut v, state);
        v.shell_keys("escape");
    }
}
