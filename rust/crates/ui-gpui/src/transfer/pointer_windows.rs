//! Which display the pointer is on. GPUI gives each display's bounds in its
//! own scale and not the scale, so a position can't be looked up in them.
use gpui::DisplayId;
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
    UI::WindowsAndMessaging::GetCursorPos,
};

pub(super) fn display() -> Option<DisplayId> {
    let mut at = POINT::default();
    // SAFETY: the position is written to a local, and the second call only
    // looks up which display that is on.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let monitor = unsafe {
        GetCursorPos(&raw mut at).ok()?;
        MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST)
    };
    // The number that GPUI uses as well.
    (!monitor.is_invalid()).then(|| DisplayId::new(monitor.0 as u64))
}
