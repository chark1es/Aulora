//! What VoiceOver says when something changes. It ignores all of this while it is off.
use objc2::MainThreadMarker;
use objc2_foundation::NSString;
use objc2_ui_kit::{
    UIAccessibilityAnnouncementNotification, UIAccessibilityLayoutChangedNotification,
    UIAccessibilityPostNotification, UIAccessibilityScreenChangedNotification, UIView,
};

/// Says something once, such as why a sign-in failed. The focus stays where it is.
pub fn say(text: &str, _: MainThreadMarker) {
    // SAFETY: a constant on every iOS, with the string that it expects, on the main thread.
    unsafe {
        UIAccessibilityPostNotification(
            UIAccessibilityAnnouncementNotification,
            Some(&NSString::from_str(text)),
        );
    }
}

/// Parts of the screen came or went. A cell remembers what is in it, and would still offer the
/// buttons that are gone. The focus stays where it is.
pub fn parts_changed(_: MainThreadMarker) {
    // SAFETY: a constant on every iOS, and it may come without anything, on the main thread.
    unsafe { UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification, None) };
}

/// Another screen is shown, and UIKit doesn't know it by itself. The focus goes to `first`.
pub fn screen_changed(first: &UIView) {
    // SAFETY: a constant on every iOS, with the view that it expects. The view says that this
    // is the main thread.
    unsafe {
        UIAccessibilityPostNotification(UIAccessibilityScreenChangedNotification, Some(first));
    }
}
