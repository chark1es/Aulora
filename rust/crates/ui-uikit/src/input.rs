//! What a text field tells the keyboard and the password manager.
//!
//! `UITextField` has none of these properties itself. It passes them on to something inside
//! it, which `objc2` can't know: with its checks on, it ends the app because the class has no
//! such method. So they are only set here, after the field has said that it knows them, and
//! never with the methods of `UITextInputTraits`.
use std::mem::transmute;

use objc2::ffi::objc_msgSend;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{Encode, msg_send, sel};
use objc2_foundation::NSInteger;
use objc2_ui_kit::{
    UIKeyboardType, UIReturnKeyType, UITextAutocapitalizationType, UITextAutocorrectionType,
    UITextContentType, UITextField, UITextInput, UITextView,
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

pub fn set_keyboard(field: &UITextField, keyboard: UIKeyboardType) {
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

/// What the keyboard's last key says.
pub fn set_return_key(field: &UITextField, key: UIReturnKeyType) {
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
    let start = field.beginningOfDocument();
    let place = field.positionFromPosition_offset(&start, at as NSInteger);
    let range = place.and_then(|place| field.textRangeFromPosition_toPosition(&place, &place));
    if let Some(range) = range {
        field.setSelectedTextRange(Some(&range));
    }
}
