//! Clicks, long presses, typing and layout.

use jni::{
    Env,
    errors::Result,
    objects::{JCharSequence, JClass, JObject},
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{ClipData, View, WindowInsets},
    diagnostics, host, older,
    widgets::{BACK_BUTTON, LINE_BUTTON, fit, to_string},
};

pub fn on_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    button: View<'local>,
) -> Result<()> {
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(());
    };
    let pressed = button.get_id(env)?;
    host.act(|| match pressed {
        over if host::OVER_BUTTONS.contains(&over) => host.press_over(env, over),
        BACK_BUTTON => shown.back(env, &host),
        LINE_BUTTON => shown.line_pressed(env, &host),
        control => shown.click(env, &host, control, &button),
    })
}

/// A long press, or a screen reader's name for one.
pub fn on_long_click<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    view: View<'local>,
) -> Result<jboolean> {
    match host::current(id, screen) {
        Some((host, shown)) => host.act(|| shown.hold(env, &host, &view)),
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
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(());
    };
    diagnostics::timed(|| {
        let text = to_string(env, &text)?;
        shown.text_changed(env, &host, text)
    })
}

/// Somebody pastes or drops something, or chose a picture on their keyboard.
pub fn handed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    clip: ClipData<'local>,
    leave: JObject<'local>,
) -> Result<jboolean> {
    match host::current(id, screen) {
        Some((host, shown)) => host.act(|| shown.handed(env, &clip, &leave)),
        None => Ok(false),
    }
}

/// Runs after each layout.
pub fn on_global_layout<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    match host::current(id, screen) {
        Some((host, shown)) => shown.laid_out(env, &host),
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
    match host::current(id, screen) {
        Some((host, shown)) => {
            fit(env, &host, shown.root(), shown.room(&host.style), &insets)?;
            older::consumed(env, &insets)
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
    match host::current(id, screen) {
        Some((_, shown)) => diagnostics::timed(|| shown.later(env)),
        None => Ok(()),
    }
}
