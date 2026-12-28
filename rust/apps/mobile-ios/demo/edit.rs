//! Editing one of your own sent messages, in a sheet over its chat. The text
//! stays in here until Save, so the chat's draft and reply are never involved.
use std::cell::OnceCell;

use aulora_tokens as tokens;
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSRange, NSString, ns_string};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIAccessibilityAnnouncementNotification,
    UIAccessibilityPostNotification, UIBarButtonItem, UIBarButtonSystemItem,
    UIContentSizeCategoryAdjusting, UIFont, UIFontTextStyleBody, UIScrollViewDelegate, UITextInput,
    UITextView, UITextViewDelegate, UIViewController,
};

use crate::app::navigation;
use crate::chat::ChatController;
use crate::header;
use aulora_ui_uikit::theme::{color, string};

/// The longest message you can type, in UTF-16 units.
pub const LIMIT: usize = 4000;

struct Views {
    text: Retained<UITextView>,
    save: Retained<UIBarButtonItem>,
}

struct EditIvars {
    /// The chat that opened this, which knows its own conversation. Weak, so
    /// an editor that outlives it has nothing to save into.
    chat: Weak<ChatController>,
    row: usize,
    /// The whole message as it was, with any quote. Save replaces only this.
    original: String,
    views: OnceCell<Views>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraEditController"]
    #[ivars = EditIvars]
    struct EditController;

    impl EditController {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            self.views().text.becomeFirstResponder();
        }

        #[unsafe(method(auloraCancelEdit))]
        fn cancel(&self) {
            self.close();
        }

        #[unsafe(method(auloraSaveEdit))]
        fn save(&self) {
            let EditIvars {
                chat,
                row,
                original,
                ..
            } = self.ivars();
            let text = &self.views().text;
            // Finishes any composition in progress, which can change the text.
            text.unmarkText();
            self.update_save();
            let replacement = text.text().to_string();
            if replacement.trim().is_empty() {
                return;
            }
            let saved = replacement == *original
                || chat
                    .load()
                    .is_some_and(|chat| chat.replace_sent(*row, original, replacement));
            if saved {
                self.close();
                return;
            }
            // Keeps the text here, where it can still be copied.
            let problem = ns_string!("Couldn’t save. Copy your text first.");
            self.navigationItem().setPrompt(Some(problem));
            // SAFETY: a constant, posted with the string argument it expects.
            unsafe {
                UIAccessibilityPostNotification(
                    UIAccessibilityAnnouncementNotification,
                    Some(problem),
                );
            }
        }
    }

    unsafe impl NSObjectProtocol for EditController {}
    unsafe impl UIScrollViewDelegate for EditController {}

    unsafe impl UITextViewDelegate for EditController {
        /// A sent reply can be over the limit once its quote is added. It keeps
        /// its full length, but can't grow.
        #[unsafe(method(textView:shouldChangeTextInRange:replacementText:))]
        fn allow_edit(&self, view: &UITextView, range: NSRange, replacement: &NSString) -> bool {
            let original = self.ivars().original.encode_utf16().count();
            fits(view, range, replacement, LIMIT.max(original))
        }

        #[unsafe(method(textViewDidChange:))]
        fn text_changed(&self, _: &UITextView) {
            self.update_save();
        }
    }
);

/// Opens the editor on message `row` of `chat`, which reads `original`.
pub fn show(chat: &ChatController, row: usize, original: String) {
    let mtm = chat.mtm();
    let this = EditController::alloc(mtm).set_ivars(EditIvars {
        chat: Weak::new(chat),
        row,
        original,
        views: OnceCell::new(),
    });
    // SAFETY: UIViewController's plain initializer.
    let editor: Retained<EditController> = unsafe { msg_send![super(this), init] };
    let sheet = navigation(&editor, mtm);
    // Swiping the sheet down would lose the edit without asking.
    sheet.setModalInPresentation(true);
    chat.presentViewController_animated_completion(&sheet, true, None);
}

/// Whether an edit keeps `view` within `limit` UTF-16 units, the unit UIKit
/// reports ranges in. One that doesn't add any is always allowed.
pub fn fits(view: &UITextView, range: NSRange, replacement: &NSString, limit: usize) -> bool {
    let len = view.text().len_utf16();
    let added = replacement.len_utf16();
    added <= range.length || len.saturating_sub(range.length).saturating_add(added) <= limit
}

impl EditController {
    fn views(&self) -> &Views {
        self.ivars().views.get().expect("viewDidLoad ran")
    }

    fn build(&self) {
        let mtm = self.mtm();
        let item = self.navigationItem();
        header::show(&item, "Edit message", mtm);
        let button = |kind: UIBarButtonSystemItem, action: Sel| {
            // SAFETY: both actions exist above and take no arguments. The
            // target is held weakly.
            unsafe {
                UIBarButtonItem::initWithBarButtonSystemItem_target_action(
                    mtm.alloc(),
                    kind,
                    Some(self),
                    Some(action),
                )
            }
        };
        let cancel = button(UIBarButtonSystemItem::Cancel, sel!(auloraCancelEdit));
        let save = button(UIBarButtonSystemItem::Save, sel!(auloraSaveEdit));
        item.setLeftBarButtonItem(Some(&cancel));
        item.setRightBarButtonItem(Some(&save));

        let text = UITextView::new(mtm);
        // SAFETY: a constant on every supported iOS.
        let body = unsafe { UIFontTextStyleBody };
        text.setFont(Some(&UIFont::preferredFontForTextStyle(body)));
        text.setAdjustsFontForContentSizeCategory(true);
        text.setTextColor(Some(&color(|p| p.text)));
        text.setBackgroundColor(Some(&color(|p| p.surface_1)));
        text.setAccessibilityLabel(Some(ns_string!("Message")), mtm);
        text.setText(Some(&string(&self.ivars().original)));
        // SAFETY: the delegate is held weakly, and this controller owns it.
        unsafe { text.setDelegate(Some(ProtocolObject::from_ref(self))) };

        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        text.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(&text);
        let safe = root.safeAreaLayoutGuide();
        let keyboard = root.keyboardLayoutGuide();
        let edge = f64::from(tokens::space(3));
        let constraints = [
            text.topAnchor().constraintEqualToAnchor(&safe.topAnchor()),
            text.leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), edge),
            text.trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -edge),
            text.bottomAnchor()
                .constraintEqualToAnchor(&keyboard.topAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints), mtm);

        let views = Views { text, save };
        assert!(
            self.ivars().views.set(views).is_ok(),
            "viewDidLoad runs once"
        );
        self.update_save();
    }

    /// Save needs text that isn't blank and isn't what's already there.
    fn update_save(&self) {
        let Views { text, save } = self.views();
        let text = text.text().to_string();
        save.setEnabled(!text.trim().is_empty() && text != self.ivars().original);
    }

    /// Returns to the chat, with VoiceOver on the message.
    fn close(&self) {
        // A second tap while the sheet slides away has nothing left to save.
        self.views().save.setEnabled(false);
        let (chat, row) = (self.ivars().chat.clone(), self.ivars().row);
        let closed = RcBlock::new(move || {
            if let Some(chat) = chat.load() {
                chat.focus_voice_over_on_message(row);
            }
        });
        self.dismissViewControllerAnimated_completion(true, Some(&closed));
    }
}
