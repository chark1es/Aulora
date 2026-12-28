//! For a computer that can't draw a window, for example without a graphics driver. The app can't
//! say so in a window of its own, so it asks the system to, and ends.
use gpui::App;
use std::cell::Cell;

const TITLE: &str = "Aulora can’t open a window";
const WORDS: &str = if cfg!(target_os = "linux") {
    "This computer has no working graphics driver for it. Install one for Vulkan or OpenGL, such \
     as mesa-vulkan-drivers on Debian and Ubuntu, and start Aulora again."
} else {
    "This computer has no working graphics driver for it. Update the driver, and start Aulora \
     again."
};

thread_local! {
    /// A window has opened, or this has been said.
    static KNOWN: Cell<bool> = const { Cell::new(false) };
}

/// A window has opened, so this computer can draw.
pub fn opened() {
    KNOWN.set(true);
}

/// A window couldn't be opened. If none ever could, this says so and ends the app, and returns
/// true. Otherwise it would go on in the tray, or nowhere, and nobody would know why.
pub fn give_up(cx: &mut App) -> bool {
    if KNOWN.replace(true) {
        return false;
    }
    eprintln!("{TITLE}. {WORDS}");
    // It can wait for the desktop's bus, or for an answer.
    let tells = cx.background_executor().spawn(async { tell() });
    cx.spawn(async move |cx| {
        tells.await;
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}

#[cfg(all(target_os = "linux", not(test)))]
fn tell() {
    use std::{collections::HashMap, time::Duration};
    use zbus::{blocking::connection::Builder, zvariant::Value};
    const NOTICES: &str = "org.freedesktop.Notifications";
    let sent = Builder::session().and_then(|bus| {
        let bus = bus.method_timeout(Duration::from_secs(5)).build()?;
        let hints = HashMap::from([("urgency", Value::U8(2))]);
        let actions: [&str; 0] = [];
        // The last number leaves it to the desktop how long it stays.
        let notice = (
            "Aulora",
            0_u32,
            crate::APP_ID,
            TITLE,
            WORDS,
            &actions[..],
            hints,
            -1_i32,
        );
        bus.call_method(
            Some(NOTICES),
            "/org/freedesktop/Notifications",
            Some(NOTICES),
            "Notify",
            &notice,
        )
    });
    if let Err(error) = sent {
        eprintln!("The desktop couldn’t show that: {error}");
    }
}

#[cfg(all(target_os = "windows", not(test)))]
fn tell() {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        core::HSTRING,
    };
    let (words, title) = (HSTRING::from(WORDS), HSTRING::from(TITLE));
    // SAFETY: both texts live until somebody has answered.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe { MessageBoxW(None, &words, &title, MB_OK | MB_ICONERROR) };
}

/// Every Mac that the app can be installed on can draw. Tests bother nobody.
#[cfg(any(test, not(any(target_os = "linux", target_os = "windows"))))]
fn tell() {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn only_a_computer_that_never_drew_a_window_is_told_so(cx: &mut TestAppContext) {
        KNOWN.set(false);
        assert!(cx.update(give_up));
        // Several windows come back after a start, and it says so once.
        assert!(!cx.update(give_up));
        cx.run_until_parked();
        KNOWN.set(false);
        opened();
        // Then it is this one window, and the others stay.
        assert!(!cx.update(give_up));
    }
}
