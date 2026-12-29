//! Pieces that screens share. Nothing here knows about any feature.

mod back;
mod float;
mod frame;
mod list;
mod page;
mod rich;
mod rows;
mod style;

pub use back::Back;
pub use float::Floating;
pub(crate) use frame::fit;
pub use frame::{BACK_BUTTON, Frame, Heading, LINE_BUTTON};
pub use list::{List, Place};
pub use page::Page;
pub use rich::{Look, Mark, set_rich_text};
pub use rows::{Role, describe, describe_as, empty_row, full_width, hide, put};
pub use style::{Style, TARGET};

use aulora_tokens::Color;
use jni::{
    Env,
    errors::Result,
    jni_sig, jni_str,
    objects::{JCharSequence, JIntArray, JObjectArray, JString},
    refs::Reference as _,
    sys::{jfloat, jint},
};

use crate::{android::*, diagnostics};

// Values of public constants in the Android SDK.
pub const MATCH_PARENT: jint = -1;
pub const WRAP_CONTENT: jint = -2;
pub const VERTICAL: jint = 1;
const VISIBLE: jint = 0;
const GONE: jint = 8;
pub const GRAVITY_CENTER_VERTICAL: jint = 0x10;
pub const GRAVITY_BOTTOM: jint = 0x50;
pub const IMPORTANT_FOR_ACCESSIBILITY_NO: jint = 2;
const ACCESSIBILITY_LIVE_REGION_POLITE: jint = 1;
const INPUT_METHOD_SERVICE: &str = "input_method";

pub fn argb(color: Color) -> jint {
    (0xff00_0000 | color.0) as jint
}

pub fn show_if(env: &mut Env, view: &View, visible: bool) -> Result<()> {
    view.set_visibility(env, if visible { VISIBLE } else { GONE })
}

/// How far a view is from the left and from the top of the window.
pub fn place_of(env: &mut Env, view: &View) -> Result<(jint, jint)> {
    let place = JIntArray::new(env, 2)?;
    view.get_location_in_window(env, &place)?;
    let mut left_and_top = [0; 2];
    place.get_region(env, 0, &mut left_and_top)?;
    Ok(left_and_top.into())
}

/// Has a screen reader say `text`.
pub fn say(env: &mut Env, view: &View, text: &str) -> Result<()> {
    let text = env.new_string(text)?;
    view.announce_for_accessibility(env, &text)
}

/// A sentence that Android shows over whatever is there for a few seconds, and has read out.
pub fn toast(env: &mut Env, context: &Context, text: &str) -> Result<()> {
    const LENGTH_LONG: jint = 1;
    let text = env.new_string(text)?;
    Toast::make_text(env, context, &text, LENGTH_LONG)?.show(env)
}

/// Only since Android 11. See [`crate::older::name_with_state`].
pub(crate) fn set_state(env: &mut Env, view: &View, state: &str) -> Result<()> {
    let state = env.new_string(state)?;
    view.set_state_description(env, &state)
}

/// Has a screen reader read `view` whenever its text changes.
pub fn announce_changes(env: &mut Env, view: &View) -> Result<()> {
    view.set_accessibility_live_region(env, ACCESSIBILITY_LIVE_REGION_POLITE)
}

/// What a screen reader calls `view`, when its text isn't enough.
pub fn name(env: &mut Env, view: &View, name: &str) -> Result<()> {
    let name = env.new_string(name)?;
    view.set_content_description(env, &name)
}

pub fn add<'any>(
    env: &mut Env,
    parent: &LinearLayout,
    child: impl AsRef<View<'any>>,
    width: jint,
    height: jint,
    weight: jfloat,
) -> Result<()> {
    let layout = LinearLayoutParams::new(env, width, height, weight)?;
    let parent: &ViewGroup = parent.as_ref();
    parent.add_view(env, child.as_ref(), &layout)
}

/// Shows `drawable` in `list` while every one of `states` holds.
pub fn add_state(
    env: &mut Env,
    list: &StateListDrawable,
    states: &[jint],
    drawable: &Drawable,
) -> Result<()> {
    let array = JIntArray::new(env, states.len())?;
    array.set_region(env, 0, states)?;
    list.add_state(env, &array, drawable)
}

/// Android's touch feedback over `content`, in a faint `color`. It stays inside
/// `mask`, or inside `content` when that is null.
pub fn ripple<'local>(
    env: &mut Env<'local>,
    color: Color,
    content: &Drawable,
    mask: &Drawable,
) -> Result<RippleDrawable<'local>> {
    let color = ColorStateList::value_of(env, (0x3300_0000 | color.0) as jint)?;
    RippleDrawable::new(env, &color, content, mask)
}

/// Shows `new` in place of `old`, and moves to its `field`.
pub fn swap(env: &mut Env, old: &View, new: &View, field: &View) -> Result<()> {
    show_if(env, new, true)?;
    // Before the field or button that has focus disappears.
    field.request_focus(env)?;
    show_if(env, old, false)
}

pub fn show_keyboard(env: &mut Env, context: &Context, field: &View) -> Result<()> {
    let name = env.new_string(INPUT_METHOD_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    env.cast_local::<InputMethodManager>(service)?
        .show_soft_input(env, field, 0)?;
    Ok(())
}

/// Where the cursor is in a field that has the focus, or what is selected there. It is
/// counted as Android counts, and the two are the same without a selection.
pub fn cursor(env: &mut Env, field: &EditText) -> Result<Option<(jint, jint)>> {
    let view: &View = field.as_ref();
    if !view.is_focused(env)? {
        return Ok(None);
    }
    let text: &TextView = field.as_ref();
    let (start, end) = (text.get_selection_start(env)?, text.get_selection_end(env)?);
    // Android says -1 without a cursor.
    Ok((start >= 0 && end >= 0).then_some((start, end)))
}

/// Puts the focus and the cursor back. The text may have changed since.
pub fn restore_cursor(env: &mut Env, field: &EditText, (start, end): (jint, jint)) -> Result<()> {
    let view: &View = field.as_ref();
    view.request_focus(env)?;
    let length = units(&text_of(env, field.as_ref())?);
    let (start, end) = (start.clamp(0, length), end.clamp(0, length));
    field.select(env, start, end)?;
    diagnostics::caret_at(start);
    Ok(())
}

/// The length of `text` as Android counts it.
pub fn units(text: &str) -> jint {
    text.encode_utf16().count() as jint
}

pub fn limit(env: &mut Env, field: &TextView, max: jint) -> Result<()> {
    let limit = LengthFilter::new(env, max)?;
    let filters = JObjectArray::<InputFilter>::new(env, 1, &limit)?;
    field.set_filters(env, &filters)
}

pub fn set_text(env: &mut Env, view: &TextView, text: &str) -> Result<()> {
    let text = env.new_string(text)?;
    view.set_text(env, &text)
}

pub fn to_string(env: &mut Env, text: &JCharSequence) -> Result<String> {
    // The field holds a Spannable. Java's own toString copies its characters.
    let text = env
        .call_method(text, jni_str!("toString"), jni_sig!(() -> JString), &[])?
        .l()?;
    env.cast_local::<JString>(text)?.try_to_string(env)
}

/// The text of a field, including any that a keyboard is still composing.
pub fn text_of(env: &mut Env, field: &TextView) -> Result<String> {
    let text = field.get_text(env)?;
    to_string(env, &text)
}
