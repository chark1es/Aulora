//! `WM_QUERYENDSESSION`, to which GPUI always says yes. One no is enough, so a
//! hidden window of our own gives it, with the reason that Windows then shows.
use super::Ends;
use crate::report;
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE,
            WM_QUERYENDSESSION, WNDCLASSW,
        },
    },
    core::w,
};

thread_local! {
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
}

unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_QUERYENDSESSION => {
            let ends = super::may_end();
            if ends != Ends::Now {
                say(window, ends);
            }
            LRESULT(isize::from(ends == Ends::Now))
        }
        // SAFETY: the arguments are passed on as they came.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Windows shows this beside the app's name while it waits.
fn say(window: HWND, ends: Ends) {
    let reason = if ends == Ends::Asks {
        w!("There are unsent messages, unfinished changes or a call.")
    } else {
        w!("Aulora is saving what you wrote.")
    };
    // SAFETY: the window lives as long as the app and belongs to this thread.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let _ = unsafe { ShutdownBlockReasonCreate(window, reason) };
}

/// The other reason counts from here on.
pub fn asks() {
    release(false);
    if let Some(window) = WINDOW.get() {
        say(window, Ends::Asks);
    }
}

/// Opens the window, which lives as long as the app. It has to be a top-level
/// one, since message-only windows aren't asked.
pub fn install() {
    if WINDOW.get().is_some() {
        return;
    }
    // SAFETY: the class and its name live as long as the program, and `answer`
    // has the signature of a window procedure.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let window = unsafe {
        GetModuleHandleW(None).and_then(|module| {
            let name = w!("AuloraSession");
            let class = WNDCLASSW {
                lpfnWndProc: Some(answer),
                hInstance: module.into(),
                lpszClassName: name,
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                name,
                w!("Aulora"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
        })
    };
    match window {
        Ok(window) => WINDOW.set(Some(window)),
        Err(error) => report(
            "session",
            format!("The end of the session won't ask first: {error}"),
        ),
    }
}

/// Windows goes on by itself once the app has ended.
pub fn release(_: bool) {
    if let Some(window) = WINDOW.get() {
        // SAFETY: the window lives as long as the app and belongs to this thread.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let _ = unsafe { ShutdownBlockReasonDestroy(window) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    #[test]
    fn the_hidden_window_answers_for_the_app() {
        super::super::reset();
        let (events, received) = async_channel::unbounded();
        super::super::watch(|| Ends::Asks, events);
        let window = WINDOW.get().unwrap();
        // SAFETY: the window belongs to this thread and is alive.
        let ask = || unsafe { SendMessageW(window, WM_QUERYENDSESSION, None, None) };
        assert_eq!(ask(), LRESULT(0));
        assert!(received.try_recv().is_ok());
        super::super::agree();
        assert_eq!(ask(), LRESULT(1));
    }
}
