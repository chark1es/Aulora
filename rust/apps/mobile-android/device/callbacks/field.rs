//! An activity with one plain text field, set up like the app's message field. What
//! Android keeps for it shows what any text field costs.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::android::{Activity, Bundle, Context, EditText, FieldActivity, TextView, View};

/// Text, several lines, capital letters at the start of a sentence, and no
/// full-screen editor. As in `composer.rs`.
const MESSAGE_INPUT: jint = 0x1 | 0x2_0000 | 0x4000;
const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000;

/// Keeps no reference, so there is nothing here to leak.
pub fn on_create<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    activity: FieldActivity<'local>,
    _: Bundle<'local>,
) -> Result<()> {
    let activity: &Activity = activity.as_ref();
    let context: &Context = activity.as_ref();
    let field = EditText::new(env, context)?;
    let text: &TextView = field.as_ref();
    text.set_input_type(env, MESSAGE_INPUT)?;
    text.set_ime_options(env, IME_OPTIONS)?;
    let draft = env.new_string("draft")?;
    text.set_text(env, &draft)?;
    let view: &View = field.as_ref();
    activity.set_content_view(env, view)?;
    view.request_focus(env)?;
    Ok(())
}
