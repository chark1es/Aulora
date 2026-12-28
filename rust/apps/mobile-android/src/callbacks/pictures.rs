//! What Android asks while it reads a picture. Unlike the other callbacks, this comes in the
//! thread that reads it.

use aulora_screens::pictures::shrink;
use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::android::{ImageDecoder, ImageInfo};

/// Its size is known, and nothing of it is in memory yet. `side` is the longest that it needs,
/// which stands where other listeners have their session.
pub fn on_header_decoded<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    side: jlong,
    _: jint,
    decoder: ImageDecoder<'local>,
    info: ImageInfo<'local>,
) -> Result<()> {
    let size = info.get_size(env)?;
    let size = (size.get_width(env)?, size.get_height(env)?);
    let side = jint::try_from(side).unwrap_or(jint::MAX);
    match shrink(size, side) {
        Some((width, height)) => decoder.set_target_size(env, width, height),
        None => Ok(()),
    }
}
