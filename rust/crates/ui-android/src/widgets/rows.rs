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

/// What a screen reader takes a row for. The last three are on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Nothing happens on a tap.
    Text,
    Button,
    Tick(bool),
    Switch(bool),
    /// One out of several.
    One(bool),
}

impl Role {
    /// The class that Android knows it by, and whether it is on. -1 is for what can't be.
    fn parts(self) -> (&'static str, jint) {
        match self {
            Self::Text => ("android.view.ViewGroup", -1),
            Self::Button => ("android.widget.Button", -1),
            Self::Tick(is_on) => ("android.widget.CheckBox", is_on.into()),
            Self::Switch(is_on) => ("android.widget.Switch", is_on.into()),
            Self::One(is_on) => ("android.widget.RadioButton", is_on.into()),
        }
    }
}

/// Makes a row a button, and says what a click and a long press on it do, for a screen
/// reader.
pub fn describe(env: &mut Env, row: &View, click: &str, hold: Option<&str>) -> Result<()> {
    describe_as(env, row, Role::Button, Some(click), hold)
}

/// The same for a row that is something else.
pub fn describe_as(
    env: &mut Env,
    row: &View,
    role: Role,
    click: Option<&str>,
    hold: Option<&str>,
) -> Result<()> {
    let (kind, checked) = role.parts();
    let kind = env.new_string(kind)?;
    let click = words(env, click)?;
    let hold = words(env, hold)?;
    let labels = Labels::new(env, &kind, checked, &click, &hold)?;
    row.set_accessibility_delegate(env, &labels)
}

fn words<'local>(env: &mut Env<'local>, words: Option<&str>) -> Result<JString<'local>> {
    match words {
        Some(words) => env.new_string(words),
        None => Ok(JString::null()),
    }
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
