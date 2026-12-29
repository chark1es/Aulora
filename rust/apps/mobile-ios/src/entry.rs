//! The field for a message. It is UIKit's own, and also takes files that someone pastes.
use std::cell::Cell;

use aulora_screens::chat::Room;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{UIPasteboard, UITextView};

use crate::app;
use crate::pick::{self, Goal};

pub struct EntryIvars {
    room: Room,
    /// Whether someone can add files here.
    takes_files: Cell<bool>,
}

define_class!(
    // SAFETY: UITextView can be subclassed. The overrides call super for everything that isn't
    // a file, and no Drop here.
    #[unsafe(super(UITextView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraEntry"]
    #[ivars = EntryIvars]
    pub struct Entry;

    impl Entry {
        /// UIKit asks this for its menu. Without the override, "Paste" is missing if there is
        /// only a file.
        #[unsafe(method(canPerformAction:withSender:))]
        fn can(&self, action: Sel, sender: Option<&AnyObject>) -> bool {
            (action == sel!(paste:) && self.finds_files()) || {
                // SAFETY: matches UIResponder's declaration, with the arguments that came.
                unsafe { msg_send![super(self), canPerformAction: action, withSender: sender] }
            }
        }

        #[unsafe(method(paste:))]
        fn paste(&self, sender: Option<&AnyObject>) {
            let mut found = Vec::new();
            if self.finds_files() {
                // SAFETY: the main thread asks. iOS lets the app read this without a question,
                // because someone chose "Paste".
                let all = unsafe { UIPasteboard::generalPasteboard().itemProviders() };
                found = all.to_vec();
                found.retain(|one| pick::kind(one).is_some());
            }
            if !found.is_empty() {
                app::photos(&Goal::Message(self.ivars().room.clone()), found);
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

    /// Whether someone can add files here now.
    pub fn takes_files(&self) -> bool {
        self.ivars().takes_files.get()
    }

    /// Something with words is pasted as words, even if it has a picture too, as it is when
    /// someone copies from a page. Beside a picture there can be its address, and a copied file
    /// has one on the phone.
    fn finds_files(&self) -> bool {
        // SAFETY: the main thread asks, and none of these reads what is there, so that iOS
        // doesn't ask anybody for permission.
        self.takes_files()
            && unsafe {
                let board = UIPasteboard::generalPasteboard();
                let file = NSArray::from_retained_slice(&[NSString::from_str(pick::FILE_URL)]);
                let is_file = || board.containsPasteboardTypes(&file);
                let is_other = || is_file() || (board.numberOfItems() > 0 && !board.hasURLs());
                !board.hasStrings() && !board.hasColors() && (board.hasImages() || is_other())
            }
    }
}
