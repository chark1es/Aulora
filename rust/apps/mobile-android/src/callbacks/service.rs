//! The foreground audio service, its listeners, and its audio thread.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    refs::Reference as _,
    sys::{jint, jlong},
};

use crate::{
    android::{Intent, Service, VoiceService},
    voice,
};

/// Audio that ended with its process doesn't start again by itself.
const START_NOT_STICKY: jint = 2;

pub fn on_start_command<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    service: VoiceService<'local>,
    intent: Intent<'local>,
) -> Result<jint> {
    let service = env.cast_local::<Service>(service)?;
    let end = !intent.is_null() && voice::is_end(env, &intent)?;
    if end {
        voice::stop(env)?;
        // Android may have started it just for this.
        service.stop_self(env)?;
    } else {
        voice::begin(env, id, &service)?;
    }
    Ok(START_NOT_STICKY)
}

pub fn on_destroy<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: VoiceService<'local>,
) -> Result<()> {
    voice::ended(env, id)
}

pub fn on_audio_focus_change<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
    change: jint,
) -> Result<()> {
    voice::focus_changed(env, id, change)
}

pub fn on_audio_devices_added<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    voice::outputs_changed(env, id)
}

pub fn on_audio_devices_removed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    voice::outputs_changed(env, id)
}

pub fn on_communication_device_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    voice::output_confirmed(env, id)
}

/// The audio thread has ended.
pub fn run<'local>(env: &mut Env<'local>, _: JClass<'local>, id: jlong, _: jint) -> Result<()> {
    voice::engine_ended(env, id)
}
