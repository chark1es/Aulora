use super::*;
use crate::tests::{press, shell, tree};
use core::prelude::v1::test;

fn open_settings(v: &mut VisualTestContext, s: &Entity<Shell>) -> Tab {
    let route = "settings".parse().unwrap();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.visit(
                features::resolve(&route).unwrap(),
                false,
                false,
                false,
                w,
                cx,
            );
            s.workspace.current().active()
        })
    })
}

fn set_text(v: &mut VisualTestContext, percent: u16) {
    v.update(|_, cx| {
        Settings::load(
            &Saved {
                text_size: percent,
                ..Saved::default()
            },
            cx,
        );
    });
    v.run_until_parked();
}

/// The controls that a window must never lose, at the default size and the
/// smallest one, during a call.
#[test]
fn every_text_size_keeps_the_essential_controls_inside_the_window() {
    let (mut v, s) = shell();
    // Also what the largest size comes to once the system enlarges text.
    let largest = (MAX_TEXT * 100.) as u16;
    for (scheme, width, height) in [
        (Theme::Dark, 1440., 900.),
        (Theme::Light, 1440., 900.),
        (Theme::Dark, 640., 676.),
        (Theme::Light, 640., 676.),
    ] {
        v.simulate_resize(size(px(width), px(height)));
        v.update(|_, cx| s.update(cx, |s, cx| s.restore_theme(scheme, cx)));
        for percent in TEXT_SIZES.into_iter().chain([largest]) {
            set_text(&mut v, percent.min(250));
            if percent > 250 {
                v.update(|_, cx| set_text_size(percent, cx));
                v.run_until_parked();
            }
            v.update(|w, cx| {
                assert_eq!(w.rem_size(), px(16. * f32::from(percent) / 100.));
                let s = s.read(cx);
                // Folding follows the space that is left for the design.
                let room = width / (f32::from(percent) / 100.) - t::RAIL_WIDTH;
                assert!((s.width(w) - room).abs() < 0.01, "{percent}%");
            });
            let state = format!("{percent}% at {width} x {height}");
            let mut find = |id| {
                v.debug_bounds(id)
                    .unwrap_or_else(|| panic!("{state}: {id}"))
            };
            for id in [
                "server",
                "close-window",
                "Mute",
                "Deafen",
                "Leave call",
                "account",
                "tab.0",
            ] {
                let at = find(id);
                assert!(
                    at.left() >= px(0.) && at.right() <= px(width + 0.5),
                    "{state}: {id} {at:?}"
                );
                assert!(
                    at.top() >= px(0.) && at.bottom() <= px(height + 0.5),
                    "{state}: {id} {at:?}"
                );
            }
            // GPUI rounds each length to whole device pixels, here half ones.
            let least = |units| d(units) - px(0.5);
            assert!(find("close-window").size.width >= least(48.), "{state}");
            assert!(find("Leave call").size.height >= least(36.), "{state}");
            assert!(find("tab.0").size.height >= least(28.), "{state}");
            // One below the other, with the features above them.
            let (features, mute) = (find("features"), find("Mute"));
            assert!(features.bottom() <= mute.top(), "{state}");
            assert!(find("Leave call").bottom() <= find("account").top());
            if percent <= 250 {
                assert!(features.size.height >= least(44.), "{state}: {features:?}");
            }
            v.update(|_, cx| {
                let tools = &s.read(cx).openers[&Menu::Tabs(CHAT)];
                assert!(tools.outer().right() <= px(width + 0.5), "{state}");
            });
        }
    }
}

/// The column of servers takes room from the panes and needs more height than
/// the smallest window has.
#[test]
fn the_server_list_keeps_every_control_within_reach_at_any_text_size() {
    let (mut v, s) = shell();
    v.simulate_resize(size(px(640.), px(676.)));
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let mut profile = profile::Profile::default();
            for id in ["srv-5", "srv-6"] {
                profile.servers.push(profile::Server {
                    id: id.into(),
                    name: id.into(),
                    monogram: "HB".into(),
                    for_you: 3,
                    unread: true,
                    live: true,
                    member: true,
                    account: None,
                });
            }
            s.set_profile(profile, cx).unwrap();
            s.server_list = true;
        })
    });
    for percent in TEXT_SIZES.into_iter().chain([(MAX_TEXT * 100.) as u16]) {
        set_text(&mut v, percent.min(250));
        v.update(|_, cx| set_text_size(percent, cx));
        v.run_until_parked();
        let window = Bounds::new(point(px(0.), px(0.)), size(px(640.5), px(676.5)));
        let inside = |at: Bounds<Pixels>| at.intersect(&window) == at;
        for id in ["close-window", "Leave call", "account", "tab.0", "servers"] {
            let at = v.debug_bounds(id).unwrap();
            assert!(inside(at), "{percent}%: {id} {at:?}");
        }
        // All tabs offers what a narrow strip has no room for.
        let offers = v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let at = s.openers[&Menu::Tabs(CHAT)].outer();
                assert!(inside(at), "{percent}%: All tabs {at:?}");
                s.open_menu(Menu::Tabs(CHAT), None, w, cx);
                navigation::tabs::compact_strip(s.pane_width(CHAT, w))
            })
        });
        v.run_until_parked();
        let at = v.debug_bounds("menu").unwrap();
        assert!(inside(at), "{percent}%: menu {at:?}");
        assert_eq!(offers, percent > 250, "{percent}%");
        let page = tree(&mut v);
        let nodes = crate::tests::manifest::controls(&page);
        for name in ["New tab", "Show in the other pane"] {
            let mut items = nodes.iter().filter(|(id, _)| id.starts_with("menu."));
            assert_eq!(items.any(|(_, node)| node["label"] == name), offers);
        }
        press(&mut v, "escape");

        // The keyboard reaches the last server and the button below it.
        let first = v.update(|w, cx| {
            let tile = s.read(cx).server_tiles[0].clone();
            w.focus(&tile, cx);
            tile
        });
        for id in ["server.1", "server.2", "server.3", "server.4", "server.5"]
            .into_iter()
            .chain(["join-server"])
        {
            press(&mut v, "tab");
            v.update(|w, cx| w.draw(cx).clear(cx));
            let (column, tile) = (v.debug_bounds("servers"), v.debug_bounds(id));
            let (column, tile) = (column.unwrap(), tile.unwrap());
            assert!(
                tile.top() >= column.top() - px(1.) && tile.bottom() <= column.bottom() + px(1.),
                "{percent}%: {id} {tile:?} in {column:?}"
            );
        }
        for _ in 0..6 {
            press(&mut v, "shift-tab");
        }
        v.update(|w, _| assert!(first.is_focused(w)));
        v.update(|w, cx| w.draw(cx).clear(cx));
        let (column, tile) = (v.debug_bounds("servers"), v.debug_bounds("server.0"));
        assert!(tile.unwrap().top() >= column.unwrap().top() - px(1.));
    }
}

#[test]
fn a_feature_below_the_fold_scrolls_into_view_for_the_keyboard() {
    let (mut v, s) = shell();
    v.simulate_resize(size(px(640.), px(676.)));
    set_text(&mut v, 200);
    let inside = |v: &mut VisualTestContext, id| {
        let (strip, tile) = (v.debug_bounds("features"), v.debug_bounds(id));
        let (strip, tile) = (strip.unwrap(), tile.unwrap());
        tile.top() >= strip.top() - px(1.) && tile.bottom() <= strip.bottom() + px(1.)
    };
    assert!(!inside(&mut v, "feature.6"));
    v.update(|w, cx| w.focus(&s.read(cx).tiles[5].clone(), cx));
    press(&mut v, "tab");
    assert_eq!(crate::tests::focused(&mut v), "Drive");
    v.update(|w, cx| w.draw(cx).clear(cx));
    assert!(inside(&mut v, "feature.6"));
    // Then back to the first, past the ones between.
    for _ in 0..6 {
        press(&mut v, "shift-tab");
    }
    v.update(|w, cx| w.draw(cx).clear(cx));
    assert!(inside(&mut v, "feature.0"));
}

#[test]
fn text_size_keys_step_and_reset_everywhere_at_once() {
    let (mut v, s) = shell();
    let key = |name: &str| {
        let held = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        format!("{held}-{name}")
    };
    let size = |v: &mut VisualTestContext| v.update(|_, cx| Settings::get(cx).text_size);
    press(&mut v, &key("="));
    press(&mut v, &key("="));
    assert_eq!(size(&mut v), 125);
    v.update(|_, cx| assert_eq!(s.read(cx).feedback.announcement, "Text size 125%"));
    press(&mut v, &key("-"));
    assert_eq!(size(&mut v), 110);
    press(&mut v, &key("0"));
    assert_eq!(size(&mut v), 100);
}

#[test]
fn damaged_preferences_become_the_nearest_usable_ones() {
    let (mut v, _) = shell();
    v.update(|_, cx| {
        for (saved, used) in [(0, 80), (104, 100), (u16::MAX, 250)] {
            Settings::load(
                &Saved {
                    text_size: saved,
                    keys: "jump none\nnonsense\n".into(),
                    ..Saved::default()
                },
                cx,
            );
            let now = Settings::get(cx).saved();
            assert_eq!((now.text_size, now.keys.as_str()), (used, "jump none\n"));
        }
    });
}

#[test]
fn motion_follows_the_system_and_the_reader() {
    let (mut v, _) = shell();
    v.update(|_, cx| {
        let reduce = |reduce_motion, cx: &mut App| {
            Settings::load(
                &Saved {
                    reduce_motion,
                    ..Saved::default()
                },
                cx,
            )
        };
        let system = |reduce_motion, cx: &mut App| {
            Settings::set_system(
                System {
                    reduce_motion,
                    tray: false,
                },
                cx,
            )
        };
        assert!(!cx.reduce_motion());
        reduce(true, cx);
        assert!(cx.reduce_motion());
        system(true, cx);
        reduce(false, cx);
        assert!(cx.reduce_motion(), "the system still asks for it");
        system(false, cx);
        assert!(!cx.reduce_motion());
    });
}

#[test]
fn closing_keeps_running_only_where_a_tray_can_bring_it_back() {
    let (mut v, _) = shell();
    v.update(|_, cx| {
        let quits = |tray, quit_on_close, cx: &mut App| {
            Settings::set_system(
                System {
                    reduce_motion: false,
                    tray,
                },
                cx,
            );
            Settings::load(
                &Saved {
                    quit_on_close,
                    ..Saved::default()
                },
                cx,
            );
            Settings::get(cx).quits_on_close()
        };
        let mac = cfg!(target_os = "macos");
        assert_eq!(quits(false, false, cx), !mac);
        assert_eq!(quits(true, true, cx), !mac);
        assert!(!quits(true, false, cx));
    });
}

#[test]
fn the_screen_is_reached_and_changed_from_the_keyboard() {
    let (mut v, s) = shell();
    let tab = open_settings(&mut v, &s);
    v.run_until_parked();
    let id = |name: &str| format!("{name}.view.{}", tab.0);
    assert_eq!(crate::tests::focused(&mut v), id("settings"));
    // Nine sizes, then the switches.
    for _ in 0..5 {
        press(&mut v, "tab");
    }
    assert_eq!(crate::tests::focused(&mut v), id("settings.text.125"));
    press(&mut v, "space");
    v.update(|_, cx| assert_eq!(Settings::get(cx).text_size, 125));
    let page = tree(&mut v);
    let nodes = crate::tests::manifest::controls(&page);
    assert_eq!(nodes[id("settings.text.125").as_str()]["toggled"], "True");
    assert_eq!(nodes[id("settings.text.100").as_str()]["toggled"], "False");
    assert_eq!(nodes[id("settings.motion").as_str()]["role"], "Switch");
    assert_eq!(
        nodes[format!("screen.{}", tab.0).as_str()]["label"],
        "Settings"
    );
}

#[test]
fn a_switch_that_the_system_decides_is_disabled_and_says_why() {
    let (mut v, s) = shell();
    let tab = open_settings(&mut v, &s);
    let motion = format!("settings.motion.view.{}", tab.0);
    let look = |v: &mut VisualTestContext, reduce_motion| {
        v.update(|_, cx| {
            Settings::set_system(
                System {
                    reduce_motion,
                    tray: true,
                },
                cx,
            )
        });
        v.run_until_parked();
        let page = tree(v);
        let nodes = crate::tests::manifest::controls(&page);
        let node = nodes[motion.as_str()].clone();
        (
            node["role_description"] == "disabled",
            node["description"].clone(),
        )
    };
    assert_eq!(look(&mut v, false), (false, serde_json::Value::Null));
    let (disabled, why) = look(&mut v, true);
    assert!(disabled && why.as_str().unwrap().contains("Your system"));
    // Pressing it changes nothing.
    for _ in 0..10 {
        press(&mut v, "tab");
    }
    assert_eq!(crate::tests::focused(&mut v), motion);
    press(&mut v, "space");
    v.update(|_, cx| assert!(!Settings::get(cx).saved().reduce_motion));
}

/// Goes on with Tab until this control has the keyboard.
fn tab_to(v: &mut VisualTestContext, id: &str) {
    for _ in 0..200 {
        if crate::tests::focused(v) == id {
            return;
        }
        press(v, "tab");
    }
    panic!("Tab never came to {id}");
}

/// What this control says to a screen reader, if it is there.
fn says(v: &mut VisualTestContext, id: &str) -> Option<String> {
    let page = tree(v);
    let nodes = crate::tests::manifest::controls(&page);
    let label = nodes.get(id)?["label"].as_str();
    label.map(str::to_owned)
}

#[test]
fn a_shortcut_is_changed_with_the_keyboard_alone() {
    let (mut v, s) = shell();
    let tab = open_settings(&mut v, &s);
    v.run_until_parked();
    let id = |name: &str| format!("settings.{name}.view.{}", tab.0);
    let mac = cfg!(target_os = "macos");
    let held = |key: &str| format!("{}-{key}", if mac { "cmd" } else { "ctrl" });
    let label = |key: &str| format!("{}{key}", if mac { "⌘" } else { "Ctrl+" });
    let own = if mac { "⌥J" } else { "Alt+J" };
    let (row, field, problem) = (id("key.find"), id("key.find.new"), id("key.find.problem"));
    let saved = |v: &mut VisualTestContext| v.update(|_, cx| Settings::get(cx).saved().keys);

    tab_to(&mut v, &row);
    assert_eq!(says(&mut v, &row).unwrap(), format!("Find, {}", label("F")));
    press(&mut v, "enter");
    assert_eq!(crate::tests::focused(&mut v), field);
    assert_eq!(says(&mut v, &field).unwrap(), "New shortcut for Find");
    // Keys that are taken say so, and don't do what they do elsewhere.
    for (keys, why) in [
        (held("k"), "already “Jump to…”"),
        (held("w"), "already “Close Tab”"),
        (held("c"), "needed for writing and copying"),
        ("j".to_owned(), "Hold "),
    ] {
        press(&mut v, &keys);
        let said = says(&mut v, &problem).unwrap();
        assert!(said.contains(why), "{keys}: {said}");
        assert_eq!(crate::tests::focused(&mut v), field);
    }
    v.update(|_, cx| {
        let s = s.read(cx);
        assert!(s.popup.is_none());
        assert_eq!(s.workspace.current().active(), tab);
    });
    press(&mut v, "escape");
    assert_eq!(crate::tests::focused(&mut v), row);
    assert_eq!(saved(&mut v), "");

    press(&mut v, "enter");
    press(&mut v, "alt-j");
    assert_eq!(crate::tests::focused(&mut v), row);
    let changed = format!("Find, {own}, changed");
    assert_eq!(says(&mut v, &row).unwrap(), changed);
    assert_eq!(saved(&mut v), "find alt-j\n");
    v.update(|_, cx| assert_eq!(s.read(cx).feedback.announcement, "Shortcut changed"));

    // Its old keys are free for another command.
    tab_to(&mut v, &id("key.new-tab"));
    press(&mut v, "enter");
    press(&mut v, &held("f"));
    assert!(saved(&mut v).contains("new-tab "));
    // Whoever holds them a moment longer opens nothing yet, and the next press counts.
    let is_open = |v: &mut VisualTestContext| {
        v.run_until_parked();
        v.update(|_, cx| s.read(cx).popup.is_some())
    };
    v.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(if mac { "cmd-f" } else { "ctrl-f" }).unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
    assert!(!is_open(&mut v));
    assert_eq!(crate::tests::focused(&mut v), id("key.new-tab"));
    press(&mut v, &held("f"));
    assert!(is_open(&mut v));
    press(&mut v, "escape");
    assert!(!is_open(&mut v));
    tab_to(&mut v, &row);
    press(&mut v, "enter");
    tab_to(&mut v, &id("key.find.usual"));
    press(&mut v, "enter");
    let said = says(&mut v, &problem).unwrap();
    assert!(said.contains("already “New Tab”"), "{said}");
    tab_to(&mut v, &id("key.find.remove"));
    press(&mut v, "enter");
    assert_eq!(crate::tests::focused(&mut v), row);
    let none = "Find, No shortcut, changed";
    assert_eq!(says(&mut v, &row).unwrap(), none);

    tab_to(&mut v, &id("keys.usual"));
    press(&mut v, "enter");
    assert_eq!(saved(&mut v), "");
    assert_eq!(crate::tests::focused(&mut v), id("key.jump"));
    assert_eq!(says(&mut v, &row).unwrap(), format!("Find, {}", label("F")));
}
