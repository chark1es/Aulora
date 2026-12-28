//! Keeps an X error from ending the app.
//!
//! Xlib ends the process on every error that nobody handles, and libwebrtc
//! handles only some of its own. A window that closes while the windows are
//! listed is enough. So is a session without a window manager, where the
//! property that libwebrtc looks for has never existed.

use std::{
    ffi::{CStr, c_char, c_int, c_long, c_uchar, c_ulong, c_void},
    ptr,
    sync::OnceLock,
};

use libloading::Library;

use crate::share::ShareError;

type Id = c_ulong;

#[repr(C)]
struct ErrorEvent {
    kind: c_int,
    display: *mut c_void,
    resource: Id,
    serial: c_ulong,
    error: c_uchar,
    request: c_uchar,
    minor: c_uchar,
}

type Handler = unsafe extern "C" fn(*mut c_void, *mut ErrorEvent) -> c_int;
type GetProperty = unsafe extern "C" fn(
    *mut c_void,
    Id,
    Id,
    c_long,
    c_long,
    c_int,
    Id,
    *mut Id,
    *mut c_int,
    *mut c_ulong,
    *mut c_ulong,
    *mut *mut c_uchar,
) -> c_int;

/// The same library that libwebrtc loads, so the same error handler.
struct Xlib {
    open: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    close: unsafe extern "C" fn(*mut c_void) -> c_int,
    root: unsafe extern "C" fn(*mut c_void) -> Id,
    atom: unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> Id,
    property: GetProperty,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    set_handler: unsafe extern "C" fn(Option<Handler>) -> Option<Handler>,
    _library: Library,
}

impl Xlib {
    fn load() -> Result<Self, libloading::Error> {
        // SAFETY: libX11 has no unsound initialiser, and the fields have the
        // signatures of Xlib.h. The library is kept for as long as the pointers.
        unsafe {
            let library = Library::new("libX11.so.6")?;
            Ok(Self {
                open: function(&library, b"XOpenDisplay\0")?,
                close: function(&library, b"XCloseDisplay\0")?,
                root: function(&library, b"XDefaultRootWindow\0")?,
                atom: function(&library, b"XInternAtom\0")?,
                property: function(&library, b"XGetWindowProperty\0")?,
                free: function(&library, b"XFree\0")?,
                set_handler: function(&library, b"XSetErrorHandler\0")?,
                _library: library,
            })
        }
    }

    /// Replaces Xlib's own handler, which ends the process. Another part of the
    /// app that has already set one of its own keeps it.
    fn survive_errors(&self) {
        // SAFETY: the handler is a plain function that lives as long as the
        // process, and it calls nothing in Xlib, as Xlib requires.
        unsafe {
            let before = (self.set_handler)(None);
            let default = (self.set_handler)(Some(note));
            let address = |handler: Option<Handler>| handler.map(|handler| handler as usize);
            if address(before) != address(default) {
                (self.set_handler)(before);
            }
        }
    }
}

/// # Safety
/// `T` must be the type of the function, and must not outlive the library.
unsafe fn function<T: Copy>(library: &Library, name: &[u8]) -> Result<T, libloading::Error> {
    // SAFETY: up to the caller.
    unsafe { library.get::<T>(name).map(|function| *function) }
}

unsafe extern "C" fn note(_: *mut c_void, event: *mut ErrorEvent) -> c_int {
    // SAFETY: Xlib passes the event that it has just read.
    if let Some(event) = unsafe { event.as_ref() } {
        log::debug!("X11 error {} in request {}", event.error, event.request);
    }
    0
}

/// Must come before anything of libwebrtc's touches X11.
fn xlib() -> Result<&'static Xlib, ShareError> {
    static XLIB: OnceLock<Option<Xlib>> = OnceLock::new();
    XLIB.get_or_init(|| {
        let xlib = Xlib::load()
            .inspect_err(|error| log::warn!("X11 can't be loaded: {error}"))
            .ok()?;
        xlib.survive_errors();
        Some(xlib)
    })
    .as_ref()
    .ok_or_else(|| ShareError::Failed("there is no X11 here to share a screen from".into()))
}

/// From here on an X error is a line in the log.
pub(super) fn survive_errors() -> Result<(), ShareError> {
    xlib().map(|_| ())
}

struct Display {
    xlib: &'static Xlib,
    raw: *mut c_void,
}

impl Display {
    fn open() -> Result<Self, ShareError> {
        let xlib = xlib()?;
        // SAFETY: null means the display that the environment names.
        let raw = unsafe { (xlib.open)(ptr::null()) };
        if raw.is_null() {
            return Err(ShareError::Failed("the X11 display can't be opened".into()));
        }
        Ok(Self { xlib, raw })
    }

    /// 0 if nobody has used this name since the server started.
    fn atom(&self, name: &CStr) -> Id {
        // SAFETY: the display is open and the name ends in a zero.
        unsafe { (self.xlib.atom)(self.raw, name.as_ptr(), 1) }
    }

    /// The first value of a property that holds windows.
    fn window(&self, of: Id, property: Id) -> Option<Id> {
        /// XA_WINDOW in Xatom.h.
        const WINDOW: Id = 33;
        let (mut kind, mut format, mut count, mut rest) = (0, 0, 0, 0);
        let mut data = ptr::null_mut();
        // SAFETY: the display is open and every pointer is to a local. An error
        // goes to `note`, and leaves `data` null.
        unsafe {
            (self.xlib.property)(
                self.raw,
                of,
                property,
                0,
                1,
                0,
                WINDOW,
                &mut kind,
                &mut format,
                &mut count,
                &mut rest,
                &mut data,
            );
        }
        if data.is_null() {
            return None;
        }
        // SAFETY: Xlib returns 32-bit values as an array of `long`, which it
        // allocated and which is freed once.
        unsafe {
            let first = (kind == WINDOW && format == 32 && count > 0)
                .then(|| data.cast::<Id>().read_unaligned());
            (self.xlib.free)(data.cast());
            first
        }
    }

    /// A window manager that follows the desktop standard names a window of its
    /// own on the root, and that window names itself. Left over from one that
    /// has crashed, it doesn't.
    fn has_window_manager(&self) -> bool {
        let check = self.atom(c"_NET_SUPPORTING_WM_CHECK");
        // SAFETY: the display is open.
        let root = unsafe { (self.xlib.root)(self.raw) };
        check != 0
            && self
                .window(root, check)
                .is_some_and(|own| self.window(own, check) == Some(own))
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: opened in `open` and closed once.
        unsafe { (self.xlib.close)(self.raw) };
    }
}

/// Whether windows can be listed: libwebrtc finds them by the state that a
/// window manager writes on each. Old ones write it without following the
/// newer standard, so having it at all is enough.
pub(super) fn require_window_manager() -> Result<(), ShareError> {
    let display = Display::open()?;
    if display.has_window_manager() || display.atom(c"WM_STATE") != 0 {
        return Ok(());
    }
    Err(ShareError::Failed(
        "sharing needs a window manager, and this session has none".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs an X server"]
    fn x11_errors_do_not_end_the_process() {
        let display = Display::open().unwrap();
        // SAFETY: the display is open.
        let root = unsafe { (display.xlib.root)(display.raw) };
        // What libwebrtc asks without a window manager, and of a window that
        // has just closed.
        assert_eq!(display.window(root, 0), None);
        assert_eq!(display.window(1, 33), None);
        assert_eq!(display.window(root, 33), None, "and it still answers");
        assert!(display.has_window_manager());
    }
}
