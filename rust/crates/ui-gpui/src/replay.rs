//! Exercise the same GPUI dispatch and focus paths in a live desktop window.
use super::*;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HEADER: &str =
    "cycle,delay_ms,actual_us,action,x,y,expected,focus,left,tabs,active,ok,timing_ok";
const MAX_DEVIATION: Duration = Duration::from_millis(8);

fn near(actual: f32, target: f32) -> bool {
    (actual - target).abs() <= 0.5
}

fn at_target(actual: Point<Pixels>, target: Point<Pixels>) -> bool {
    near(actual.x.as_f32(), target.x.as_f32()) && near(actual.y.as_f32(), target.y.as_f32())
}

pub(super) struct Step {
    pub cycle: usize,
    pub delay: Duration,
    pub action: &'static str,
    pub expected: &'static str,
    position: Point<Pixels>,
}

pub(super) fn script() -> impl Iterator<Item = Step> {
    let (cycle, tail) = include_str!("../fixtures/trace.txt")
        .split_once("[tail]")
        .unwrap();
    let cycle = cycle.split_once("[cycle]").unwrap().1;
    (0..=100).flat_map(move |i| {
        (if i == 100 { tail } else { cycle })
            .trim()
            .lines()
            .map(move |line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                let position = match &fields[3..] {
                    [] => Point::default(),
                    [even, y, odd] => point(
                        px((if i % 2 == 0 { even } else { odd }).parse().unwrap()),
                        px(y.parse().unwrap()),
                    ),
                    _ => panic!("invalid pointer fixture"),
                };
                Step {
                    cycle: i,
                    delay: Duration::from_millis(fields[0].parse().unwrap()),
                    action: fields[1],
                    expected: fields[2],
                    position,
                }
            })
    })
}

impl Step {
    pub fn dispatch(&self, w: &mut Window, cx: &mut App) {
        let position = self.position;
        let button = MouseButton::Left;
        let modifiers = Modifiers::default();
        let down = PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        });
        let up = PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            modifiers,
            click_count: 1,
        });
        let event = match self.action {
            "start" => return,
            "board" => {
                w.dispatch_event(down, cx);
                up
            }
            "down" => down,
            "up" => up,
            "move" => PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(button),
                modifiers,
            }),
            key => PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse(if key == "ctrl-w" && cfg!(target_os = "macos") {
                    "cmd-w"
                } else {
                    key
                })
                .unwrap(),
                is_held: false,
                prefer_character_input: false,
            }),
        };
        w.dispatch_event(event, cx);
    }

    pub fn observe(&self, shell: &Shell, w: &Window, cx: &App, elapsed: Duration) -> bool {
        self.observe_at(shell, w, cx, elapsed, self.position)
    }

    fn observe_at(
        &self,
        shell: &Shell,
        w: &Window,
        cx: &App,
        elapsed: Duration,
        position: Point<Pixels>,
    ) -> bool {
        let focus = [
            ("composer", shell.input.focus_handle(cx)),
            ("divider", shell.divider.clone()),
            ("paper", shell.views.papers[&ROADMAP].focus.clone()),
            (
                "find-document",
                shell.views.papers[&ROADMAP].tools[0].clone(),
            ),
            (
                "copy-document",
                shell.views.papers[&ROADMAP].tools[1].clone(),
            ),
            ("tab.1", shell.views.tabs[&BOARD].clone()),
            ("tab.0", shell.views.tabs[&DESIGN].clone()),
        ]
        .into_iter()
        .find(|(_, h)| h.is_focused(w))
        .map_or("other", |(name, _)| name);
        let left = shell.workspace.split(shell.width(w)).unwrap_or_default();
        let leaf = shell.workspace.root().leaf(CHAT).unwrap();
        let tabs = leaf
            .tabs()
            .iter()
            .map(|t| t.0.to_string())
            .collect::<Vec<_>>()
            .join("/");
        let ok = focus == self.expected
            && match self.action {
                "move" | "up" => near(left, self.position.x.as_f32() - shell.offset()),
                "board" => leaf.active() == BOARD && tabs == "0/1/2/3",
                "alt-shift-left" => leaf.active() == BOARD && tabs == "1/0/2/3",
                "ctrl-w" => leaf.active() == DESIGN && tabs == "0/2/3",
                _ => true,
            };
        let timing_ok = elapsed.abs_diff(self.delay) <= MAX_DEVIATION;
        println!(
            "{},{},{},{},{},{},{},{focus},{left},{tabs},{},{ok},{timing_ok}",
            self.cycle,
            self.delay.as_millis(),
            elapsed.as_micros(),
            self.action,
            position.x.as_f32(),
            position.y.as_f32(),
            self.expected,
            leaf.active().0
        );
        ok && timing_ok
    }
}

pub(super) fn start(shell: Entity<Shell>, window: &Window, cx: &App) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            println!("{HEADER}");
            let mut last = Instant::now();
            let mut passed = true;
            for step in script() {
                let wait = step.delay.saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                let ok = cx
                    .update(|w, cx| {
                        let now = Instant::now();
                        let elapsed = now - last;
                        last = now;
                        step.dispatch(w, cx);
                        step.observe(shell.read(cx), w, cx, elapsed)
                    })
                    .unwrap_or(false);
                passed &= ok;
            }
            if !passed {
                std::process::exit(1);
            }
            let _ = cx.update(|w, _| w.remove_window());
        })
        .detach();
}

// GPUI reports the base keyboard layout even when an IME is active.
#[cfg(target_os = "macos")]
fn keyboard_input_source() -> Option<String> {
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    use std::ffi::{CStr, c_char, c_void};

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn TISCopyCurrentKeyboardInputSource() -> *mut AnyObject;
        fn TISGetInputSourceProperty(
            source: *const AnyObject,
            key: *const c_void,
        ) -> *const AnyObject;
        static kTISPropertyInputSourceID: *const c_void;
    }
    // SAFETY: Called on the app thread. Keep the copied source alive while
    // reading its borrowed CFString ID (bridged to NSString), as GPUI does.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        let source = Retained::from_raw(TISCopyCurrentKeyboardInputSource())?;
        let id = TISGetInputSourceProperty(Retained::as_ptr(&source), kTISPropertyInputSourceID);
        let utf8: *const c_char = msg_send![id.as_ref()?, UTF8String];
        if utf8.is_null() {
            return None;
        }
        Some(CStr::from_ptr(utf8).to_str().ok()?.to_owned())
    }
}

// Passively sample real handlers after they update focus and the workspace.
// Only the independent integration driver above dispatches GPUI events.
pub(super) struct Observer {
    steps: VecDeque<Step>,
    probe: Option<Point<Pixels>>,
    layout: String,
    last: Instant,
}

pub(super) fn listen(shell: Entity<Shell>, window: &Window, cx: &App) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = cx.update(|w, cx| {
                shell.update(cx, |shell, cx| {
                    cx.observe_window_activation(w, |_, w, _| {
                        if !w.is_window_active() {
                            eprintln!("capture-error,focus window deactivated");
                            w.remove_window();
                        }
                    })
                    .detach();
                    let layout = cx.keyboard_layout().id().to_owned();
                    // Request a pointer check before recording local observations.
                    // nosemgrep: rust.lang.security.args.args
                    let probe = std::env::args().any(|s| s == "--focus-preflight").then(|| {
                        // Force motion even if the pointer was parked at the usual target.
                        let mut target = point(px(573.), px(513.));
                        if at_target(w.mouse_position(), target) {
                            target.x += px(32.);
                        }
                        #[cfg(target_os = "macos")]
                        let source = format!(",{}", keyboard_input_source().unwrap_or_default());
                        #[cfg(not(target_os = "macos"))]
                        let source = "";
                        println!(
                            "ready,{},{},{},{layout}{source}",
                            w.scale_factor(),
                            target.x.as_f32(),
                            target.y.as_f32()
                        );
                        target
                    });
                    shell.observer = Some(Observer {
                        steps: script().collect(),
                        probe,
                        layout,
                        last: Instant::now(),
                    });
                    if probe.is_none() {
                        println!("{HEADER}");
                        shell.record("start", Point::default(), w, cx);
                    }
                })
            });
        })
        .detach();
}

impl Observer {
    fn preflight(
        &mut self,
        action: &str,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &App,
    ) -> Option<bool> {
        if self.layout != cx.keyboard_layout().id() {
            eprintln!("capture-error,keyboard layout changed during replay");
            w.remove_window();
            return None;
        }
        #[cfg(target_os = "macos")]
        if !cx.is_test() && keyboard_input_source().as_deref() != Some(self.layout.as_str()) {
            eprintln!("capture-error,active input source differs from keyboard layout");
            w.remove_window();
            return None;
        }
        if let Some(target) = self.probe {
            if action != "probe" || !at_target(position, target) {
                eprintln!(
                    "capture-error,unexpected preflight event or pointer position {position:?}"
                );
                w.remove_window();
                return None;
            }
            println!("probe,{},{}", position.x.as_f32(), position.y.as_f32());
            println!("{HEADER}");
            self.probe = None;
            self.last = Instant::now();
            return Some(true);
        }
        Some(false)
    }
}

impl Shell {
    pub(super) fn record(
        &mut self,
        action: &str,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &App,
    ) {
        let Some(observer) = &mut self.observer else {
            return;
        };
        let Some(probed) = observer.preflight(action, position, w, cx) else {
            return;
        };
        if probed {
            self.record("start", Point::default(), w, cx);
            return;
        }
        if action == "probe" {
            return;
        }
        let Some(step) = observer.steps.front() else {
            return;
        };
        // Native drags may include intermediate and repeated motion events.
        // Only count arrival at the requested target with the button down.
        if action == "move" && (step.action != action || !at_target(position, step.position)) {
            return;
        }
        if step.action != action
            || !at_target(position, step.position)
            || !w.is_window_active()
            || w.viewport_size() != size(px(1440.), px(900.))
        {
            eprintln!("capture-error,unexpected focus event, position or window state,{action}");
            w.remove_window();
            return;
        }
        let step = observer.steps.pop_front().unwrap();
        let now = Instant::now();
        let elapsed = now - observer.last;
        observer.last = now;
        let next = observer.steps.front().map(|s| s.action);
        step.observe_at(self, w, cx, elapsed, position);
        match next {
            None => w.remove_window(),
            Some("start") => self.record("start", Point::default(), w, cx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn half_pixel_tolerance() {
        let target = point(px(912.), px(333.));
        assert!(at_target(point(px(911.5), px(333.5)), target));
        assert!(!at_target(point(px(912.), px(333.51)), target));
        assert!(near(616.5, 616.));
        assert!(!near(615.49, 616.));
    }

    #[test]
    fn handlers_report_every_fixture_step() {
        let (mut view, shell) = crate::tests::shell();
        view.update(|w, _| w.activate_window());
        view.run_until_parked();
        view.update(|w, cx| {
            shell.update(cx, |shell, cx| {
                // A sentinel keeps the test window open after the final event.
                let steps = script().chain(script().skip(1).take(1)).collect();
                shell.observer = Some(Observer {
                    steps,
                    probe: Some(point(px(573.), px(513.))),
                    layout: cx.keyboard_layout().id().to_owned(),
                    last: Instant::now(),
                });
            });
            w.simulate_mouse_move(point(px(573.), px(513.)), cx);
        });
        for step in script() {
            view.update(|w, cx| step.dispatch(w, cx));
            view.run_until_parked();
        }
        view.update(|_, cx| {
            assert_eq!(shell.read(cx).observer.as_ref().unwrap().steps.len(), 1);
        });
    }
}
