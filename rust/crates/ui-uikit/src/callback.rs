//! Blocks that UIKit keeps, and that keep nothing of ours alive.
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::{MainThreadMarker, Message};
use objc2_foundation::NSString;
use objc2_ui_kit::{UIAction, UIImage};

/// Runs `act` with the object that it is for, if that is still there. UIKit holds a block
/// for as long as its button or menu, and that is often held by the object itself. With a
/// `Retained` in the block, neither would ever go.
pub fn weakly<T, F>(object: &T, act: F) -> impl Fn() + 'static + use<T, F>
where
    T: Message + 'static,
    F: Fn(&T) + 'static,
{
    let object = Weak::new(object);
    move || {
        if let Some(object) = object.load() {
            act(&object);
        }
    }
}

/// A button's or a menu's action. `symbol` is a name from SF Symbols. Make `run` with
/// [`weakly`] if it is about a screen.
pub fn action(
    title: &str,
    symbol: Option<&str>,
    run: impl Fn() + 'static,
    mtm: MainThreadMarker,
) -> Retained<UIAction> {
    let title = NSString::from_str(title);
    let image = symbol.and_then(|name| UIImage::systemImageNamed(&NSString::from_str(name)));
    let chosen = RcBlock::new(move |_: NonNull<UIAction>| run());
    // SAFETY: a valid block, which UIKit copies and calls on the main thread.
    unsafe {
        UIAction::actionWithTitle_image_identifier_handler(
            &title,
            image.as_deref(),
            None,
            RcBlock::as_ptr(&chosen),
            mtm,
        )
    }
}
