//! Clicks, long presses, typing and layout.

use jni::{
    Env,
    errors::Result,
    objects::{JCharSequence, JClass},
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{View, WindowInsets},
    session,
    widgets::{BACK_BUTTON, fit, to_string},
};

pub fn on_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    button: View<'local>,
) -> Result<()> {
    let Some((session, shown)) = session::current(id, screen) else {
        return Ok(());
    };
    match button.get_id(env)? {
        BACK_BUTTON => shown.back(env, &session),
        control => shown.click(env, &session, control, &button),
    }
}

/// A long press, or a screen reader's name for one.
pub fn on_long_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    view: View<'local>,
) -> Result<jboolean> {
    match session::current(id, screen) {
        Some((session, shown)) => shown.hold(env, &session, &view),
        None => Ok(false),
    }
}

pub fn on_text_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    text: JCharSequence<'local>,
) -> Result<()> {
    let Some((session, shown)) = session::current(id, screen) else {
        return Ok(());
    };
    let text = to_string(env, &text)?;
    shown.text_changed(env, &session, text)
}

/// Runs after each layout.
pub fn on_global_layout<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    match session::current(id, screen) {
        Some((session, shown)) => shown.laid_out(env, &session),
        None => Ok(()),
    }
}

/// The system bars or the keyboard moved.
pub fn on_apply_window_insets<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    insets: WindowInsets<'local>,
) -> Result<WindowInsets<'local>> {
    match session::current(id, screen) {
        Some((session, shown)) => {
            fit(env, &session, shown.root(), &insets)?;
            WindowInsets::consumed(env)
        }
        None => Ok(insets),
    }
}

/// Work that an earlier callback put off.
pub fn run<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    match session::current(id, screen) {
        Some((session, shown)) => shown.later(env, &session),
        None => Ok(()),
    }
}
