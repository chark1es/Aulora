//! RNNoise for the thread that carries a microphone, beside the page: a file of its own
//! that `voice.js` runs. There is no `wasm-bindgen` in it, whose script needs more than
//! that thread has. The network is a part of `nnnoiseless`, so nothing else is loaded and
//! no model has a runtime.
//!
//! The desktop has the same in `crates/media/src/audio/suppress.rs`, and its
//! `internals.md` says how much noise is left.
use nnnoiseless::DenoiseState;
use std::f32::consts::TAU;

/// 10 ms at 48,000 a second, in one channel. The network knows nothing else.
pub const FRAME: usize = DenoiseState::FRAME_SIZE;
const RATE: f32 = 48_000.0;

/// Half a second of a made-up voice, then a tenth of nothing.
const WARM_UP_FRAMES: usize = 50;
const EMPTY_FRAMES: usize = 10;

pub struct Quiet {
    state: Box<DenoiseState<'static>>,
    /// The first frame that comes out fades in from nothing.
    started: bool,
}

/// The overtones of a voice at 140 Hz. Nobody was recorded.
fn hum(at: usize) -> f32 {
    let time = at as f32 / RATE;
    (1..25_u8)
        .map(|overtone| {
            let overtone = f32::from(overtone);
            (TAU * (140.0 * overtone * time).fract()).sin() / overtone
        })
        .sum()
}

impl Default for Quiet {
    /// The network after it has heard a voice. Until then it takes seconds to tell steady
    /// hiss from sound that matters.
    fn default() -> Self {
        let mut state = DenoiseState::new();
        let mut unheard = [0.0; FRAME];
        for index in 0..WARM_UP_FRAMES + EMPTY_FRAMES {
            let mut frame = [0.0; FRAME];
            if index < WARM_UP_FRAMES {
                for (at, sample) in frame.iter_mut().enumerate() {
                    *sample = 1_900.0 * hum(index * FRAME + at);
                }
            }
            // The empty frames push the last of the hum out of the buffers.
            state.process_frame(&mut unheard, &frame);
        }
        Self {
            state,
            started: false,
        }
    }
}

impl Quiet {
    /// Cleans one frame in place, from -1 to 1.
    pub fn clean(&mut self, frame: &mut [f32; FRAME]) {
        // It works on the scale of 16-bit samples.
        let loud = frame.map(|sample| sample * 32_768.0);
        self.state.process_frame(frame, &loud);
        for sample in frame.iter_mut() {
            *sample = if self.started {
                *sample / 32_768.0
            } else {
                0.0
            };
        }
        self.started = true;
    }
}

/// What `voice.js` calls. There is one microphone in each copy of this file.
#[cfg(target_family = "wasm")]
mod beside_the_page {
    use super::{FRAME, Quiet};
    use std::cell::RefCell;

    thread_local! {
        static QUIET: RefCell<Quiet> = RefCell::default();
        static SOUND: RefCell<[f32; FRAME]> = const { RefCell::new([0.0; FRAME]) };
    }

    /// Where a frame is written before `quiet_clean`, and read after it. The first call
    /// takes longer, because the network hears its voice then.
    #[unsafe(no_mangle)]
    pub extern "C" fn quiet_frame() -> *const f32 {
        QUIET.with_borrow(|_| ());
        SOUND.with(|sound| sound.as_ptr().cast_const().cast())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn quiet_clean() {
        SOUND.with_borrow_mut(|sound| QUIET.with_borrow_mut(|quiet| quiet.clean(sound)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(sound: &[f32]) -> f32 {
        let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
        10.0 * power.max(1e-12).log10()
    }

    /// Hiss that falls off from about 5 kHz, at -50 dBFS.
    fn hiss(length: usize) -> Vec<f32> {
        let (mut seed, mut once, mut twice) = (1_u32, 0.0, 0.0);
        let raw: Vec<f32> = (0..length)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                once += 0.5 * ((seed >> 16) as f32 / 65_536.0 - 0.5 - once);
                twice += 0.5 * (once - twice);
                twice
            })
            .collect();
        let gain = 10.0_f32.powf((-50.0 - db(&raw)) / 20.0);
        raw.iter().map(|sample| sample * gain).collect()
    }

    fn clean(sound: &[f32]) -> Vec<f32> {
        let mut quiet = Quiet::default();
        let mut all = vec![];
        for frame in sound.as_chunks::<FRAME>().0 {
            let mut frame = *frame;
            quiet.clean(&mut frame);
            all.extend(frame);
        }
        all
    }

    #[test]
    fn hiss_is_gone_by_the_second_second() {
        let out = clean(&hiss(3 * 48_000));
        let left = db(&out[48_000..]);
        assert!(left < -70.0, "{left}");
    }

    #[test]
    fn a_voice_stays_as_loud_as_it_was() {
        let voice: Vec<f32> = (0..2 * 48_000).map(|at| 0.057 * hum(at)).collect();
        let out = clean(&voice);
        let change = db(&out[48_000..]) - db(&voice[48_000..]);
        assert!(change.abs() < 1.0, "{change}");
    }
}
