//! What rows of any list have in common.

use jni::{Env, errors::Result, objects::JString, sys::jint};

use super::*;

/// Android requires a row, even from an adapter that is on its way out.
pub fn empty_row<'local>(env: &mut Env<'local>, parent: &ViewGroup) -> Result<View<'local>> {
    let parent: &View = parent.as_ref();
    let context = parent.get_context(env)?;
    let row = LinearLayout::new(env, &context)?;
    full_width(env, row.as_ref())?;
    Ok(row.into())
}

/// The list would shrink a row around its text otherwise.
pub fn full_width(env: &mut Env, row: &View) -> Result<()> {
    let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
    row.set_layout_params(env, &layout)
}

/// Makes a row a button, and says what a click and a long press on it do, for a screen
/// reader.
pub fn describe(env: &mut Env, row: &View, click: &str, hold: Option<&str>) -> Result<()> {
    let click = env.new_string(click)?;
    let hold = match hold {
        Some(hold) => env.new_string(hold)?,
        None => JString::null(),
    };
    let labels = Labels::new(env, &click, &hold)?;
    row.set_accessibility_delegate(env, &labels)
}

/// For text inside a row. Only the row takes touches and focus, and a screen reader
/// reads it as one item.
pub fn hide(env: &mut Env, text: &TextView) -> Result<()> {
    let text: &View = text.as_ref();
    text.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)
}

/// Sets the text of one of the views in a row.
pub fn put(env: &mut Env, row: &ViewGroup, child: jint, text: &str) -> Result<()> {
    let view = row.get_child_at(env, child)?;
    let view = env.cast_local::<TextView>(view)?;
    set_text(env, &view, text)
}
