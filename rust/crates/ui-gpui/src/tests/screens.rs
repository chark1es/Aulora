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

/// The controls to press that Tab hasn't come to. In a group, such as a toolbar
/// or a list, it is enough to come to one, since the arrows go on from there.
fn unreachable(page: &serde_json::Value, order: &[String]) -> Vec<String> {
    const GROUPS: [&str; 10] = [
        "Toolbar",
        "Grid",
        "Table",
        "List",
        "ListBox",
        "ListItem",
        "TabList",
        "RadioGroup",
        "Feed",
        "Log",
    ];
    /// Returns whether the node or anything in it was reached.
    fn visit(
        nodes: &serde_json::Value,
        id: &str,
        order: &[String],
        missed: &mut Vec<String>,
    ) -> bool {
        let node = &nodes[id];
        let name = node["aria"]["tooltip"].as_str().unwrap_or_default();
        let mut reached = order.iter().any(|it| it == name);
        let before = missed.len();
        for child in node["children"].as_array().into_iter().flatten() {
            reached |= visit(nodes, child.as_str().unwrap(), order, missed);
        }
        let actions = node["aria"]["on_action"].as_array().into_iter().flatten();
        let role = node["aria"]["role"].as_str().unwrap_or_default();
        if reached && GROUPS.contains(&role) {
            missed.truncate(before);
        } else if !reached && actions.into_iter().any(|it| it == "Click") {
            missed.push(name.to_owned());
        }
        reached
    }
    let mut missed = vec![];
    let root = page["root"].as_str().unwrap();
    visit(&page["nodes"], root, order, &mut missed);
    missed
}

#[test]
fn tab_goes_once_round_every_screen_and_shift_tab_comes_back() {
    let (mut v, s) = shell();
    for screen in SCREENS {
        open(&mut v, &s, screen);
        let start = focused(&mut v);
        let mut order = vec![start.clone()];
        loop {
            press(&mut v, "tab");
            let next = focused(&mut v);
            if next == start {
                break;
            }
            assert!(!order.contains(&next), "{screen}: {next} comes twice");
            order.push(next);
            assert!(order.len() < 200, "{screen}: no way round");
        }
        let missed = unreachable(&tree(&mut v), &order);
        assert!(missed.is_empty(), "{screen}: Tab never comes to {missed:?}");
        for id in order.iter().skip(1).rev().take(5) {
            press(&mut v, "shift-tab");
            assert_eq!(&focused(&mut v), id, "{screen}");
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
