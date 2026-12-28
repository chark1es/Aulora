//! The mark on the app's button in the taskbar.

use crate::tray;
use ::windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Shell::{ITaskbarList3, TaskbarList},
            WindowsAndMessaging::{CreateIcon, DestroyIcon},
        },
    },
    core::HSTRING,
};
use aulora_client_notices::Badge;
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const SIZE: u32 = 16;

/// Puts it on one window, or takes it away. It has words, for those who don't see it.
pub fn mark(window: &Window, badge: Badge) {
    let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
    let Ok(RawWindowHandle::Win32(handle)) = handle else {
        return;
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let words = tray::waiting(badge);
    // SAFETY: the window is there, since the caller is using it. The bits have the size that
    // is given with them. The taskbar keeps a copy of the icon, so it can go afterwards.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        let list: ::windows::core::Result<ITaskbarList3> =
            CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER);
        let Ok(list) = list else { return };
        let icon = words.is_some().then(|| {
            let colors = tray::spot(SIZE, badge);
            // Nothing is masked: the colors say how opaque each point is.
            let mask = vec![0_u8; (SIZE * SIZE / 8) as usize];
            let size = SIZE as i32;
            CreateIcon(None, size, size, 1, 32, mask.as_ptr(), colors.as_ptr())
        });
        let icon = icon.and_then(Result::ok);
        let words = HSTRING::from(words.unwrap_or_default());
        let _ = list.SetOverlayIcon(window, icon.unwrap_or_default(), &words);
        if let Some(icon) = icon {
            let _ = DestroyIcon(icon);
        }
    }
}
