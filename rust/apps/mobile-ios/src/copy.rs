//! Copying a message, from its long-press menu or a VoiceOver action. This only
//! ever writes to the clipboard, and only when one of them is chosen.
use std::ptr::{NonNull, null_mut};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString, ns_string};
use objc2_ui_kit::{
    UIAccessibilityAnnouncementNotification, UIAccessibilityCustomAction,
    UIAccessibilityPostNotification, UIAction, UIContextMenuConfiguration, UIImage, UIMenu,
    UIMenuElement, UIPasteboard,
};

/// The menu a long press opens. `body` is fixed here, so it's always the
/// message that was pressed.
pub fn menu(
    body: Retained<NSString>,
    mtm: MainThreadMarker,
) -> Retained<UIContextMenuConfiguration> {
    let provider = RcBlock::new(move |_: NonNull<NSArray<UIMenuElement>>| -> *mut UIMenu {
        let body = body.clone();
        let chosen = RcBlock::new(move |_: NonNull<UIAction>| copy(&body));
        let image = UIImage::systemImageNamed(ns_string!("doc.on.doc"));
        // SAFETY: a valid block, which UIKit copies.
        let action = unsafe {
            UIAction::actionWithTitle_image_identifier_handler(
                ns_string!("Copy"),
                image.as_deref(),
                None,
                RcBlock::as_ptr(&chosen),
                mtm,
            )
        };
        let items = NSArray::from_retained_slice(&[Retained::into_super(action)]);
        Retained::autorelease_ptr(UIMenu::menuWithChildren(&items, mtm))
    });
    // SAFETY: no identifier, a null preview provider, which previews the row
    // itself, and a valid block that returns an autoreleased menu. UIKit
    // copies the block.
    unsafe {
        UIContextMenuConfiguration::configurationWithIdentifier_previewProvider_actionProvider(
            None,
            null_mut(),
            RcBlock::as_ptr(&provider),
            mtm,
        )
    }
}

/// The same for VoiceOver, Switch Control and Full Keyboard Access, without
/// opening the menu.
pub fn action(
    body: Retained<NSString>,
    mtm: MainThreadMarker,
) -> Retained<UIAccessibilityCustomAction> {
    let chosen = RcBlock::new(move |_: NonNull<UIAccessibilityCustomAction>| {
        copy(&body);
        Bool::YES
    });
    // SAFETY: a valid block, which UIKit copies.
    unsafe {
        UIAccessibilityCustomAction::initWithName_actionHandler(
            UIAccessibilityCustomAction::alloc(mtm),
            ns_string!("Copy"),
            RcBlock::as_ptr(&chosen),
        )
    }
}

fn copy(body: &NSString) {
    // SAFETY: UIKit runs both actions on the main thread. The announcement is
    // a constant, posted with the string argument it expects.
    unsafe {
        UIPasteboard::generalPasteboard().setString(Some(body));
        UIAccessibilityPostNotification(
            UIAccessibilityAnnouncementNotification,
            Some(ns_string!("Message copied")),
        );
    }
}
