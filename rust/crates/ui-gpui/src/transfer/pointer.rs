//! Where the pointer is, seen from any window. GPUI gives a window's place
//! only within its display on macOS and not how the displays are arranged, so
//! AppKit has to say it.
use gpui::{DisplayId, Pixels, Point, Window, point, px};
use objc2::{
    encode::{Encode, Encoding},
    msg_send,
    runtime::AnyObject,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;

#[repr(C)]
struct Place {
    x: f64,
    y: f64,
}
// SAFETY: `Place` has the layout of `CGPoint` on 64-bit systems, which are the
// only ones the app is built for.
// nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
unsafe impl Encode for Place {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreate(source: *const c_void) -> *const c_void;
    fn CGEventGetLocation(event: *const c_void) -> Place;
    fn CGGetDisplaysWithPoint(at: Place, room: u32, displays: *mut u32, count: *mut u32) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

/// The display that the pointer is on.
pub(super) fn display() -> Option<DisplayId> {
    let (mut display, mut count) = (0, 0);
    // SAFETY: these are plain C calls. The event is ours and is released once,
    // and the two results have room for one display.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let failed = unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let at = CGEventGetLocation(event);
        CFRelease(event);
        CGGetDisplaysWithPoint(at, 1, &raw mut display, &raw mut count)
    };
    // The number that GPUI uses as well.
    (failed == 0 && count == 1).then(|| DisplayId::new(u64::from(display)))
}

/// The pointer in the window's own coordinates, also when it is on another
/// display. `None` for the windows of the tests.
pub(super) fn seen_from(w: &Window) -> Option<Point<Pixels>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    // SAFETY: GPUI owns the live NSView. Both queries are synchronous and on
    // the main thread, where all of the interface runs.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let place: Place = unsafe {
        let view = handle.ns_view.cast::<AnyObject>().as_ref();
        let window: *mut AnyObject = msg_send![view, window];
        msg_send![window.as_ref()?, mouseLocationOutsideOfEventStream]
    };
    // AppKit counts from the bottom left corner.
    let height = w.viewport_size().height;
    Some(point(px(place.x as f32), height - px(place.y as f32)))
}
