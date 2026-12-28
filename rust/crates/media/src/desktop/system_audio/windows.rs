//! WASAPI loopback. Windows 10 2004 and later can leave one process out, and
//! Aulora plays the call itself, so leaving out this process is enough. Older
//! versions record everything.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use wasapi::{
    AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat,
};

use super::{CHANNELS, Framer, RATE};
use crate::{
    audio::{AudioSink, device::Broken},
    share::{ShareError, SystemAudio, SystemSound},
};

const WAIT_MS: u32 = 20;
const FRAME_BYTES: usize = CHANNELS as usize * 4;

pub(in crate::desktop) fn support() -> SystemAudio {
    SystemAudio::WithoutCall
}

struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

pub(in crate::desktop) fn start(sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);
    let broken = Broken::default();
    let gone = broken.clone();
    let (tell, told) = mpsc::channel();
    thread::Builder::new()
        .name("aulora-system-audio".into())
        .spawn(move || {
            let (client, kind) = match open() {
                Ok(opened) => opened,
                Err(error) => {
                    let _ = tell.send(Err(ShareError::Failed(error)));
                    return;
                }
            };
            let _ = tell.send(Ok(kind));
            if let Err(error) = read(&client, sink, &flag) {
                log::warn!("system audio stopped: {error}");
            }
            let _ = client.stop_stream();
            gone.set();
        })
        .map_err(|error| ShareError::Failed(error.to_string()))?;
    let kind = told
        .recv()
        .map_err(|error| ShareError::Failed(error.to_string()))??;
    Ok(SystemSound {
        kind,
        broken,
        keep: Box::new(Running(running)),
    })
}

fn open() -> Result<(AudioClient, SystemAudio), String> {
    windows_core::init_mta().map_err(|error| format!("COM didn't start: {error}"))?;
    let without = AudioClient::new_application_loopback_client(std::process::id(), false)
        .join()
        .map_err(|error| error.to_string())
        .and_then(initialise);
    match without {
        Ok(client) => Ok((client, SystemAudio::WithoutCall)),
        Err(error) => {
            log::info!("recording the whole output instead of leaving Aulora out: {error}");
            let client = DeviceEnumerator::new()
                .and_then(|devices| devices.get_default_device(Direction::Render))
                .and_then(|device| device.get_iaudioclient())
                .map_err(|error| format!("there is no sound output to record: {error}"))?;
            Ok((initialise(client)?, SystemAudio::WithCall))
        }
    }
}

fn initialise(mut client: AudioClient) -> Result<AudioClient, String> {
    let format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        RATE as usize,
        CHANNELS.into(),
        None,
    );
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: i64::from(WAIT_MS) * 10_000,
    };
    // An output opened for capture is its loopback.
    client
        .initialize_client(&format, Direction::Capture, mode, None)
        .map_err(|error| format!("the system sound can't be recorded: {error}"))?;
    Ok(client)
}

fn read(
    client: &AudioClient,
    sink: Arc<dyn AudioSink>,
    running: &AtomicBool,
) -> Result<(), WasapiError> {
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    let mut framer = Framer::new(sink);
    let mut bytes = vec![];
    while running.load(Ordering::Relaxed) {
        match event.wait_for_event(WAIT_MS) {
            // Nothing is playing.
            Err(WasapiError::EventTimeout) => continue,
            other => other?,
        }
        while let Some(frames @ 1..) = capture.get_next_packet_size()? {
            bytes.resize(frames as usize * FRAME_BYTES, 0);
            let (frames, info) = capture.read_from_device(&mut bytes)?;
            let read = &bytes[..frames as usize * FRAME_BYTES];
            let silent = info.flags.silent;
            framer.write(
                read.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| if silent { 0.0 } else { f32::from_le_bytes(*b) }),
            );
        }
    }
    Ok(())
}
