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
                    "ctrl-shift-t" => "cmd-shift-t",
                    "ctrl-w" => "cmd-w",
                    "ctrl-shift-m" => "cmd-shift-m",
                    "ctrl-shift-1" => "ctrl-cmd-1",
                    "ctrl-shift-2" => "ctrl-cmd-2",
                    "alt-1" => "cmd-1",
                    "alt-2" => "cmd-2",
                    "alt-left" => "cmd-[",
                    "alt-right" => "cmd-]",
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
    for state in [
        "initial",
        "switcher",
        "server-list",
        "light",
        "light-account",
        "light-palette",
    ] {
        window
            .update(&mut cx, |shell, w, cx| {
                shell.dismiss(w, cx);
                if state.starts_with("light") {
                    shell.theme = Theme::Light;
                    shell.server_list = false;
                    cx.notify()
                }
                match state {
                    "light-account" => shell.open_menu(Menu::Account, None, w, cx),
                    "light-palette" => shell.palette(false, w, cx),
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
                    if matches!(state, "initial" | "light") {
                        point(px(573.), px(525.))
                    } else {
                        point(px(84.), px(24.))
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

#[cfg(target_os = "linux")]
fn shared_display() -> std::io::Result<std::fs::File> {
    use std::time::{Duration, Instant};

    let directory = std::fs::File::open(env!("CARGO_MANIFEST_DIR"))?;
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        match directory.try_lock_shared() {
            Ok(()) => return Ok(directory),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "GPUI lock timed out after 180s. Stop m0b/run.py in this checkout.",
                ));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub(super) fn shell() -> (VisualTestContext, Entity<Shell>) {
    // Linux Xvfb diagnostics take the exclusive side of this lock. Keep the
    // shared side for the test process so parallel tests can still overlap.
    #[cfg(target_os = "linux")]
    {
        static SUITE: std::sync::OnceLock<std::io::Result<std::fs::File>> =
            std::sync::OnceLock::new();
        SUITE
            .get_or_init(shared_display)
            .as_ref()
            .expect("GPUI test directory lock");
    }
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

pub(crate) fn type_text(v: &mut VisualTestContext, text: &str) {
    for key in text.chars() {
        v.simulate_keystrokes(&key.to_string());
    }
    v.run_until_parked();
}
pub(crate) fn focused(v: &mut VisualTestContext) -> String {
    let tree = tree(v);
    let node = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()];
    node["aria"]["tooltip"].as_str().unwrap().to_owned()
}
pub(crate) fn press(view: &mut VisualTestContext, key: &str) {
    view.shell_keys(key);
    view.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse_with_os(key, view.read(|cx| cx.platform_info().os)).unwrap(),
    });
    view.run_until_parked();
}

pub(crate) fn tree(view: &mut VisualTestContext) -> serde_json::Value {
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
    assert_eq!(count, 611);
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
    // The live jump control's replay follows a blank line. The scripted
    // live tests check that part.
    let (fixture, _live) = include_str!("../fixtures/focus.txt")
        .split_once("\n\n")
        .unwrap();
    assert_eq!(sequence, format!("{fixture}\n"));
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
    assert_eq!(close.size, size(px(28.), px(28.)));
    assert!(close.left() >= tab.right());
    let next = view.debug_bounds("tab.2").unwrap();
    view.update(|w, cx| w.focus(&shell.read(cx).views.closes[&BOARD].clone(), cx));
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
        assert_eq!(shell.views.timelines[&DESIGN].list.item_count(), 1000);
        w.focus(&shell.views.timelines[&DESIGN].rows[996].focus.clone(), cx);
    });
    view.shell_keys("up up up");
    view.update(|w, cx| {
        let shell = shell.read(cx);
        assert!(shell.views.timelines[&DESIGN].rows[993].focus.is_focused(w));
        assert!(
            shell.views.timelines[&DESIGN]
                .list
                .logical_scroll_top()
                .item_ix
                <= 993
        );
    });
}

pub(crate) mod manifest;
mod screens;
use manifest::check_manifest;

fn select_destination(view: &mut VisualTestContext, shell: &Entity<Shell>, tab: Option<Tab>) {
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
}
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
        select_destination(&mut view, &shell, tab);
        match state {
            "servers" => view.update(|_, cx| {
                shell.update(cx, |s, cx| {
                    s.server_list = true;
                    cx.notify()
                })
            }),
            "scrolled" => {
                view.update(|w, cx| {
                    w.focus(
                        &shell.read(cx).views.timelines[&DESIGN].rows[996]
                            .focus
                            .clone(),
                        cx,
                    )
                });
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
        w.focus(&shell.read(cx).views.closes[&BOARD].clone(), cx);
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
    assert_focus(&mut view, "paper.view.11");
    // The new Roadmap split reused the old pane ID. Reopening the guide
    // belongs in the focused pane, not in that unrelated new split.
    view.shell_keys("f6 ctrl-shift-t");
    view.update(|_, cx| {
        let shell = shell.read(cx);
        assert_eq!(shell.workspace.focused(), CHAT);
        assert_eq!(
            shell.views.routes[&shell.workspace.current().active()],
            GUIDE
        );
    });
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
                    shell.read(cx).views.routes[&shell.read(cx).workspace.current().active()],
                    tab
                )
            });
        }
    }
}

mod ember;
pub(crate) mod openers;
pub(crate) mod reader;
mod theme;
