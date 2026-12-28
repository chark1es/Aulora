//! The field for a message. It is UIKit's own, and also takes pictures that someone pastes.
use std::cell::Cell;

use aulora_screens::chat::Room;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_ui_kit::{UIPasteboard, UITextView};

use crate::app;
use crate::pick::Goal;

pub struct EntryIvars {
    room: Room,
    /// Whether someone can add files here.
    takes_files: Cell<bool>,
}

define_class!(
    // SAFETY: UITextView can be subclassed. The overrides call super for everything that isn't
    // a picture, and no Drop here.
    #[unsafe(super(UITextView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraEntry"]
    #[ivars = EntryIvars]
    pub struct Entry;

    impl Entry {
        /// UIKit asks this for its menu. Without the override, "Paste" is missing if there is
        /// only a picture.
        #[unsafe(method(canPerformAction:withSender:))]
        fn can(&self, action: Sel, sender: Option<&AnyObject>) -> bool {
            (action == sel!(paste:) && self.finds_picture()) || {
                // SAFETY: matches UIResponder's declaration, with the arguments that came.
                unsafe { msg_send![super(self), canPerformAction: action, withSender: sender] }
            }
        }

        #[unsafe(method(paste:))]
        fn paste(&self, sender: Option<&AnyObject>) {
            if self.finds_picture() {
                // SAFETY: the main thread asks. iOS lets the app read this without a question,
                // because someone chose "Paste".
                let found = unsafe { UIPasteboard::generalPasteboard().itemProviders() };
                let goal = Goal::Message(self.ivars().room.clone());
                app::photos(&goal, found.to_vec());
            } else {
                // SAFETY: matches UIResponder's declaration, with the argument that came.
                let _: () = unsafe { msg_send![super(self), paste: sender] };
            }
        }
    }

    unsafe impl NSObjectProtocol for Entry {}
);

impl Entry {
    pub fn new(room: &Room, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(EntryIvars {
            room: room.clone(),
            takes_files: Cell::new(false),
        });
        // SAFETY: UIView's plain initializer.
        unsafe { msg_send![super(this), init] }
    }

    pub fn take_files(&self, takes: bool) {
        self.ivars().takes_files.set(takes);
    }

    /// Something with words is pasted as words, even if it has a picture too, as it is when
    /// someone copies from a page.
    fn finds_picture(&self) -> bool {
        // SAFETY: the main thread asks, and neither reads what is there.
        self.ivars().takes_files.get()
            && unsafe {
                let board = UIPasteboard::generalPasteboard();
                board.hasImages() && !board.hasStrings()
            }
    }
}
