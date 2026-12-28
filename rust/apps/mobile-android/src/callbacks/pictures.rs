//! What Android asks while it reads a picture. Unlike the other callbacks, this comes in the
//! thread that reads it.

use aulora_screens::pictures::{Reading, shrink};
use std::cell::Cell;

use jni::{
    Env,
    errors::{Error, Result},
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

/// For the listener, which only takes numbers.
pub fn code(reading: Reading) -> jint {
    match reading {
        Reading::Preview => 0,
        Reading::Whole => 1,
        Reading::Own => 2,
    }
}

fn reading_of(code: jint) -> Reading {
    match code {
        2 => Reading::Own,
        1 => Reading::Whole,
        _ => Reading::Preview,
    }
}

/// Its size is known, and nothing of it is in memory yet. `side` is the longest that it needs,
/// which stands where other listeners have their session. `reading` is what [`code`] made of it.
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
    let mime = info.get_mime_type(env)?;
    let is_jpeg = !mime.is_null() && mime.try_to_string(env)? == "image/jpeg";
    let shape = (size.0.unsigned_abs(), size.1.unsigned_abs());
    let reading = reading_of(reading);
    if !reading.allows(shape, is_jpeg) {
        // Nothing is read of it then, and it isn't shown.
        return Err(Error::NullPtr("a picture that this phone can read"));
    }
    MEASURED.set(Some(size));
    // The app reads the pixels of its own, and only shows the others.
    if reading == Reading::Own {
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
