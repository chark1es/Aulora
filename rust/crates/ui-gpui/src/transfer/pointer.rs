//! Where the pointer is, seen from any window. GPUI gives a window's place
//! only within its display on macOS and not how the displays are arranged, so
//! AppKit has to say it.
use gpui::{Pixels, Point, Window, point, px};
use objc2::{
    encode::{Encode, Encoding},
    msg_send,
    runtime::AnyObject,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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
