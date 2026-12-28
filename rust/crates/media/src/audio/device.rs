//! Microphones and speakers behind a trait, and which one to use.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use rtrb::{Consumer, Producer, RingBuffer};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceList {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    /// What the system uses now, so that a change of default is noticed.
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    #[error("there is no such device")]
    Missing,
    /// The system refused access: a privacy setting, not a broken device.
    #[error("Aulora isn't allowed to use this device")]
    Denied,
    #[error("the device is in use by another app")]
    Busy,
    #[error("{0}")]
    Failed(String),
}

/// Set by a stream's callback when the stream has stopped working.
#[derive(Clone, Default)]
pub struct Broken(Arc<AtomicBool>);

impl Broken {
    pub fn set(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn get(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// A running stream. Dropping `keep` stops it.
pub struct OpenStream {
    pub rate: u32,
    pub broken: Broken,
    pub keep: Box<dyn Send>,
}

/// Where a microphone callback puts its samples, mixed down to mono. It never
/// blocks or allocates.
pub struct InputSink(Producer<f32>);

impl InputSink {
    pub fn write(&mut self, interleaved: &[f32], channels: usize) {
        for frame in interleaved.chunks_exact(channels.max(1)) {
            // A full buffer means that nobody reads: drop the newest.
            let _ = self
                .0
                .push(frame.iter().sum::<f32>() / channels.max(1) as f32);
        }
    }
}

/// Where a speaker callback gets its samples, from interleaved stereo. It never
/// blocks or allocates, and plays silence when there is nothing.
pub struct OutputSource(Consumer<f32>);

impl OutputSource {
    pub fn fill(&mut self, out: &mut [f32], channels: usize) {
        for frame in out.chunks_mut(channels.max(1)) {
            let left = self.0.pop().unwrap_or(0.0);
            let right = self.0.pop().unwrap_or(0.0);
            match frame {
                [mono] => *mono = (left + right) / 2.0,
                [first, second, rest @ ..] => {
                    (*first, *second) = (left, right);
                    rest.fill(0.0);
                }
                [] => {}
            }
        }
    }
}

pub(super) fn input_buffer(samples: usize) -> (InputSink, Consumer<f32>) {
    let (producer, consumer) = RingBuffer::new(samples);
    (InputSink(producer), consumer)
}

pub(super) fn output_buffer(samples: usize) -> (Producer<f32>, OutputSource) {
    let (producer, consumer) = RingBuffer::new(samples);
    (producer, OutputSource(consumer))
}

/// The system's audio devices. `None` as an id means the default one.
pub trait AudioHost: Send + Sync + 'static {
    /// May take a while. Never called from the thread that carries audio.
    fn devices(&self) -> DeviceList;
    fn open_input(&self, id: Option<&str>, sink: InputSink) -> Result<OpenStream, DeviceError>;
    fn open_output(
        &self,
        id: Option<&str>,
        source: OutputSource,
    ) -> Result<OpenStream, DeviceError>;
}

/// The device to use now: the chosen one while it is plugged in, else the
/// default. `None` when there is nothing at all.
///
/// The choice itself is kept, so a headset that comes back is used again.
pub fn pick<'a>(
    chosen: Option<&'a str>,
    devices: &'a [Device],
    default: Option<&'a str>,
) -> Option<&'a str> {
    let present = |id: &&str| devices.iter().any(|device| device.id == *id);
    chosen
        .filter(present)
        .or(default)
        .or_else(|| devices.first().map(|device| device.id.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices(ids: &[&str]) -> Vec<Device> {
        ids.iter()
            .map(|id| Device {
                id: (*id).into(),
                name: (*id).into(),
            })
            .collect()
    }

    #[test]
    fn an_unplugged_choice_falls_back_and_returns() {
        let with = devices(&["built-in", "headset"]);
        let without = devices(&["built-in"]);
        assert_eq!(
            pick(Some("headset"), &with, Some("built-in")),
            Some("headset")
        );
        assert_eq!(
            pick(Some("headset"), &without, Some("built-in")),
            Some("built-in")
        );
        assert_eq!(pick(None, &with, Some("built-in")), Some("built-in"));
        assert_eq!(pick(None, &with, None), Some("built-in"));
        assert_eq!(pick(Some("headset"), &[], None), None);
    }

    #[test]
    fn callbacks_mix_down_and_spread_out() {
        let (mut sink, mut samples) = input_buffer(4);
        sink.write(&[1.0, 0.0, 0.5, 0.5], 2);
        assert_eq!(samples.pop(), Ok(0.5));
        assert_eq!(samples.pop(), Ok(0.5));
        sink.write(&[0.1; 100], 1);
        assert_eq!(samples.slots(), 4, "a full buffer drops instead of growing");

        let (mut feed, mut source) = output_buffer(8);
        for sample in [0.25, 0.5, 0.5, 1.0] {
            feed.push(sample).unwrap();
        }
        let mut surround = [9.0; 4];
        source.fill(&mut surround, 4);
        assert_eq!(surround, [0.25, 0.5, 0.0, 0.0]);
        let mut mono = [9.0; 2];
        source.fill(&mut mono, 1);
        assert_eq!(mono, [0.75, 0.0], "an empty buffer plays silence");
    }
}
