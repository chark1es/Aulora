//! Brings an open window to the front on Wayland with the activation token that
//! another start of the app was given, such as by the browser whose link was
//! clicked. GPUI 0.3 takes such a token only for its first window.
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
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

/// False if the window isn't on Wayland or the compositor doesn't know the
/// protocol. Whether it then raises the window is up to the compositor.
pub fn activate_with(token: &str, w: &Window) -> bool {
    pass_on(token, w).is_some()
}

fn pass_on(token: &str, w: &Window) -> Option<()> {
    let RawDisplayHandle::Wayland(display) = w.display_handle().ok()?.as_raw() else {
        return None;
    };
    let RawWindowHandle::Wayland(window) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    // SAFETY: GPUI owns the connection for the app's lifetime and the window for
    // this call. This guest queue ends with the call.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    // SAFETY: the window's own `wl_surface`, which outlives this call.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) };
    let surface = WlSurface::from_id(&connection, id.ok()?).ok()?;
    let (globals, queue) = registry_queue_init::<Quiet>(&connection).ok()?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    activation.activate(token.to_owned(), &surface);
    activation.destroy();
    connection.flush().ok()
}
