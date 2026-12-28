//! What VoiceOver says when something changes. It ignores all of this while it is off.
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    NSObjectUIAccessibility, UIAccessibilityAnnouncementNotification,
    UIAccessibilityLayoutChangedNotification, UIAccessibilityPostNotification,
    UIAccessibilityScreenChangedNotification, UIView,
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

/// Gives a cell the parts that a screen reader finds in it, in this order. UIKit makes that list
/// only once by itself: it would go on to offer buttons that are gone, and never the new ones.
/// So call it again whenever parts come or go, and then [`parts_changed`].
pub fn parts_are(cell: &UIView, parts: &[&UIView]) {
    let parts: Vec<&AnyObject> = parts
        .iter()
        .map(|part| {
            let part: &AnyObject = part;
            part
        })
        .collect();
    let parts = NSArray::from_slice(&parts);
    // SAFETY: a property of every object, which takes a list of objects. The view says that this
    // is the main thread.
    let () = unsafe { msg_send![cell, setAccessibilityElements: &*parts] };
}

/// Whether a table has anything to read. If iOS looks into one without rows, it remembers that, and
/// never finds those that come later, although everybody sees them. So a screen reader leaves the
/// table out while it is empty. Call it whenever rows came or went, once the table knows of them.
pub fn has_rows(table: &UIView, has: bool, mtm: MainThreadMarker) {
    if table.accessibilityElementsHidden(mtm) != has {
        return;
    }
    if has {
        // The rows have to be there before anybody looks.
        table.layoutIfNeeded();
    }
    table.setAccessibilityElementsHidden(!has, mtm);
    if has && table.window().is_some() {
        parts_changed(mtm);
    }
}

/// Parts of the screen came or went. The focus stays where it is.
pub fn parts_changed(_: MainThreadMarker) {
    // SAFETY: a constant on every iOS, and it may come without anything, on the main thread.
    unsafe { UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification, None) };
}

/// Another screen is shown, and UIKit doesn't know it by itself. The focus goes to `first`.
///
/// The view that is named here is one that iOS looks into at once, by all that its log shows. A
/// table without rows, or whose rows aren't laid out yet, stays empty for it then: see
/// [`has_rows`]. So the rows get their places first, and an empty table isn't named.
pub fn screen_changed(first: &UIView) {
    // Before that, UIKit says it by itself once there is a window.
    let Some(window) = first.window() else {
        return;
    };
    window.layoutIfNeeded();
    let is_out = first.accessibilityElementsHidden(first.mtm());
    let first: &AnyObject = first;
    let first = (!is_out).then_some(first);
    // SAFETY: a constant on every iOS, with the view that it expects, or none for whatever iOS
    // finds first. The view says that this is the main thread.
    unsafe {
        UIAccessibilityPostNotification(UIAccessibilityScreenChangedNotification, first);
    }
}
