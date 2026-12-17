//! Single fixed-rate window display. Metal and CACurrentMediaTime use host seconds.
use block2::RcBlock;
use objc2::{
    msg_send,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_metal::MTLDrawable;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::c_void, ptr::NonNull};

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}
pub struct Presentation {
    epoch: f64,
    period: u64,
}
impl Presentation {
    pub fn new(w: &gpui::Window) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: GPUI owns the live NSView. Query its window and NSScreen
        // synchronously on the main thread (macOS 12+).
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let view = handle.ns_view.cast::<AnyObject>().as_ref();
            let window: *mut AnyObject = msg_send![view, window];
            let screen: *mut AnyObject = msg_send![window.as_ref()?, screen];
            let screen = screen.as_ref()?;
            let min: f64 = msg_send![screen, minimumRefreshInterval];
            let max: f64 = msg_send![screen, maximumRefreshInterval];
            if !min.is_finite() || min <= 0. || min != max {
                eprintln!("capture-error,variable or invalid NSScreen refresh,{min},{max}");
                return None;
            }
            Some(Self {
                period: (1e9 * min).round() as u64,
                epoch: CACurrentMediaTime(),
            })
        }
    }
    pub fn elapsed_ns(&self) -> u64 {
        // SAFETY: Core Animation's monotonic clock takes no arguments.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        ((unsafe { CACurrentMediaTime() } - self.epoch) * 1e9).round() as u64
    }
    pub fn poll(&mut self) {}
}

type Drawable = ProtocolObject<dyn MTLDrawable>;

// SAFETY: the renderer passes its borrowed MTLDrawable before either
// presentation path. Metal copies the block, which captures only numbers.
#[unsafe(no_mangle)]
unsafe extern "C" fn aulora_drawable(drawable: *const c_void) {
    super::with_capture(|capture| {
        let Some(id) = super::FRAME.take() else {
            return;
        };
        let epoch = capture.epoch;
        let period = capture.period;
        let handler = RcBlock::new(move |d: NonNull<Drawable>| {
            // SAFETY: Metal lends this non-null drawable for the callback.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            let time = unsafe { d.as_ref() }.presentedTime();
            if time == 0. {
                eprintln!("discard,{id}");
            } else {
                let ns = ((time - epoch) * 1e9).round() as u64;
                eprintln!("present,{id},{ns},0,{period}");
            }
        });
        // SAFETY: Metal copies the live block for presentation feedback while the renderer lends the drawable.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { (*drawable.cast::<Drawable>()).addPresentedHandler(RcBlock::as_ptr(&handler)) };
        let ns = capture.elapsed_ns();
        eprintln!("submit,{id},{ns}");
    });
}
