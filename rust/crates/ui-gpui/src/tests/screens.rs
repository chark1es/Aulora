//! What a screen reader and the keyboard get on every screen, also those that
//! the control manifest doesn't list one by one.
use super::manifest::controls;
use super::*;
use core::prelude::v1::test;

fn open(v: &mut VisualTestContext, s: &Entity<Shell>, route: &str) {
    let route = features::resolve(&route.parse().unwrap()).unwrap();
    v.update(|w, cx| s.update(cx, |s, cx| s.visit(route, false, false, false, w, cx)));
    v.run_until_parked();
}

const SCREENS: [&str; 10] = [
    "chat",
    "chat/channel/general",
    "meetings",
    "board",
    "notes",
    "github",
    "calendar",
    "drive/file/field-guide",
    "settings",
    "diagnostics",
];

#[test]
fn every_control_on_every_screen_has_an_id_a_role_and_a_name() {
    let (mut v, s) = shell();
    for screen in SCREENS {
        open(&mut v, &s, screen);
        let page = tree(&mut v);
        // Fails for a control without an ID, or with one used twice.
        let all = controls(&page);
        // The window's own come to about thirty.
        assert!(all.len() > 30, "{screen}: only {} controls", all.len());
        for (id, node) in all {
            let role = node["role"].as_str().unwrap_or_default();
            // Also what is disabled now. A status is empty until it has news.
            if node["on_action"].is_null() && role == "Status" {
                continue;
            }
            let name = node["label"].as_str().unwrap_or_default();
            assert!(!name.trim().is_empty(), "{screen}: {id} has no name");
            assert!(
                !matches!(role, "" | "GenericContainer" | "Unknown"),
                "{screen}: {id} has the role {role:?}"
            );
        }
    }
}

/// The controls to press that aren't in `reached`. The days of a calendar never
/// have the focus themselves. The grid has it and says which day is chosen.
fn unreachable(page: &serde_json::Value, reached: &[String]) -> Vec<String> {
    fn visit(nodes: &serde_json::Value, id: &str, reached: &[String], missed: &mut Vec<String>) {
        let node = &nodes[id];
        let aria = &node["aria"];
        let name = aria["tooltip"].as_str().unwrap_or_default();
        let found = reached.iter().any(|it| it == name);
        if found && aria["role"] == "Grid" {
            return;
        }
        let mut actions = aria["on_action"].as_array().into_iter().flatten();
        if !found && actions.any(|it| it == "Click") {
            missed.push(name.to_owned());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            visit(nodes, child.as_str().unwrap(), reached, missed);
        }
    }
    let mut missed = vec![];
    let root = page["root"].as_str().unwrap();
    visit(&page["nodes"], root, reached, &mut missed);
    missed
}

/// What the arrow keys come to from one place, and Tab from there.
fn with_arrows(v: &mut VisualTestContext, from: &FocusHandle) -> Vec<String> {
    let mut all = vec![];
    for arrow in ["right", "down", "left", "up"] {
        v.update(|w, cx| w.focus(from, cx));
        v.run_until_parked();
        let mut before = focused(v);
        for _ in 0..60 {
            press(v, arrow);
            let next = focused(v);
            if next == before || all.contains(&next) {
                break;
            }
            all.push(next.clone());
            let here = v.update(|w, cx| w.focused(cx)).unwrap();
            for _ in 0..6 {
                press(v, "tab");
                all.push(focused(v));
            }
            v.update(|w, cx| w.focus(&here, cx));
            v.run_until_parked();
            before = next;
        }
    }
    all
}

#[test]
fn tab_goes_once_round_every_screen_and_shift_tab_comes_back() {
    let (mut v, s) = shell();
    for screen in SCREENS {
        open(&mut v, &s, screen);
        let start = focused(&mut v);
        let mut order = vec![start.clone()];
        let mut handles = vec![v.update(|w, cx| w.focused(cx)).unwrap()];
        loop {
            press(&mut v, "tab");
            let next = focused(&mut v);
            if next == start {
                break;
            }
            assert!(!order.contains(&next), "{screen}: {next} comes twice");
            order.push(next);
            handles.push(v.update(|w, cx| w.focused(cx)).unwrap());
            assert!(order.len() < 200, "{screen}: no way round");
        }
        let page = tree(&mut v);
        for id in order.iter().rev() {
            press(&mut v, "shift-tab");
            assert_eq!(&focused(&mut v), id, "{screen}");
        }
        // Whatever Tab leaves out has to be next to a stop, by arrow key.
        let missed = unreachable(&page, &order);
        if !missed.is_empty() {
            let controls = controls(&page);
            for (id, handle) in order.clone().iter().zip(&handles) {
                // The arrows mean something else in these.
                let node = controls.get(id.as_str());
                let role = node.and_then(|it| it["role"].as_str()).unwrap_or_default();
                if !matches!(role, "TextInput" | "EditableComboBox" | "Splitter" | "Grid") {
                    order.extend(with_arrows(&mut v, handle));
                    // A menu can have opened.
                    press(&mut v, "escape");
                }
            }
            let missed = unreachable(&page, &order);
            assert!(missed.is_empty(), "{screen}: no key comes to {missed:?}");
        }
    }
}

#[test]
fn ids_stay_the_same_when_the_theme_changes() {
    let (mut v, s) = shell();
    for screen in SCREENS {
        open(&mut v, &s, screen);
        let ids = |v: &mut VisualTestContext| -> Vec<String> {
            let page = tree(v);
            controls(&page).into_keys().map(str::to_owned).collect()
        };
        let before = ids(&mut v);
        v.update(|_, cx| {
            s.update(cx, |s, cx| s.restore_theme(Theme::Light, cx));
        });
        v.run_until_parked();
        assert_eq!(ids(&mut v), before, "{screen}");
        v.update(|_, cx| s.update(cx, |s, cx| s.restore_theme(Theme::Dark, cx)));
        v.run_until_parked();
    }
}

/// Two views of one destination have IDs of their own. `controls` fails for an
/// ID that is on screen twice.
#[test]
fn a_screen_can_stand_beside_itself() {
    for screen in SCREENS {
        let (mut v, s) = shell();
        open(&mut v, &s, screen);
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let pane = s.workspace.focused();
                let route = s.views.routes[&s.workspace.current().active()];
                s.show_other(pane, w, cx);
                assert_eq!(s.views.routes[&s.workspace.current().active()], route);
                assert_ne!(s.workspace.focused(), pane, "{screen}");
            })
        });
        v.run_until_parked();
        controls(&tree(&mut v));
    }
}
