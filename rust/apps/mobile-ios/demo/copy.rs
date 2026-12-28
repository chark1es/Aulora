//! What a message offers besides replying: Copy, and Edit on your own. Both are
//! in its long-press menu and its VoiceOver actions. Copying only ever writes to
//! the clipboard, and only when it's chosen.
use std::ptr::{NonNull, null_mut};
use std::rc::Rc;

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

pub type Run = Rc<dyn Fn()>;

struct Choice {
    name: &'static NSString,
    symbol: &'static NSString,
    run: Run,
}

/// `body` is fixed here, so Copy always copies the message that was pressed.
fn choices(body: Retained<NSString>, edit: Option<Run>) -> Vec<Choice> {
    let copy = Choice {
        name: ns_string!("Copy"),
        symbol: ns_string!("doc.on.doc"),
        run: Rc::new(move || copy(&body)),
    };
    let edit = edit.map(|run| Choice {
        name: ns_string!("Edit"),
        symbol: ns_string!("pencil"),
        run,
    });
    std::iter::once(copy).chain(edit).collect()
}

/// The menu a long press opens. It has Edit if `edit` is given.
pub fn menu(
    body: Retained<NSString>,
    edit: Option<Run>,
    mtm: MainThreadMarker,
) -> Retained<UIContextMenuConfiguration> {
    let choices = choices(body, edit);
    let provider = RcBlock::new(move |_: NonNull<NSArray<UIMenuElement>>| -> *mut UIMenu {
        let item = |choice: &Choice| -> Retained<UIMenuElement> {
            let run = choice.run.clone();
            let chosen = RcBlock::new(move |_: NonNull<UIAction>| run());
            let image = UIImage::systemImageNamed(choice.symbol);
            // SAFETY: a valid block, which UIKit copies.
            let action = unsafe {
                UIAction::actionWithTitle_image_identifier_handler(
                    choice.name,
                    image.as_deref(),
                    None,
                    RcBlock::as_ptr(&chosen),
                    mtm,
                )
            };
            Retained::into_super(action)
        };
        let items: Vec<_> = choices.iter().map(item).collect();
        let items = NSArray::from_retained_slice(&items);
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
pub fn actions(
    body: Retained<NSString>,
    edit: Option<Run>,
    mtm: MainThreadMarker,
) -> Retained<NSArray<UIAccessibilityCustomAction>> {
    let action = |Choice { name, run, .. }: Choice| {
        let chosen = RcBlock::new(move |_: NonNull<UIAccessibilityCustomAction>| {
            run();
            Bool::YES
        });
        // SAFETY: a valid block, which UIKit copies.
        unsafe {
            UIAccessibilityCustomAction::initWithName_actionHandler(
                UIAccessibilityCustomAction::alloc(mtm),
                name,
                RcBlock::as_ptr(&chosen),
            )
        }
    };
    let actions: Vec<_> = choices(body, edit).into_iter().map(action).collect();
    NSArray::from_retained_slice(&actions)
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
