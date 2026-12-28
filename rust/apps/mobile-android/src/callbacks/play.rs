//! What Android's player asks about the file that it plays, in threads of its own, and the captions
//! that it finds in there, on the main thread. The number of the file stands where other listeners
//! have their session.

use jni::{
    Env,
    errors::Result,
    objects::{JByteArray, JClass},
    refs::Reference as _,
    sys::{jbyte, jint, jlong},
};

use crate::{android::TimedText, play};

/// It isn't known, or there is nothing more. Values of `MediaDataSource`.
const UNKNOWN: jlong = -1;
const END: jint = -1;
/// Android never asks for as much at once.
const MOST: usize = 1024 * 1024;

pub fn get_size<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    file: jlong,
    _: jint,
) -> Result<jlong> {
    let size = play::reader(file).map(|reader| reader.size());
    Ok(size.map_or(UNKNOWN, |size| size.try_into().unwrap_or(UNKNOWN)))
}

/// Waits for a part that isn't here yet.
#[allow(clippy::too_many_arguments, reason = "Android asks for all of this")]
pub fn read_at<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    file: jlong,
    _: jint,
    position: jlong,
    buffer: JByteArray<'local>,
    offset: jint,
    size: jint,
) -> Result<jint> {
    let (Ok(at), Ok(size)) = (u64::try_from(position), usize::try_from(size)) else {
        return Ok(END);
    };
    if size == 0 {
        return Ok(0);
    }
    let Some(reader) = play::reader(file) else {
        return Ok(END);
    };
    let mut bytes = vec![0_u8; size.min(MOST)];
    // The player goes when the rest never comes, so nobody takes this for the end of the film.
    let count = reader.fill(at, &mut bytes).unwrap_or_default();
    if count == 0 {
        return Ok(END);
    }
    let bytes: Vec<jbyte> = bytes[..count]
        .iter()
        .map(|byte| byte.cast_signed())
        .collect();
    buffer.set_region(env, offset, &bytes)?;
    Ok(count as jint)
}

pub fn close<'local>(_: &mut Env<'local>, _: JClass<'local>, file: jlong, _: jint) -> Result<()> {
    play::close(file);
    Ok(())
}

/// Nothing ends the caption that was there.
pub fn on_timed_text<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    file: jlong,
    _: jint,
    text: TimedText<'local>,
) -> Result<()> {
    let mut words = String::new();
    if !text.is_null() {
        let text = text.get_text(env)?;
        if !text.is_null() {
            words = text.try_to_string(env)?;
        }
    }
    play::caption(env, file, words)
}
