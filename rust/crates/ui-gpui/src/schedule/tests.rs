use super::*;
use crate::tests::{focused, press, type_text};
use core::prelude::v1::test;

fn open(route: Tab) -> (VisualTestContext, Entity<Shell>, Tab) {
    let (mut v, shell) = crate::tests::shell();
    let tab = show(&mut v, &shell, route);
    (v, shell, tab)
}
fn show(v: &mut VisualTestContext, shell: &Entity<Shell>, route: Tab) -> Tab {
    let tab = v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.visit(route, true, false, false, w, cx);
            s.workspace.current().active()
        })
    });
    v.run_until_parked();
    tab
}
/// Labels by ID. Reading them also checks that every control has its own ID.
fn labels(v: &mut VisualTestContext) -> HashMap<String, String> {
    let tree = crate::tests::tree(v);
    let mut labels = HashMap::new();
    for node in tree["nodes"].as_object().unwrap().values() {
        let aria = &node["aria"];
        if let Some(id) = aria["tooltip"].as_str() {
            let label = aria["label"].as_str().unwrap_or_default();
            let old = labels.insert(id.to_owned(), label.to_owned());
            assert_eq!(old, None, "duplicate {id}");
        }
    }
    labels
}
fn focus(
    v: &mut VisualTestContext,
    shell: &Entity<Shell>,
    tab: Tab,
    handle: impl Fn(&View) -> FocusHandle,
) {
    v.update(|w, cx| w.focus(&handle(&shell.read(cx).views.schedules[&tab]), cx));
    v.run_until_parked();
}
fn day(v: &mut VisualTestContext, shell: &Entity<Shell>, tab: Tab) -> String {
    v.update(|_, cx| shell.read(cx).views.schedules[&tab].day.to_string())
}
/// How many entries the agenda lists.
fn listed(v: &mut VisualTestContext, tab: Tab) -> usize {
    let prefix = format!("schedule.{}.entry.", tab.0);
    let labels = labels(v);
    labels.keys().filter(|id| id.starts_with(&prefix)).count()
}

#[test]
fn arrow_keys_browse_days_and_months() {
    let (mut v, shell, tab) = open(CALENDAR);
    assert_eq!(focused(&mut v), format!("preview.{}", tab.0));
    assert_eq!(listed(&mut v, tab), 2);
    let today = format!("schedule.{}.today", tab.0);
    assert!(!labels(&mut v).contains_key(&today));

    focus(&mut v, &shell, tab, |view| view.grid.clone());
    for (key, expected) in [
        ("right", "Thursday, June 25"),
        ("up", "Thursday, June 18"),
        ("home", "Sunday, June 14"),
        ("end", "Saturday, June 20"),
        ("pagedown", "Monday, July 20"),
        ("left", "Sunday, July 19"),
        ("left", "Saturday, July 18"),
    ] {
        press(&mut v, key);
        assert_eq!(day(&mut v, &shell, tab), expected, "{key}");
    }
    let shown = labels(&mut v);
    assert_eq!(shown[&format!("schedule.{}.month", tab.0)], "July 2026");
    assert_eq!(
        shown[&format!("schedule.{}.day.18", tab.0)],
        "Saturday, July 18, 1 entry"
    );
    assert!(shown.contains_key(&today));
    assert_eq!(listed(&mut v, tab), 1);
}

#[test]
fn an_entry_added_in_calendar_shows_in_meetings_on_its_server_only() {
    let (mut v, shell, calendar) = open(CALENDAR);
    let add = |v: &mut VisualTestContext, title: &str| {
        focus(v, &shell, calendar, |view| view.opener.clone());
        press(v, "enter");
        assert_eq!(focused(v), format!("schedule.{}.title", calendar.0));
        type_text(v, title);
        press(v, "enter");
    };
    add(&mut v, "pack");
    assert_eq!(listed(&mut v, calendar), 3);
    // The new entry opens and takes focus.
    let shown = labels(&mut v);
    assert_eq!(
        shown[&focused(&mut v)],
        "pack, Wednesday, June 24, 09:00, Event"
    );
    assert_eq!(
        shown[&format!("schedule.{}.details", calendar.0)],
        "09:00 – 09:30 (30 min); Event; Added by you"
    );
    v.update(|_, cx| {
        shell.update(cx, |s, _| {
            s.views.schedules.get_mut(&calendar).unwrap().meeting = true
        })
    });
    add(&mut v, "call");
    assert_eq!(listed(&mut v, calendar), 4);

    let meetings = show(&mut v, &shell, MEETINGS);
    let shown = labels(&mut v).into_values().collect::<Vec<_>>();
    assert!(shown.contains(&"call, Wednesday, June 24, 09:00".into()));
    assert!(!shown.iter().any(|label| label.starts_with("pack,")));
    assert_ne!(meetings, calendar);
    v.update(|_, cx| {
        let schedules = shell.read(cx).schedules.read(cx);
        assert_eq!(schedules[0].on(TODAY).len(), 4);
        assert_eq!(schedules[1], Schedule::default());
    });
}

#[test]
fn a_rejected_entry_keeps_the_form_and_points_at_the_field() {
    let (mut v, shell, tab) = open(CALENDAR);
    let id = |name: &str| format!("schedule.{}.{name}", tab.0);
    focus(&mut v, &shell, tab, |view| view.opener.clone());
    press(&mut v, "enter");
    press(&mut v, "enter");
    assert_eq!(focused(&mut v), id("title"));
    assert_eq!(labels(&mut v)[&id("error")], "Add a title");
    type_text(&mut v, "map");
    assert!(!labels(&mut v).contains_key(&id("error")));

    v.update(|_, cx| {
        let start = shell.read(cx).views.schedules[&tab].start.clone();
        start.update(cx, |f, cx| f.restore("23:45".into(), cx));
    });
    v.run_until_parked();
    press(&mut v, "enter");
    assert_eq!(focused(&mut v), id("start"));
    assert_eq!(labels(&mut v)[&id("error")], "It has to end by midnight");

    // Escape closes the form, and opening it again finds the text.
    press(&mut v, "escape");
    assert_eq!(focused(&mut v), id("add"));
    assert!(!labels(&mut v).contains_key(&id("form")));
    v.update(|_, cx| {
        let shell = shell.read(cx);
        let title = &shell.views.schedules[&tab].title;
        assert_eq!(title.read(cx).content.as_ref(), "map");
        assert_eq!(shell.schedules.read(cx)[0], Schedule::default());
    });
}

#[test]
fn meetings_filter_and_past() {
    let (mut v, shell, tab) = open(MEETINGS);
    let upcoming = listed(&mut v, tab);
    v.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.views.schedules.get_mut(&tab).unwrap().past = true;
            cx.notify()
        })
    });
    v.run_until_parked();
    assert_eq!(listed(&mut v, tab), upcoming + 2);

    focus(&mut v, &shell, tab, |view| view.opener.clone());
    v.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    v.run_until_parked();
    assert_eq!(focused(&mut v), format!("schedule.{}.filter", tab.0));
    type_text(&mut v, "briefing");
    assert_eq!(listed(&mut v, tab), 1);
    type_text(&mut v, "x");
    assert_eq!(listed(&mut v, tab), 0);
    assert_eq!(
        labels(&mut v)[&format!("schedule.{}.empty", tab.0)],
        "No meetings match"
    );
    press(&mut v, "escape");
    assert_eq!(listed(&mut v, tab), upcoming + 2);
}

#[test]
fn narrow_panes_keep_every_control() {
    for route in [CALENDAR, MEETINGS] {
        let (mut v, shell, tab) = open(route);
        focus(&mut v, &shell, tab, |view| view.opener.clone());
        press(&mut v, "enter");
        let wide = labels(&mut v);
        v.simulate_resize(size(px(640.), px(676.)));
        v.run_until_parked();
        let narrow = labels(&mut v);
        let prefix = format!("schedule.{}.", tab.0);
        for id in wide.keys().filter(|id| id.starts_with(&prefix)) {
            assert!(narrow.contains_key(id), "{id}");
        }
    }
}
