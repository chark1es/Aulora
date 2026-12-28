//! Text size. Everything is designed at 100% and drawn larger or smaller
//! together, so text never outgrows the control around it. At 200% the
//! workspace folds panes and the directory as a window of half the width does.
use super::*;
use std::cell::Cell;

/// The sizes on offer, in percent. WCAG 1.4.4 asks for at least 200.
pub const TEXT_SIZES: [u16; 9] = [80, 90, 100, 110, 125, 150, 175, 200, 250];
/// The limits once the operating system's own text size is multiplied in.
pub const MIN_TEXT: f32 = 0.8;
pub const MAX_TEXT: f32 = 3.;

thread_local! {
    // The interface runs on one thread and every window shares the setting.
    static ZOOM: Cell<f32> = const { Cell::new(1.) };
}

/// Draws every window at `percent` of the design, times the text size that
/// the operating system asks for.
pub fn set_text_size(percent: u16, cx: &mut App) {
    let zoom = effective(percent, cx.text_scale_factor());
    if ZOOM.replace(zoom) != zoom {
        cx.refresh_windows();
    }
}

fn effective(percent: u16, system: f32) -> f32 {
    let system = if system.is_finite() && system > 0. {
        system
    } else {
        1.
    };
    (f32::from(percent) / 100. * system).clamp(MIN_TEXT, MAX_TEXT)
}

pub(super) fn zoom() -> f32 {
    ZOOM.get()
}
/// Design units in pixels. Measured lengths are in pixels already.
pub(super) fn d(units: f32) -> Pixels {
    px(units * zoom())
}
/// What GPUI's own spacing helpers, such as `gap_2`, count in.
pub(super) fn rem() -> Pixels {
    d(16.)
}

/// The next size up or down from `percent`, or the same at either end.
pub(super) fn step(percent: u16, larger: bool) -> u16 {
    let mut sizes = TEXT_SIZES.into_iter();
    let next = if larger {
        sizes.find(|size| *size > percent)
    } else {
        sizes.rfind(|size| *size < percent)
    };
    next.unwrap_or(percent)
}

#[cfg(test)]
#[core::prelude::v1::test]
fn steps_stay_on_the_offered_sizes_and_within_limits() {
    assert_eq!(step(100, true), 110);
    assert_eq!(step(100, false), 90);
    assert_eq!(step(80, false), 80);
    assert_eq!(step(250, true), 250);
    assert_eq!(step(130, true), 150);
    assert_eq!(effective(100, 1.), 1.);
    assert_eq!(effective(200, 1.25), 2.5);
    assert_eq!(effective(250, 3.), MAX_TEXT);
    assert_eq!(effective(80, 0.5), MIN_TEXT);
    assert_eq!(effective(150, f32::NAN), 1.5);
}
