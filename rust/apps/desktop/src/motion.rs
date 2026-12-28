//! Whether the operating system asks apps for less motion. Unknown means no.
use crate::Event;
use async_channel::Sender;

/// Looks now and reports the answer.
pub fn watch(events: &Sender<Event>) {
    let events = events.clone();
    let look = move || {
        // Fails only once the app is ending.
        let _ = events.try_send(Event::ReducedMotion(reduced()));
    };
    // D-Bus can be slow. The other systems answer at once.
    if cfg!(target_os = "linux") {
        let _ = std::thread::Builder::new()
            .name("motion".into())
            .spawn(look);
    } else {
        look();
    }
}

#[cfg(target_os = "macos")]
fn reduced() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(target_os = "windows")]
fn reduced() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    // A Win32 `BOOL`.
    let mut animate = 1_i32;
    // SAFETY: this query writes one `BOOL`, and `animate` outlives the call.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animate).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && animate == 0
}

/// GNOME's switch, which GTK apps follow, through the desktop portal. It asks
/// over D-Bus, so call it off the main thread.
#[cfg(target_os = "linux")]
fn reduced() -> bool {
    use zbus::zvariant::{OwnedValue, Value};
    let read = || -> zbus::Result<bool> {
        let connection = zbus::blocking::connection::Builder::session()?
            .method_timeout(std::time::Duration::from_secs(2))
            .build()?;
        let reply = connection.call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.gnome.desktop.interface", "enable-animations"),
        )?;
        let body = reply.body();
        let value: OwnedValue = body.deserialize()?;
        // `Read` wraps the setting in a second variant.
        let mut value: &Value<'_> = &value;
        while let Value::Value(inner) = value {
            value = inner;
        }
        Ok(matches!(value, Value::Bool(false)))
    };
    read().unwrap_or(false)
}
