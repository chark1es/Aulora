//! Machines that aren't there: a microphone that hums, speakers that listen, a
//! camera and a screen that show a colour. The tests and the M0e harness run
//! calls with these.

use std::{
    f32::consts::TAU,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    audio::{
        AudioSink, FRAME,
        device::{
            AudioHost, Broken, Device, DeviceError, DeviceList, InputSink, OpenStream, OutputSource,
        },
    },
    camera::{CameraHost, CameraSink},
    share::{
        Capture, Permission, ShareError, ShareEvent, ShareHost, ShareSink, ShareSource, SourceId,
        SourceKind, SystemAudio,
    },
    video::{I420Frame, Layer, Picture, ShareProfile},
};

const RATE: usize = 48_000;

/// Runs `step` at a steady pace until it is dropped.
struct Ticker(Arc<AtomicBool>);

impl Ticker {
    fn start(period: Duration, mut step: impl FnMut() + Send + 'static) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        thread::spawn(move || {
            let mut next = Instant::now();
            while flag.load(Ordering::Relaxed) {
                step();
                next += period;
                match next.checked_duration_since(Instant::now()) {
                    Some(wait) => thread::sleep(wait),
                    // Far behind, as after a pause of the whole machine.
                    None if next.elapsed() > Duration::from_secs(1) => next = Instant::now(),
                    None => {}
                }
            }
        });
        Self(running)
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// How strong one frequency is in `samples`, from 0 to its amplitude.
pub fn tone_strength(samples: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (index, sample) in samples.iter().enumerate() {
        let phase = TAU * hz * index as f32 / RATE as f32;
        re += sample * phase.cos();
        im += sample * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / samples.len().max(1) as f32
}

/// A microphone that hums at one pitch, and speakers that remember the last
/// second they played.
pub struct ToneAudio {
    hz: f32,
    heard: Arc<Mutex<Vec<f32>>>,
}

impl ToneAudio {
    pub fn new(hz: f32) -> Self {
        Self {
            hz,
            heard: Arc::default(),
        }
    }

    /// How strongly `hz` sounded in the last second.
    pub fn heard(&self, hz: f32) -> f32 {
        tone_strength(&lock(&self.heard), hz)
    }
}

impl AudioHost for ToneAudio {
    fn devices(&self) -> DeviceList {
        let device = |id: &str| Device {
            id: id.into(),
            name: format!("Synthetic {id}"),
        };
        DeviceList {
            inputs: vec![device("microphone")],
            outputs: vec![device("speakers")],
            default_input: Some("microphone".into()),
            default_output: Some("speakers".into()),
        }
    }

    fn open_input(&self, _: Option<&str>, mut sink: InputSink) -> Result<OpenStream, DeviceError> {
        let hz = self.hz;
        let mut at = 0_u64;
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let frame: [f32; FRAME] = std::array::from_fn(|index| {
                let time = (at + index as u64) % RATE as u64;
                0.3 * (TAU * hz * time as f32 / RATE as f32).sin()
            });
            at += FRAME as u64;
            sink.write(&frame, 1);
        });
        Ok(OpenStream {
            rate: RATE as u32,
            broken: Broken::default(),
            keep: Box::new(ticker),
        })
    }

    fn open_output(
        &self,
        _: Option<&str>,
        mut source: OutputSource,
    ) -> Result<OpenStream, DeviceError> {
        let heard = Arc::clone(&self.heard);
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let mut frame = [0.0; FRAME];
            source.fill(&mut frame, 1);
            let mut heard = lock(&heard);
            heard.extend(frame);
            let old = heard.len().saturating_sub(RATE);
            heard.drain(..old);
        });
        Ok(OpenStream {
            rate: RATE as u32,
            broken: Broken::default(),
            keep: Box::new(ticker),
        })
    }
}

/// A camera that shows one colour behind a bar that moves, so that the encoder
/// has work to do.
pub struct ColourCamera {
    pub rgb: [u8; 3],
    frames: Arc<AtomicU64>,
}

impl ColourCamera {
    pub fn new(rgb: [u8; 3]) -> Self {
        Self {
            rgb,
            frames: Arc::default(),
        }
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

impl CameraHost for ColourCamera {
    fn devices(&self) -> Vec<Device> {
        vec![Device {
            id: "camera".into(),
            name: "Synthetic camera".into(),
        }]
    }

    fn open(
        &self,
        _: Option<&str>,
        size: Layer,
        mut sink: CameraSink,
    ) -> Result<Box<dyn Send>, DeviceError> {
        let (width, height) = (size.width, size.height);
        let row: Vec<u8> = self.rgb.repeat(width as usize);
        let mut plain = I420Frame::default();
        plain.read_rgb(width, height, &row.repeat(height as usize), 3, [0, 1, 2]);
        let mut frame = plain.clone();
        let frames = Arc::clone(&self.frames);
        let period = Duration::from_secs(1) / size.frame_rate.max(1);
        Ok(Box::new(Ticker::start(period, move || {
            let count = frames.fetch_add(1, Ordering::Relaxed) as usize;
            frame.clone_from(&plain);
            // The bar stays in the upper quarter, away from what tests look at.
            let left = count * 8 % (width as usize * 7 / 8);
            for line in frame
                .y
                .chunks_exact_mut(width as usize)
                .take(height as usize / 4)
            {
                line[left..left + width as usize / 8].fill(235);
            }
            sink(&mut frame);
        })))
    }
}

/// One screen of one colour, with sound at one pitch.
pub struct ColourScreen {
    pub bgr: [u8; 3],
    pub hz: f32,
}

impl ShareHost for ColourScreen {
    fn permission(&self, _: bool) -> Permission {
        Permission::Granted
    }
    fn open_settings(&self) -> Result<(), ShareError> {
        Ok(())
    }
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![ShareSource {
            id: SourceId::Screen(1),
            kind: SourceKind::Screen,
            name: "Synthetic screen".into(),
            preview: None,
        }])
    }
    fn start(
        &self,
        source: SourceId,
        profile: ShareProfile,
        mut sink: ShareSink,
    ) -> Result<Capture, ShareError> {
        if source != SourceId::Screen(1) {
            return Err(ShareError::Gone);
        }
        let (width, height) = (1280.min(profile.width), 720.min(profile.height));
        let [blue, green, red] = self.bgr;
        let data = [blue, green, red, 0].repeat((width * height) as usize);
        let period = Duration::from_secs(1) / profile.frame_rate.max(1);
        Ok(Box::new(Ticker::start(period, move || {
            sink(ShareEvent::Picture(Picture::Bgra {
                width,
                height,
                stride: width as usize * 4,
                data: &data,
            }));
        })))
    }
    fn system_audio(&self) -> SystemAudio {
        SystemAudio::WithoutCall
    }
    fn start_audio(&self, sink: Arc<dyn AudioSink>) -> Result<(Capture, SystemAudio), ShareError> {
        let hz = self.hz;
        let mut at = 0_u64;
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let frame: [i16; FRAME * 2] = std::array::from_fn(|index| {
                let time = (at + index as u64 / 2) % RATE as u64;
                (8_000.0 * (TAU * hz * time as f32 / RATE as f32).sin()) as i16
            });
            at += FRAME as u64;
            sink.push(&frame);
        });
        Ok((Box::new(ticker), SystemAudio::WithoutCall))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_found_at_its_own_pitch_only() {
        let hum: Vec<f32> = (0..RATE)
            .map(|index| 0.5 * (TAU * 440.0 * index as f32 / RATE as f32).sin())
            .collect();
        assert!((tone_strength(&hum, 440.0) - 0.5).abs() < 0.01);
        assert!(tone_strength(&hum, 660.0) < 0.01);
        assert_eq!(tone_strength(&[], 440.0), 0.0);
    }
}
