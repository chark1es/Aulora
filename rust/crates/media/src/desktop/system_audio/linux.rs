//! The monitor of the default output, through PulseAudio or PipeWire's copy of
//! it. It can't leave one app out, so the call's own voices are in it too.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use libpulse_binding::{
    context::{Context, FlagSet, State},
    mainloop::standard::{IterateResult, Mainloop},
    sample::{Format, Spec},
    stream::Direction,
};
use libpulse_simple_binding::Simple;

use super::{CHANNELS, Framer, RATE};
use crate::{
    audio::{AudioSink, FRAME, device::Broken},
    share::{ShareError, SystemAudio, SystemSound},
};

const LOOKUP: Duration = Duration::from_secs(2);

pub(in crate::desktop) fn support() -> SystemAudio {
    SystemAudio::WithCall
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
            let recording = match open() {
                Ok(recording) => recording,
                Err(error) => {
                    let _ = tell.send(Err(ShareError::Failed(error)));
                    return;
                }
            };
            let _ = tell.send(Ok(()));
            let mut framer = Framer::new(sink);
            let mut bytes = [0_u8; FRAME * 2 * 4];
            // Each read is 10 ms, which bounds how long stopping takes.
            while flag.load(Ordering::Relaxed) && recording.read(&mut bytes).is_ok() {
                framer.write(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b)),
                );
            }
            gone.set();
        })
        .map_err(|error| ShareError::Failed(error.to_string()))?;
    told.recv()
        .map_err(|error| ShareError::Failed(error.to_string()))??;
    Ok(SystemSound {
        kind: SystemAudio::WithCall,
        broken,
        keep: Box::new(Running(running)),
    })
}

fn open() -> Result<Simple, String> {
    let monitor = default_monitor()?;
    let spec = Spec {
        format: Format::F32le,
        rate: RATE,
        channels: CHANNELS as u8,
    };
    Simple::new(
        None,
        "Aulora",
        Direction::Record,
        Some(&monitor),
        "System audio",
        &spec,
        None,
        None,
    )
    .map_err(|error| format!("the system sound can't be recorded: {error}"))
}

/// `<default output>.monitor`. The name has to be asked for: the alias that
/// tools accept isn't one that the library knows.
fn default_monitor() -> Result<String, String> {
    let mut mainloop = Mainloop::new().ok_or("the sound client didn't start")?;
    let mut context =
        Context::new(&mainloop, "Aulora system audio").ok_or("the sound client didn't start")?;
    context
        .connect(None, FlagSet::NOFLAGS, None)
        .map_err(|error| format!("the sound server can't be reached: {error}"))?;
    let deadline = Instant::now() + LOOKUP;
    let turn = |mainloop: &mut Mainloop| -> Result<(), String> {
        if Instant::now() > deadline {
            return Err("the sound server didn't answer in time".into());
        }
        if let IterateResult::Err(_) | IterateResult::Quit(_) = mainloop.iterate(false) {
            return Err("the sound server hung up".into());
        }
        thread::sleep(Duration::from_millis(5));
        Ok(())
    };
    loop {
        match context.get_state() {
            State::Ready => break,
            State::Failed | State::Terminated => {
                return Err("the sound server isn't running".into());
            }
            _ => turn(&mut mainloop)?,
        }
    }
    let name = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&name);
    let _asking = context.introspect().get_server_info(move |info| {
        let name = info.default_sink_name.as_ref().map(ToString::to_string);
        *slot.lock().unwrap_or_else(|error| error.into_inner()) = Some(name);
    });
    let sink = loop {
        let answer = name
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        match answer {
            Some(sink) => break sink,
            None => turn(&mut mainloop)?,
        }
    };
    context.disconnect();
    match sink {
        Some(sink) if !sink.is_empty() => Ok(format!("{sink}.monitor")),
        _ => Err("there is no sound output to record".into()),
    }
}
