//! What Android asks while it reads a picture. Unlike the other callbacks, this comes in the
//! thread that reads it.

use aulora_screens::pictures::shrink;
use std::cell::Cell;

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::android::{ImageDecoder, ImageInfo};

thread_local! {
    static MEASURED: Cell<Option<(jint, jint)>> = const { Cell::new(None) };
}

/// The whole size of the picture that this thread has read last, the right way up. Once.
pub fn measured() -> Option<(jint, jint)> {
    MEASURED.take()
}

/// Its size is known, and nothing of it is in memory yet. `side` is the longest that it needs,
/// which stands where other listeners have their session. `reading` is 1 if the app wants to
/// read its pixels, and not only to show them.
pub fn on_header_decoded<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    side: jlong,
    reading: jint,
    decoder: ImageDecoder<'local>,
    info: ImageInfo<'local>,
) -> Result<()> {
    let size = info.get_size(env)?;
    let size = (size.get_width(env)?, size.get_height(env)?);
    MEASURED.set(Some(size));
    if reading == 1 {
        // A value of `ImageDecoder`.
        const ALLOCATOR_SOFTWARE: jint = 1;
        decoder.set_allocator(env, ALLOCATOR_SOFTWARE)?;
    }
    let side = jint::try_from(side).unwrap_or(jint::MAX);
    match shrink(size, side) {
        Some((width, height)) => decoder.set_target_size(env, width, height),
        None => Ok(()),
    }
}
