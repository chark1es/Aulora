//! For the tests of whole windows: what an input method does, which GPUI can't play there.

use std::cell::RefCell;

use gpui::{App, Entity, EntityInputHandler as _, Focusable as _, WeakEntity, Window};

use crate::input::TextInput;

thread_local! {
    static FIELDS: RefCell<Vec<WeakEntity<TextInput>>> = const { RefCell::new(vec![]) };
}

pub(crate) fn made(field: &Entity<TextInput>) {
    FIELDS.with_borrow_mut(|all| all.push(field.downgrade()));
}

/// Shows this unfinished word in the field that has the keyboard, in place of the one before.
/// Without one, the word is chosen as it stands there.
///
/// # Panics
///
/// If no field has the keyboard.
pub fn compose(word: Option<&str>, w: &mut Window, cx: &mut App) {
    let all: Vec<_> =
        FIELDS.with_borrow(|all| all.iter().filter_map(WeakEntity::upgrade).collect());
    let here = all
        .into_iter()
        .find(|field| field.focus_handle(cx).is_focused(w));
    here.expect("a field with the keyboard")
        .update(cx, |field, cx| match word {
            Some(word) => field.replace_and_mark_text_in_range(None, word, None, w, cx),
            None => field.unmark_text(w, cx),
        });
}
