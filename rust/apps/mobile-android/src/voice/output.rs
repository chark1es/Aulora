//! Where the sound of a call goes. Android 12 brought one way to ask for a device and to
//! hear which one is used. Before that there are only switches, for the speaker and for
//! Bluetooth, and everything else follows from what is plugged in.

use jni::{
    Env,
    errors::Result,
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use super::tidy;
use crate::{
    android::*,
    model::voice::{BLUETOOTH, Output, SPEAKER, for_speech, in_use},
};

/// Android 12, the first that knows devices for communication.
const DEVICES: u32 = 31;

/// An output, and Android's name for it where one can ask for it.
type Device<'local> = (Output, Option<AudioDeviceInfo<'local>>);

fn read(env: &mut Env, device: &AudioDeviceInfo) -> Result<Output> {
    Ok(Output {
        id: device.get_id(env)?,
        kind: device.get_type(env)?,
    })
}

/// What someone can choose from.
pub fn available<'local>(
    env: &mut Env<'local>,
    manager: &AudioManager,
) -> Result<Vec<Device<'local>>> {
    if !since(DEVICES) {
        let all = connected(env, manager)?;
        return Ok(for_speech(&all)
            .into_iter()
            .map(|one| (one, None))
            .collect());
    }
    let list = manager.get_available_communication_devices(env)?;
    let mut devices = Vec::new();
    for index in 0..list.size(env)? {
        let device = list.get(env, index)?;
        let device = env.cast_local::<AudioDeviceInfo>(device)?;
        devices.push((read(env, &device)?, Some(device)));
    }
    Ok(devices)
}

/// Every output there is, also those that aren't for speech.
fn connected(env: &mut Env, manager: &AudioManager) -> Result<Vec<Output>> {
    const GET_DEVICES_OUTPUTS: jint = 2;
    let devices = manager.get_devices(env, GET_DEVICES_OUTPUTS)?;
    let mut outputs = Vec::new();
    for index in 0..devices.len(env)? {
        let device = devices.get_element(env, index)?;
        outputs.push(read(env, &device)?);
    }
    Ok(outputs)
}

/// Asks for an output. It says no to a device that has just gone, and another change
/// follows then.
pub fn choose(env: &mut Env, manager: &AudioManager, (output, device): &Device) -> Result<()> {
    if let Some(device) = device {
        return manager.set_communication_device(env, device).map(drop);
    }
    let bluetooth = output.kind == BLUETOOTH;
    manager.set_speakerphone_on(env, output.kind == SPEAKER)?;
    manager.set_bluetooth_sco_on(env, bluetooth)?;
    if bluetooth {
        manager.start_bluetooth_sco(env)
    } else {
        manager.stop_bluetooth_sco(env)
    }
}

/// The one that Android uses, whatever was asked for.
pub fn current(env: &mut Env, manager: &AudioManager) -> Result<Option<Output>> {
    if !since(DEVICES) {
        let all = connected(env, manager)?;
        let speaker = manager.is_speakerphone_on(env)?;
        let bluetooth = manager.is_bluetooth_sco_on(env)?;
        return Ok(in_use(&for_speech(&all), speaker, bluetooth));
    }
    let device = manager.get_communication_device(env)?;
    if device.is_null() {
        return Ok(None);
    }
    read(env, &device).map(Some)
}

/// Hears when Android changes the output by itself. Older versions don't say, but every
/// device that comes or goes is reported, and that is what changes it there.
pub fn listen(
    env: &mut Env,
    context: &Context,
    manager: &AudioManager,
    id: jlong,
) -> Result<Option<Global<OutputListener<'static>>>> {
    if !since(DEVICES) {
        return Ok(None);
    }
    let changes = OutputListener::new(env, id, 0)?;
    let executor = context.get_main_executor(env)?;
    manager.add_on_communication_device_changed_listener(env, &executor, &changes)?;
    env.new_global_ref(&changes).map(Some)
}

/// Gives the choice back to Android.
pub fn release(
    env: &mut Env,
    manager: &AudioManager,
    changes: Option<&Global<OutputListener<'static>>>,
) {
    if let Some(changes) = changes {
        tidy(env, |env| {
            manager.remove_on_communication_device_changed_listener(env, changes)
        });
    }
    if since(DEVICES) {
        tidy(env, |env| manager.clear_communication_device(env));
        return;
    }
    tidy(env, |env| manager.stop_bluetooth_sco(env));
    tidy(env, |env| manager.set_bluetooth_sco_on(env, false));
    tidy(env, |env| manager.set_speakerphone_on(env, false));
}
