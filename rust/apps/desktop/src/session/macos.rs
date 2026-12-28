//! `applicationShouldTerminate:`, which GPUI's delegate doesn't have. AppKit
//! asks it for Quit in the Dock, logging out and shutting down.
use crate::report;
use objc2::{
    ffi::class_addMethod,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};

type ShouldTerminate = extern "C-unwind" fn(*const AnyObject, Sel, *mut AnyObject) -> usize;

/// `NSTerminateNow` is 1 and `NSTerminateCancel` is 0. Cancelling also stops a
/// logout, and macOS says which app did it.
extern "C-unwind" fn should_terminate(_: *const AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    usize::from(super::may_end())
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
        super::super::watch(|| true, events);
        assert_eq!(ask(), 0);
    }
}
