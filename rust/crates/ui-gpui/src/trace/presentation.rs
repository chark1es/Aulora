//! Ask Wayland about the next commit on GPUI's surface. A frame callback
//! alone is a scheduling hint and cannot establish presentation.
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustix::time::{ClockId, clock_gettime};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation as wp, wp_presentation_feedback as feedback,
};

#[cfg(not(debug_assertions))]
pub type Presentation = Wayland;

// Xvfb exercises the debug submission hook without Wayland feedback.
#[cfg(debug_assertions)]
pub enum Presentation {
    Wayland(Box<Wayland>),
    X11(std::time::Instant),
}

#[cfg(debug_assertions)]
fn x11_smoke_enabled(value: Option<&std::ffi::OsStr>) -> bool {
    value == Some(std::ffi::OsStr::new("1"))
}

#[cfg(debug_assertions)]
impl Presentation {
    pub fn new(w: &gpui::Window) -> Option<Self> {
        if x11_smoke_enabled(std::env::var_os("AULORA_X11_SMOKE").as_deref())
            && matches!(
                w.display_handle().ok()?.as_raw(),
                RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)
            )
        {
            eprintln!("X11 debug submission smoke only");
            return Some(Self::X11(std::time::Instant::now()));
        }
        Wayland::new(w).map(Box::new).map(Self::Wayland)
    }
    pub fn elapsed_ns(&self) -> u64 {
        match self {
            Self::Wayland(w) => w.elapsed_ns(),
            Self::X11(start) => start.elapsed().as_nanos() as u64,
        }
    }
    pub fn poll(&mut self) {
        if let Self::Wayland(w) = self {
            w.poll()
        }
    }
    pub fn request(&self, id: usize) {
        match self {
            Self::Wayland(w) => w.request(id),
            Self::X11(_) => eprintln!("submit,{id},{}", self.elapsed_ns()),
        }
    }
}

pub struct Wayland {
    queue: EventQueue<Events>,
    protocol: wp::WpPresentation,
    surface: WlSurface,
    events: Events,
}
#[derive(Default)]
struct Events {
    clock: Option<ClockId>,
    epoch: u64,
    output: Option<u32>,
    identified: std::collections::HashSet<usize>,
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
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
impl Dispatch<wp::WpPresentation, ()> for Events {
    fn event(
        state: &mut Self,
        _: &wp::WpPresentation,
        event: wp::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp::Event::ClockId { clk_id } = event {
            state.clock = match clk_id {
                1 => Some(ClockId::Monotonic),
                4 => Some(ClockId::MonotonicRaw),
                _ => None,
            };
            eprintln!("presentation clock {clk_id}");
        }
    }
}
impl Dispatch<feedback::WpPresentationFeedback, usize> for Events {
    fn event(
        state: &mut Self,
        _: &feedback::WpPresentationFeedback,
        event: feedback::Event,
        id: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            feedback::Event::SyncOutput { output } => {
                let output = output.id().protocol_id();
                if *state.output.get_or_insert(output) != output {
                    eprintln!("capture-error,Wayland output changed,{id}");
                }
                if output != 0 {
                    state.identified.insert(*id);
                }
                eprintln!("output,{id},{output}");
            }
            feedback::Event::Presented {
                flags,
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                ..
            } => {
                let bits: u32 = flags.into();
                if bits & 7 != 7 {
                    eprintln!("capture-error,Wayland missing vsync or hardware flags,{id}");
                }
                if !state.identified.remove(id) {
                    eprintln!("capture-error,Wayland missing output,{id}");
                }
                eprintln!("flags,{id},{bits}");
                let sec = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                let seq = (u64::from(seq_hi) << 32) | u64::from(seq_lo);
                let ns = sec * 1_000_000_000 + u64::from(tv_nsec);
                eprintln!(
                    "present,{id},{},{seq},{refresh}",
                    ns.saturating_sub(state.epoch)
                );
            }
            feedback::Event::Discarded => eprintln!("discard,{id}"),
            _ => {}
        }
    }
}
impl Wayland {
    pub fn new(w: &gpui::Window) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = w.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(window) = HasWindowHandle::window_handle(w).ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: the Wayland handles are borrowed from this live GPUI window.
        // This guest queue belongs only to its root Shell and never escapes
        // to a worker. GPUI owns the connection for the app's lifetime.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let id =
            // SAFETY: The live GPUI Wayland window supplies a wl_surface on this thread.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) }
                .ok()?;
        let surface = WlSurface::from_id(&conn, id).ok()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&conn).ok()?;
        let Ok(protocol) = globals.bind::<wp::WpPresentation, _, _>(&queue.handle(), 2..=2, ())
        else {
            eprintln!("capture-error,wp_presentation v2 required");
            return None;
        };
        eprintln!("wp_presentation version {}", protocol.version());
        let mut events = Events::default();
        queue.roundtrip(&mut events).ok()?;
        let Some(clock) = events.clock else {
            eprintln!("capture-error,unsupported or missing Wayland clock ID");
            return None;
        };
        let now = clock_gettime(clock);
        events.epoch = now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64;
        Some(Self {
            queue,
            protocol,
            surface,
            events,
        })
    }
    pub fn elapsed_ns(&self) -> u64 {
        let now = clock_gettime(self.events.clock.unwrap());
        now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64 - self.events.epoch
    }
    pub fn poll(&mut self) {
        if let Err(err) = self.queue.dispatch_pending(&mut self.events) {
            eprintln!("capture-error,presentation queue,{err}");
        }
    }
    pub fn request(&self, id: usize) {
        eprintln!("submit,{id},{}", self.elapsed_ns());
        self.protocol
            .feedback(&self.surface, &self.queue.handle(), id);
    }
}
impl Drop for Wayland {
    fn drop(&mut self) {
        self.protocol.destroy();
    }
}

// Called by the qualification copy of gpui_renderer_wgpu just before queue.present.
#[unsafe(no_mangle)]
extern "C" fn aulora_wayland_submit() {
    super::with_capture(|capture| {
        if let Some(id) = super::FRAME.take() {
            capture.request(id);
        }
    });
}

#[cfg(all(test, debug_assertions))]
#[test]
fn x11_smoke_requires_explicit_opt_in() {
    assert!(x11_smoke_enabled(Some("1".as_ref())));
    assert!(!x11_smoke_enabled(None));
    for value in ["", "0", "true", "01", "1 "] {
        assert!(!x11_smoke_enabled(Some(value.as_ref())));
    }
}
