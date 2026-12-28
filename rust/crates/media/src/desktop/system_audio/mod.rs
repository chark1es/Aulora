//! What the machine is playing, for a share with sound. From 1.x's backends.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

pub(super) use platform::{start, support};

use std::sync::Arc;

use crate::audio::{AudioSink, FRAME};

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

/// Cuts whatever a system delivers into 10 ms stereo frames.
struct Framer {
    sink: Arc<dyn AudioSink>,
    pending: Vec<i16>,
}

impl Framer {
    fn new(sink: Arc<dyn AudioSink>) -> Self {
        Self {
            sink,
            pending: Vec::with_capacity(FRAME * 8),
        }
    }

    /// Interleaved stereo from -1 to 1.
    fn write(&mut self, samples: impl Iterator<Item = f32>) {
        self.pending
            .extend(samples.map(|sample| (sample.clamp(-1.0, 1.0) * 32_767.0) as i16));
        let whole = self.pending.len() / (FRAME * 2) * (FRAME * 2);
        for frame in self.pending[..whole].as_chunks::<{ FRAME * 2 }>().0 {
            self.sink.push(frame);
        }
        self.pending.drain(..whole);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Lengths(Mutex<Vec<usize>>);
    impl AudioSink for Lengths {
        fn push(&self, frame: &[i16]) {
            self.0.lock().unwrap().push(frame.len());
        }
    }

    #[test]
    fn uneven_reads_become_even_frames() {
        let sink = Arc::new(Lengths(Mutex::default()));
        let mut framer = Framer::new(sink.clone());
        for length in [700, 700, 4, 1_400] {
            framer.write(std::iter::repeat_n(0.5, length));
        }
        assert_eq!(*sink.0.lock().unwrap(), [960, 960]);
        assert_eq!(framer.pending.len(), 2_804 - 1_920);
    }
}
