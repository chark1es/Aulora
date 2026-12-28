//! Microphones and speakers through cpal: CoreAudio, WASAPI, and PulseAudio
//! (which PipeWire speaks too) or ALSA.

use cpal::{
    Device as CpalDevice, Error, ErrorKind, FromSample, I24, Sample, SampleFormat, SizedSample,
    StreamConfig, U24,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use crate::audio::device::{
    AudioHost, Broken, Device, DeviceError, DeviceList, InputSink, OpenStream, OutputSource,
};

pub struct SystemAudioDevices;

fn describe(device: &CpalDevice) -> Option<Device> {
    let id = device.id().ok()?.to_string();
    let name = device
        .description()
        .map_or_else(|_| id.clone(), |text| text.name().to_owned());
    Some(Device { id, name })
}

fn failed(error: &Error) -> DeviceError {
    match error.kind() {
        ErrorKind::PermissionDenied => DeviceError::Denied,
        ErrorKind::DeviceBusy => DeviceError::Busy,
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => DeviceError::Missing,
        _ => DeviceError::Failed(error.to_string()),
    }
}

/// Reports a stream that has to be opened again.
fn watch(broken: Broken) -> impl FnMut(Error) + Send + 'static {
    move |error| match error.kind() {
        // It goes on by itself.
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
        _ => {
            log::warn!("an audio stream stopped: {error}");
            broken.set();
        }
    }
}

macro_rules! for_format {
    ($format:expr, $open:ident($($arg:expr),*)) => {
        match $format {
            SampleFormat::I8 => $open::<i8>($($arg),*),
            SampleFormat::I16 => $open::<i16>($($arg),*),
            SampleFormat::I24 => $open::<I24>($($arg),*),
            SampleFormat::I32 => $open::<i32>($($arg),*),
            SampleFormat::U8 => $open::<u8>($($arg),*),
            SampleFormat::U16 => $open::<u16>($($arg),*),
            SampleFormat::U24 => $open::<U24>($($arg),*),
            SampleFormat::U32 => $open::<u32>($($arg),*),
            SampleFormat::F32 => $open::<f32>($($arg),*),
            SampleFormat::F64 => $open::<f64>($($arg),*),
            other => Err(DeviceError::Failed(format!("it uses {other} samples"))),
        }
    };
}

fn read<T>(
    device: &CpalDevice,
    config: StreamConfig,
    mut sink: InputSink,
    broken: Broken,
) -> Result<cpal::Stream, DeviceError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let mut samples = Vec::with_capacity(channels * 8_192);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                samples.clear();
                samples.extend(data.iter().map(|sample| f32::from_sample(*sample)));
                sink.write(&samples, channels);
            },
            watch(broken),
            None,
        )
        .map_err(|error| failed(&error))
}

fn write<T>(
    device: &CpalDevice,
    config: StreamConfig,
    mut source: OutputSource,
    broken: Broken,
) -> Result<cpal::Stream, DeviceError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let mut samples = Vec::with_capacity(channels * 8_192);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                samples.resize(data.len(), 0.0);
                source.fill(&mut samples, channels);
                for (out, sample) in data.iter_mut().zip(&samples) {
                    *out = T::from_sample(*sample);
                }
            },
            watch(broken),
            None,
        )
        .map_err(|error| failed(&error))
}

fn find(
    id: Option<&str>,
    default: impl FnOnce(&cpal::Host) -> Option<CpalDevice>,
) -> Result<CpalDevice, DeviceError> {
    let host = cpal::default_host();
    match id {
        None => default(&host),
        Some(id) => id.parse().ok().and_then(|id| host.device_by_id(&id)),
    }
    .ok_or(DeviceError::Missing)
}

fn play(stream: cpal::Stream, rate: u32, broken: Broken) -> Result<OpenStream, DeviceError> {
    stream.play().map_err(|error| failed(&error))?;
    Ok(OpenStream {
        rate,
        broken,
        keep: Box::new(stream),
    })
}

impl AudioHost for SystemAudioDevices {
    fn devices(&self) -> DeviceList {
        let host = cpal::default_host();
        let list = |devices: Result<Vec<Device>, Error>| {
            devices.unwrap_or_else(|error| {
                log::warn!("could not list the audio devices: {error}");
                Vec::new()
            })
        };
        let id = |device: Option<CpalDevice>| Some(describe(&device?)?.id);
        DeviceList {
            inputs: list(
                host.input_devices()
                    .map(|all| all.filter_map(|device| describe(&device)).collect()),
            ),
            outputs: list(
                host.output_devices()
                    .map(|all| all.filter_map(|device| describe(&device)).collect()),
            ),
            default_input: id(host.default_input_device()),
            default_output: id(host.default_output_device()),
        }
    }

    fn open_input(&self, id: Option<&str>, sink: InputSink) -> Result<OpenStream, DeviceError> {
        let device = find(id, HostTrait::default_input_device)?;
        let config = device
            .default_input_config()
            .map_err(|error| failed(&error))?;
        let broken = Broken::default();
        let stream = for_format!(
            config.sample_format(),
            read(&device, config.config(), sink, broken.clone())
        )?;
        play(stream, config.sample_rate(), broken)
    }

    fn open_output(
        &self,
        id: Option<&str>,
        source: OutputSource,
    ) -> Result<OpenStream, DeviceError> {
        let device = find(id, HostTrait::default_output_device)?;
        let config = device
            .default_output_config()
            .map_err(|error| failed(&error))?;
        let broken = Broken::default();
        let stream = for_format!(
            config.sample_format(),
            write(&device, config.config(), source, broken.clone())
        )?;
        play(stream, config.sample_rate(), broken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build machine may have no sound at all. Asking must still work.
    #[test]
    fn listing_devices_never_fails_and_an_unknown_id_is_missing() {
        let list = SystemAudioDevices.devices();
        if let Some(default) = &list.default_output {
            assert!(!default.is_empty());
        }
        assert!(matches!(
            find(Some("no such device"), HostTrait::default_input_device),
            Err(DeviceError::Missing)
        ));
    }
}
