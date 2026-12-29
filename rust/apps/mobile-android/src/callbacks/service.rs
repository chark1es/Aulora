//! The foreground audio service and its listeners, for a call, for what someone plays and for the
//! trial, and the trial's audio thread.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    refs::Reference as _,
    sys::{jint, jlong},
};

use crate::{
    android::{Intent, Service, VoiceService},
    call, play, voice,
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
    if call::began(env, id, &service, &intent)? {
        return Ok(START_NOT_STICKY);
    }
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
    call::ended(env, id)?;
    voice::ended(env, id)
}

pub fn on_audio_focus_change<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
    change: jint,
) -> Result<()> {
    if play::is_mine(id) {
        return play::focus_changed(env, change);
    }
    if call::is_mine(id) {
        return call::focus_changed(env, change);
    }
    voice::focus_changed(env, id, change)
}

fn outputs_changed(env: &mut Env, id: jlong) -> Result<()> {
    if play::is_mine(id) {
        // Android sends the sound there by itself.
        return Ok(());
    }
    if call::is_mine(id) {
        call::outputs_changed(env, id)
    } else {
        voice::outputs_changed(env, id)
    }
}

pub fn on_audio_devices_added<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    outputs_changed(env, id)
}

pub fn on_audio_devices_removed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    if play::is_mine(id) {
        return play::unplugged(env);
    }
    outputs_changed(env, id)
}

pub fn on_communication_device_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: jint,
) -> Result<()> {
    if call::is_mine(id) {
        return call::output_confirmed(env);
    }
    voice::output_confirmed(env, id)
}

/// The audio thread has ended.
pub fn run<'local>(env: &mut Env<'local>, _: JClass<'local>, id: jlong, _: jint) -> Result<()> {
    voice::engine_ended(env, id)
}
