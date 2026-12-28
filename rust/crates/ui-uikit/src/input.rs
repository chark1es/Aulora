//! What a text field tells the keyboard and the password manager.
//!
//! `UITextField` has none of these properties itself. It passes them on to something inside
//! it, which `objc2` can't know: with its checks on, it ends the app because the class has no
//! such method. So they are only set here, after the field has said that it knows them, and
//! never with the methods of `UITextInputTraits`.
use std::mem::transmute;
use std::ops::Range;

use objc2::ffi::objc_msgSend;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{Encode, msg_send, sel};
use objc2_foundation::{NSInteger, NSRect, NSString};
use objc2_ui_kit::{
    UIKeyboardType, UIReturnKeyType, UITextAutocapitalizationType, UITextAutocorrectionType,
    UITextContentType, UITextField, UITextInput, UITextRange, UITextView,
};

fn knows(object: &AnyObject, what: Sel) -> bool {
    // SAFETY: every object has this method.
    let knows: bool = unsafe { msg_send![object, respondsToSelector: what] };
    if !knows {
        eprintln!("{} doesn’t know {what}", object.class());
    }
    knows
}

/// # Safety
///
/// `what` takes one value like `value`, and returns nothing.
unsafe fn set<T>(object: &AnyObject, what: Sel, value: T) {
    if knows(object, what) {
        // SAFETY: this is how a compiler calls such a method, and the caller knows the types.
        unsafe {
            let send = objc_msgSend as unsafe extern "C-unwind" fn();
            let send = transmute::<
                unsafe extern "C-unwind" fn(),
                unsafe extern "C-unwind" fn(&AnyObject, Sel, T),
            >(send);
            send(object, what, value);
        }
    }
}

/// # Safety
///
/// `what` takes nothing, and returns a number or a yes or no, of the type `T`.
unsafe fn get<T: Encode>(object: &AnyObject, what: Sel) -> Option<T> {
    knows(object, what).then(|| {
        // SAFETY: the same.
        unsafe {
            let send = objc_msgSend as unsafe extern "C-unwind" fn();
            let send = transmute::<
                unsafe extern "C-unwind" fn(),
                unsafe extern "C-unwind" fn(&AnyObject, Sel) -> T,
            >(send);
            send(object, what)
        }
    })
}

/// For every kind of field.
pub fn set_keyboard(field: &AnyObject, keyboard: UIKeyboardType) {
    // SAFETY: the type of the property.
    unsafe { set(field, sel!(setKeyboardType:), keyboard) }
}

pub fn keyboard(field: &UITextField) -> Option<UIKeyboardType> {
    // SAFETY: the type of the property.
    unsafe { get(field, sel!(keyboardType)) }
}

/// What a password manager may fill in.
pub fn set_content(field: &UITextField, content: Option<&UITextContentType>) {
    // SAFETY: the type of the property, which is copied.
    unsafe { set(field, sel!(setTextContentType:), content) }
}

/// Shows dots instead of the text.
pub fn set_secret(field: &UITextField, is_secret: bool) {
    // SAFETY: the type of the property.
    unsafe { set(field, sel!(setSecureTextEntry:), Bool::new(is_secret)) }
}

pub fn is_secret(field: &UITextField) -> Option<bool> {
    // SAFETY: the type of the property.
    unsafe { get::<Bool>(field, sel!(isSecureTextEntry)) }.map(Bool::as_bool)
}

pub fn set_correction(field: &UITextField, correction: UITextAutocorrectionType) {
    // SAFETY: the type of the property.
    unsafe { set(field, sel!(setAutocorrectionType:), correction) }
}

pub fn set_capitals(field: &UITextField, capitals: UITextAutocapitalizationType) {
    // SAFETY: the type of the property.
    unsafe { set(field, sel!(setAutocapitalizationType:), capitals) }
}

/// What the keyboard's last key says. For every kind of field.
pub fn set_return_key(field: &AnyObject, key: UIReturnKeyType) {
    // SAFETY: the type of the property.
    unsafe { set(field, sel!(setReturnKeyType:), key) }
}

/// Takes the text that a keyboard still composes as it is. For every kind of field.
pub fn end_composition(field: &AnyObject) {
    let what = sel!(unmarkText);
    if knows(field, what) {
        // SAFETY: the same as above. It takes nothing, and returns nothing.
        unsafe {
            let send = objc_msgSend as unsafe extern "C-unwind" fn();
            let send = transmute::<
                unsafe extern "C-unwind" fn(),
                unsafe extern "C-unwind" fn(&AnyObject, Sel),
            >(send);
            send(field, what);
        }
    }
}

/// Where the caret is, in UTF-16 units. Nothing if something is selected.
///
/// `UITextView` has a property for that too, but iOS 26 has replaced it, and its successor
/// isn't on older ones. This way works on all of them.
pub fn caret(field: &UITextView) -> Option<usize> {
    let selected = field.selectedTextRange()?;
    if !selected.isEmpty() {
        return None;
    }
    let start = field.beginningOfDocument();
    usize::try_from(field.offsetFromPosition_toPosition(&start, &selected.start())).ok()
}

/// Puts the caret there, if the text is that long.
pub fn set_caret(field: &UITextView, at: usize) {
    choose(field, at..at);
}

/// What is selected, or an empty part where the caret is, in UTF-16 units.
pub fn chosen(field: &UITextView) -> Option<Range<usize>> {
    let selected = field.selectedTextRange()?;
    let start = field.beginningOfDocument();
    let from = field.offsetFromPosition_toPosition(&start, &selected.start());
    let to = field.offsetFromPosition_toPosition(&start, &selected.end());
    Some(usize::try_from(from).ok()?..usize::try_from(to).ok()?)
}

/// Nothing if the text isn't that long.
fn part(field: &UITextView, part: Range<usize>) -> Option<Retained<UITextRange>> {
    let start = field.beginningOfDocument();
    let place = |at: usize| field.positionFromPosition_offset(&start, at as NSInteger);
    let (from, to) = place(part.start).zip(place(part.end))?;
    field.textRangeFromPosition_toPosition(&from, &to)
}

/// Selects that part, if the text is that long.
pub fn choose(field: &UITextView, chosen: Range<usize>) {
    if let Some(range) = part(field, chosen) {
        field.setSelectedTextRange(Some(&range));
    }
}

/// Puts these words in place of that part, as if someone had typed them.
pub fn replace(field: &UITextView, place: Range<usize>, with: &NSString) {
    if let Some(range) = part(field, place) {
        field.replaceRange_withText(&range, with);
    }
}

/// The text is another one, so what was changed before can't be taken back any more. It could
/// be about words that somebody else wrote since. False in the middle of a change, when UIKit
/// still notes it down: do it again later then.
pub fn forget_changes(field: &UITextView) -> bool {
    // SAFETY: what every responder has, an NSUndoManager or nothing, a number of it, and its
    // method.
    unsafe {
        let manager: Option<Retained<AnyObject>> = msg_send![field, undoManager];
        let Some(manager) = manager else { return true };
        let level: NSInteger = msg_send![&*manager, groupingLevel];
        if level == 0 {
            let () = msg_send![&*manager, removeAllActions];
        }
        level == 0
    }
}

/// Takes back the last change of the text, or makes it `again`. False if there is none. What a
/// keyboard still composes counts as typed first.
pub fn undo(field: &UITextView, again: bool) -> bool {
    end_composition(field);
    // SAFETY: what every responder has, an NSUndoManager or nothing, and its methods, which take
    // nothing.
    unsafe {
        let manager: Option<Retained<AnyObject>> = msg_send![field, undoManager];
        let Some(manager) = manager else { return false };
        let can: bool = if again {
            msg_send![&*manager, canRedo]
        } else {
            msg_send![&*manager, canUndo]
        };
        if can && again {
            let () = msg_send![&*manager, redo];
        } else if can {
            let () = msg_send![&*manager, undo];
        }
        can
    }
}

/// Where the caret is drawn, in the field.
pub fn caret_place(field: &UITextView) -> Option<NSRect> {
    let selected = field.selectedTextRange()?;
    Some(field.caretRectForPosition(&selected.end()))
}

/// Whether the keyboard still composes a word.
pub fn is_composing(field: &UITextView) -> bool {
    field.markedTextRange().is_some()
}
