//! Back, from a button or a gesture. Android 14 and later report the gesture
//! while it is under way, and the screen shrinks a little with it.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jfloat, jint, jlong},
};

use crate::{
    android::{BackEvent, View},
    diagnostics, session,
};

/// How much smaller the screen is at the end of the gesture.
const SHRINK: jfloat = 0.1;

fn scale(env: &mut Env, root: &View, scale: jfloat) -> Result<()> {
    root.set_scale_x(env, scale)?;
    root.set_scale_y(env, scale)
}

pub fn on_back_started<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: jint,
) -> Result<()> {
    diagnostics::count(|counts| &counts.back_started);
    Ok(())
}

pub fn on_back_progressed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    event: BackEvent<'local>,
) -> Result<()> {
    diagnostics::count(|counts| &counts.back_moved);
    let Some((_, shown)) = session::current(id, screen) else {
        return Ok(());
    };
    let progress = event.get_progress(env)?;
    scale(env, shown.root(), 1. - SHRINK * progress)
}

pub fn on_back_cancelled<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    diagnostics::count(|counts| &counts.back_cancelled);
    match session::current(id, screen) {
        Some((_, shown)) => scale(env, shown.root(), 1.),
        None => Ok(()),
    }
}

pub fn on_back_invoked<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    let Some((session, shown)) = session::current(id, screen) else {
        return Ok(());
    };
    diagnostics::count(|counts| &counts.back_taken);
    // Ending an edit or a search keeps the screen.
    scale(env, shown.root(), 1.)?;
    shown.back(env, &session)
}
