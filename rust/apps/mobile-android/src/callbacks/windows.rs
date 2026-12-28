//! Android says when there is a window for a picture of a call, and when it is gone, and when it has
//! ended a recording of the screen. On the main thread, which never waits here for whoever draws or
//! records.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::{android::SurfaceHolder, app, canvas::Window, screen};

/// `tile` stands where other listeners have their session, and `view` where they have their
/// screen.
pub fn surface_created<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    tile: jlong,
    view: jint,
    holder: SurfaceHolder<'local>,
) -> Result<()> {
    let surface = holder.get_surface(env)?;
    if let Some(drawn) = app::running().and_then(|app| app.drawn(tile))
        && let Some(window) = Window::of(env, &surface)
    {
        drawn.place.give(view, window);
    }
    Ok(())
}

pub fn surface_destroyed<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    tile: jlong,
    view: jint,
) -> Result<()> {
    if let Some(drawn) = app::running().and_then(|app| app.drawn(tile)) {
        drawn.place.take_away(view);
    }
    Ok(())
}

/// `number` is that of the recording.
pub fn on_stop<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    number: jlong,
    _: jint,
) -> Result<()> {
    screen::ended(number);
    Ok(())
}
