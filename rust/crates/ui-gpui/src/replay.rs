//! Exercise the same GPUI dispatch and focus paths in a live desktop window.
use super::*;
use std::time::{Duration, Instant};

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
        let focus = [
            ("composer", shell.input.focus_handle(cx)),
            ("divider", shell.divider.clone()),
            ("paper", shell.paper.clone()),
            ("tab.1", shell.tabs[&BOARD].clone()),
            ("tab.0", shell.tabs[&DESIGN].clone()),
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
                "move" | "up" => left == self.position.x.as_f32() - 296.,
                "board" => leaf.active() == BOARD && tabs == "0/1/2/3",
                "alt-shift-left" => leaf.active() == BOARD && tabs == "1/0/2/3",
                "ctrl-w" => leaf.active() == DESIGN && tabs == "0/2/3",
                _ => true,
            };
        println!(
            "{},{},{},{},{},{},{},{focus},{left},{tabs},{},{ok}",
            self.cycle,
            self.delay.as_millis(),
            elapsed.as_micros(),
            self.action,
            self.position.x.as_f32(),
            self.position.y.as_f32(),
            self.expected,
            leaf.active().0
        );
        ok
    }
}

pub(super) fn start(shell: Entity<Shell>, window: &Window, cx: &App) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            println!("cycle,delay_ms,actual_us,action,x,y,expected,focus,left,tabs,active,ok");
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
