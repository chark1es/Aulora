use super::*;
use std::{cell::RefCell, rc::Rc, time::Instant};

#[cfg_attr(target_os = "windows", path = "trace/windows.rs")]
#[cfg_attr(target_os = "macos", path = "trace/macos.rs")]
mod presentation;

// Qualification uses one fixed window and one surface generation. GPUI 0.3
// submits synchronously on the window thread. A skipped draw invalidates
// the join rather than lending its ID to another render.
thread_local! {
    static CAPTURE: RefCell<Option<presentation::Presentation>> = const {RefCell::new(None)};
    static FRAME: std::cell::Cell<Option<usize>> = const {std::cell::Cell::new(None)};
}
fn with_capture(f: impl FnOnce(&mut presentation::Presentation)) {
    CAPTURE.with_borrow_mut(|capture| {
        if let Some(capture) = capture {
            f(capture)
        }
    })
}

pub struct Trace {
    pub calibration: bool,
    long: bool,
    /// The second [`Self::phrase`] last answered in.
    asked: u64,
    warmed: bool,
    start: Instant,
    times: Rc<RefCell<Vec<f64>>>,
    done: bool,
}
pub struct Sample(Instant, Rc<RefCell<Vec<f64>>>);
impl Sample {
    pub fn finish(self) {
        self.1
            .borrow_mut()
            .push(self.0.elapsed().as_secs_f64() * 1000.)
    }
}
impl Trace {
    fn requested(flag: &str) -> bool {
        // Select the local calibration workload.
        // nosemgrep: rust.lang.security.args.args
        std::env::args().skip(1).any(|s| s == flag)
    }

    pub fn from_env() -> Option<Self> {
        let calibration = Self::requested("--calibrate");
        (calibration || Self::requested("--trace")).then(|| Self {
            calibration,
            long: Self::requested("--long-chat"),
            asked: 0,
            warmed: false,
            start: Instant::now(),
            times: Default::default(),
            done: false,
        })
    }
    pub fn number(&self) -> usize {
        self.times.borrow().len()
    }
    fn begin_capture(&mut self, w: &mut Window) -> Option<Instant> {
        if let Some(gpu) = w.gpu_specs() {
            eprintln!(
                "GPU {} / {} / {}",
                gpu.device_name, gpu.driver_name, gpu.driver_info
            );
        }
        eprintln!(
            "viewport {:?}, scale {}",
            w.viewport_size(),
            w.scale_factor()
        );
        let Some(capture) = presentation::Presentation::new(w) else {
            eprintln!("capture-error,presentation protocol or fixed refresh clock unavailable");
            self.done = true;
            w.remove_window();
            return None;
        };
        // Start in the submission clock domain, before tagging this very
        // render. Waiting for another animation callback would lose a slot.
        let now = Instant::now();
        eprintln!("capture-start,{}", capture.elapsed_ns());
        CAPTURE.set(Some(capture));
        eprintln!("window=1 surface_generation=1");
        self.start = now;
        self.warmed = true;
        Some(now)
    }
    fn finish_capture(&mut self, seconds: u64, w: &mut Window) {
        self.done = true;
        CAPTURE.set(None);
        let mut times = self.times.borrow_mut();
        for (i, time) in times.iter().enumerate() {
            eprintln!("render,{i},{time:.6}");
        }
        w.remove_window();
        times.sort_by(f64::total_cmp);
        if !times.is_empty() {
            eprintln!(
                "{seconds}s · {} app render samples · p95 {:.3} ms",
                times.len(),
                times[(95 * times.len()).div_ceil(100) - 1]
            );
        }
    }
    /// Whether to trace 100,000 messages of mixed height instead of the 1,000
    /// that the registered runs have.
    pub fn long(&self) -> bool {
        self.long
    }
    /// What to look for now. The long trace gives Find another phrase every
    /// second, as someone who types does.
    pub fn phrase(&mut self) -> Option<&'static str> {
        const PHRASES: [&str; 4] = ["loop", "spare batteries", "theo", "nothing like it"];
        let second = self.start.elapsed().as_secs();
        if !self.long || !self.warmed || second == std::mem::replace(&mut self.asked, second) {
            return None;
        }
        Some(PHRASES[second as usize % PHRASES.len()])
    }
    fn animate(elapsed: f32, list: &ListState, workspace: &mut Workspace, width: f32) {
        // 30 sweeps of all the rows, with a simultaneous 6 second split oscillation.
        let phase = 1. - ((elapsed % 10.) / 5. - 1.).abs();
        let last = list.item_count().saturating_sub(1) as f32;
        list.scroll_to(ListOffset {
            item_ix: ((1. - phase) * last) as usize,
            offset_in_item: px(0.),
        });
        workspace.resize(
            width * (0.5 + 0.12 * (elapsed * std::f32::consts::TAU / 6.).sin()),
            width,
        );
    }
    pub fn tick(
        &mut self,
        mut now: Instant,
        workspace: &mut Workspace,
        list: &ListState,
        width: f32,
        w: &mut Window,
    ) -> Option<Sample> {
        if self.done {
            return None;
        }
        if !self.warmed && now.duration_since(self.start).as_secs() >= 3 {
            now = self.begin_capture(w)?;
        }
        if let Some(id) = FRAME.take() {
            eprintln!("capture-error,missing renderer hook or skipped submission,{id}");
            eprintln!(
                "Build with python3 qualify.py --manifest PATH and run the release executable directly."
            );
            CAPTURE.set(None);
            self.done = true;
            w.remove_window();
            return None;
        }
        with_capture(|capture| capture.poll());
        let seconds = if self.calibration { 10 } else { 300 };
        let elapsed = (now - self.start).as_secs_f32();
        // Keep animating past the scheduled end. The
        // reducer verifies actual coverage before accepting a trace.
        if elapsed >= (seconds + 2) as f32 {
            if elapsed < (seconds + 3) as f32 {
                w.request_animation_frame();
                return None;
            }
            self.finish_capture(seconds, w);
            return None;
        }
        Self::animate(elapsed, list, workspace, width);
        w.request_animation_frame();
        self.sample(now)
    }
    fn sample(&self, now: Instant) -> Option<Sample> {
        if !self.warmed {
            return None;
        }
        let id = self.times.borrow().len();
        if self.calibration && id == 120 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        CAPTURE.with_borrow(|capture| {
            if capture.is_some() {
                FRAME.set(Some(id));
            }
        });
        Some(Sample(now, self.times.clone()))
    }
}

/// Print the same report for the headless probe and the capture header.
/// A package-specific profile can enable assertions in just one crate.
pub fn report_build_info(desktop_debug: bool) -> bool {
    let debug = u8::from(desktop_debug || cfg!(debug_assertions));
    if Trace::requested("--build-info") {
        println!("build,debug_assertions={debug}");
        return true;
    }
    if Trace::requested("--trace") || Trace::requested("--calibrate") {
        eprintln!("build,debug_assertions={debug}");
    }
    false
}

// M0b tags ordinary live renders without running the M0a animation workload.
pub(super) fn live_frame(w: &mut Window, id: usize) {
    if id == 0 {
        let capture = presentation::Presentation::new(w).expect("presentation unavailable");
        CAPTURE.set(Some(capture));
        eprintln!("window=1 surface_generation=1");
    }
    if FRAME.replace(Some(id)).is_some() {
        eprintln!("capture-error,missing submission")
    }
    with_capture(|capture| {
        capture.poll();
        let before = aulora_sync::now();
        let native = capture.elapsed_ns();
        eprintln!("conversion,{id},{before},{native},{}", aulora_sync::now());
    });
}

pub(super) fn poll_live() {
    with_capture(|capture| capture.poll());
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn trace_records_paint() {
        let (mut view, shell) = crate::tests::shell();
        let times = Rc::new(RefCell::new(Vec::new()));
        view.update(|w, cx| {
            shell.update(cx, |shell, cx| {
                shell.trace = Some(Trace {
                    calibration: false,
                    long: true,
                    asked: u64::MAX,
                    warmed: true,
                    start: Instant::now(),
                    times: times.clone(),
                    done: false,
                });
                cx.notify();
            });
            w.refresh();
            w.draw(cx).clear(cx);
        });
        assert!(!times.borrow().is_empty());
        // The long trace looks for something as well.
        view.update(|_, cx| assert_eq!(shell.read(cx).find_query(DESIGN), Some("loop")));
        view.update(|_, cx| shell.update(cx, |shell, _| shell.trace = None));
    }
}
