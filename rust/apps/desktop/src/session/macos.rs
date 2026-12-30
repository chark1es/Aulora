//! `applicationShouldTerminate:`, which GPUI's delegate doesn't have. AppKit
//! asks it for Quit in the Dock, logging out and shutting down.
use super::Ends;
use crate::report;
use objc2::{
    class,
    ffi::class_addMethod,
    msg_send,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use std::cell::Cell;

type ShouldTerminate = extern "C-unwind" fn(*const AnyObject, Sel, *mut AnyObject) -> usize;

thread_local! {
    /// AppKit waits for `replyToApplicationShouldTerminate:`.
    static LATER: Cell<bool> = const { Cell::new(false) };
}

/// `NSTerminateNow` is 1, `NSTerminateCancel` is 0 and `NSTerminateLater` is 2. Cancelling also
/// stops a logout, and macOS says which app did it. Later doesn't, and the app goes on running until
/// it replies.
extern "C-unwind" fn should_terminate(_: *const AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    match super::may_end() {
        Ends::Now => 1,
        Ends::Asks => 0,
        Ends::AfterSaving => {
            LATER.set(true);
            2
        }
    }
}

/// Replies if AppKit waits for that. It takes the answer along when it runs again, so nothing ends
/// in here.
pub fn release(ends: bool) {
    if !LATER.replace(false) {
        return;
    }
    // SAFETY: this is the main thread, which the system has asked on, and the method takes one BOOL.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if let Some(app) = app.as_ref() {
            let () = msg_send![app, replyToApplicationShouldTerminate: ends];
        }
    }
}

/// AppKit leaves its wait, and the logout is off, as if the app had asked at once. While it waits it
/// runs only what belongs to a modal panel, and nobody promises that our windows get anything then. It
/// also gives up after two minutes. The app still ends by itself once somebody has agreed.
pub fn asks() {
    release(false);
}

/// Call this before the app runs, since AppKit looks only once at what its
/// delegate can do.
pub fn install() {
    let class = AnyClass::get(c"GPUIApplicationDelegate");
    let added = class.is_some_and(|class| {
        // SAFETY: the function takes and returns what the encoding says: an
        // `NSUInteger` for the object itself, the selector and the sender.
        // Adding a method to a registered class is allowed, and nothing calls
        // it before the app runs.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let method = std::mem::transmute::<ShouldTerminate, Imp>(should_terminate);
            class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(applicationShouldTerminate:),
                method,
                c"Q@:@".as_ptr(),
            )
            .as_bool()
        }
    });
    if !added {
        report("session", "Quit from the Dock won't ask first".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delegate_answers_for_the_app() {
        super::super::reset();
        install();
        let class = AnyClass::get(c"GPUIApplicationDelegate").unwrap();
        let method = class.instance_method(sel!(applicationShouldTerminate:));
        assert!(method.is_some());
        let null = std::ptr::null_mut::<AnyObject>();
        let ask = || should_terminate(null, sel!(applicationShouldTerminate:), null);
        assert_eq!(ask(), 1);
        let (events, _received) = async_channel::unbounded();
        super::super::watch(|| Ends::Asks, events.clone());
        assert_eq!(ask(), 0);
        super::super::watch(|| Ends::AfterSaving, events);
        assert_eq!(ask(), 2);
        // Nothing here has asked AppKit to end, so it gets no reply either.
        assert!(LATER.replace(false));
    }
}
