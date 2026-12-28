//! Brings an open window to the front on Wayland with the activation token that
//! another start of the app was given, such as by the browser whose link was
//! clicked. GPUI 0.3 takes such a token only for its first window.
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{cell::RefCell, ffi::c_void, mem::ManuallyDrop};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

/// Neither of the two has news that matters here.
struct Quiet;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Quiet {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<XdgActivationV1, ()> for Quiet {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// What stays bound for as long as GPUI's connection does. The compositor keeps
/// a registry for ever, so there must be only one, and asking for it waits for
/// an answer.
struct Bound {
    connection: Connection,
    queue: EventQueue<Quiet>,
    /// `None` if the compositor doesn't know the protocol.
    activation: Option<XdgActivationV1>,
}

thread_local! {
    // By the address of the display. Never dropped: at the end of the app its
    // connection can be gone before this thread's own variables are.
    static BOUND: RefCell<Vec<(usize, ManuallyDrop<Option<Bound>>)>> =
        const { RefCell::new(Vec::new()) };
}

/// False if the window isn't on Wayland or the compositor doesn't know the
/// protocol. Whether it then raises the window is up to the compositor.
pub fn activate_with(token: &str, w: &Window) -> bool {
    pass_on(token, w).is_some()
}

fn bind(display: *mut c_void) -> Option<Bound> {
    // SAFETY: GPUI owns the connection for the app's lifetime. This guest queue
    // is only used on GPUI's own thread.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let (globals, queue) = registry_queue_init::<Quiet>(&connection).ok()?;
    let activation = globals.bind(&queue.handle(), 1..=1, ()).ok();
    Some(Bound {
        connection,
        queue,
        activation,
    })
}

fn pass_on(token: &str, w: &Window) -> Option<()> {
    let RawDisplayHandle::Wayland(display) = w.display_handle().ok()?.as_raw() else {
        return None;
    };
    let RawWindowHandle::Wayland(window) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let display = display.display.as_ptr();
    BOUND.with_borrow_mut(|all| {
        let known = all.iter().position(|(known, _)| *known == display.addr());
        let at = known.unwrap_or_else(|| {
            all.push((display.addr(), ManuallyDrop::new(bind(display))));
            all.len() - 1
        });
        let bound = all[at].1.as_mut()?;
        // Outputs that come and go are told here too, and nobody else reads that.
        let _ = bound.queue.dispatch_pending(&mut Quiet);
        let activation = bound.activation.as_ref()?;
        // SAFETY: the window's own `wl_surface`, which outlives this call.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) };
        let surface = WlSurface::from_id(&bound.connection, id.ok()?).ok()?;
        activation.activate(token.to_owned(), &surface);
        bound.connection.flush().ok()
    })
}
