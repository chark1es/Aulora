//! Noise suppression (V11).
//!
//! The standard level is libwebrtc's spectral suppressor, which is signal
//! processing without a model. The enhanced level is RNNoise, whose small fixed
//! network is part of the library: it needs no download and no inference
//! runtime.

use std::{f32::consts::TAU, sync::LazyLock};

use nnnoiseless::DenoiseState;

use super::{FRAME, RATE};

/// Cleans one 10 ms mono frame in place.
pub trait Suppressor: Send {
    fn process(&mut self, frame: &mut [f32]);
}

pub struct RnNoise {
    state: Box<DenoiseState<'static>>,
    input: [f32; FRAME],
    output: [f32; FRAME],
    /// The first frame out of RNNoise fades in from nothing.
    started: bool,
}

const _: () = assert!(DenoiseState::FRAME_SIZE == FRAME);

/// Half a second of a made-up voice, then a tenth of nothing.
const WARM_UP_FRAMES: usize = 50;
const EMPTY_FRAMES: usize = 10;

/// The network once it has heard a voice. Until then it takes seconds to tell
/// steady hiss from sound that matters. Made once, and every suppressor starts
/// from a copy.
static WARM: LazyLock<Box<DenoiseState<'static>>> = LazyLock::new(|| {
    let mut state = DenoiseState::new();
    let mut unheard = [0.0; FRAME];
    for index in 0..WARM_UP_FRAMES + EMPTY_FRAMES {
        let mut frame = [0.0; FRAME];
        if index < WARM_UP_FRAMES {
            for (at, sample) in frame.iter_mut().enumerate() {
                *sample = 1_900.0 * hum(index * FRAME + at);
            }
        }
        // What comes out is thrown away. The empty frames then push the last of
        // the hum out of the buffers, and the network doesn't run on silence, so
        // it keeps what it has learned.
        state.process_frame(&mut unheard, &frame);
    }
    state
});

/// The overtones of a voice at 140 Hz. Nobody was recorded.
fn hum(at: usize) -> f32 {
    let time = at as f32 / RATE as f32;
    (1..25_u8)
        .map(|overtone| {
            let overtone = f32::from(overtone);
            (TAU * (140.0 * overtone * time).fract()).sin() / overtone
        })
        .sum()
}

/// Warms the network up on this thread, so that turning suppression on during a
/// call doesn't do it on the one that carries sound.
pub(super) fn prepare() {
    LazyLock::force(&WARM);
}

impl Default for RnNoise {
    fn default() -> Self {
        Self {
            state: Box::clone(&WARM),
            input: [0.0; FRAME],
            output: [0.0; FRAME],
            started: false,
        }
    }
}

impl Suppressor for RnNoise {
    fn process(&mut self, frame: &mut [f32]) {
        // It works on the scale of 16-bit samples.
        for (input, sample) in self.input.iter_mut().zip(frame.iter()) {
            *input = sample * 32_768.0;
        }
        self.state.process_frame(&mut self.output, &self.input);
        for (sample, output) in frame.iter_mut().zip(&self.output) {
            *sample = if self.started { output / 32_768.0 } else { 0.0 };
        }
        self.started = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = RATE as usize;
    const LEVELS: [f32; 3] = [-60.0, -50.0, -40.0];

    fn db(sound: &[f32]) -> f32 {
        let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
        10.0 * power.max(1e-12).log10()
    }

    fn at_level(mut sound: Vec<f32>, level: f32) -> Vec<f32> {
        let gain = 10.0_f32.powf((level - db(&sound)) / 20.0);
        sound.iter_mut().for_each(|sample| *sample *= gain);
        sound
    }

    /// Steady noise, made duller by two filters. At 1.0 it is flat to 24 kHz.
    fn noise(seconds: usize, filter: f32) -> Vec<f32> {
        let (mut seed, mut once, mut twice) = (1_u32, 0.0, 0.0);
        (0..seconds * SECOND)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                once += filter * ((seed >> 16) as f32 / 65_536.0 - 0.5 - once);
                twice += filter * (once - twice);
                twice
            })
            .collect()
    }

    fn voice(seconds: usize, hz: f64) -> Vec<f32> {
        (0..seconds * SECOND)
            .map(|at| {
                let time = at as f64 / SECOND as f64;
                let tone = |hz: f64| (std::f64::consts::TAU * (hz * time).fract()).sin();
                let sum: f64 = (1..25)
                    .map(|k| tone(hz * f64::from(k)) / f64::from(k))
                    .sum();
                0.057 * sum as f32
            })
            .collect()
    }

    /// What a new suppressor makes of it, without the frame that it is late.
    fn suppressed(sound: &[f32]) -> Vec<f32> {
        let mut suppressor = RnNoise::default();
        let mut out = sound.to_vec();
        for frame in out.as_chunks_mut::<FRAME>().0 {
            suppressor.process(frame);
        }
        out.split_off(FRAME)
    }

    #[test]
    fn the_hum_of_a_fan_goes_away() {
        let fan = at_level(noise(3, 0.01), -35.0);
        let change = db(&suppressed(&fan)[2 * SECOND..]) + 35.0;
        assert!(change < -20.0, "{change} dB");
    }

    #[test]
    fn hiss_goes_within_a_second_when_nobody_has_spoken() {
        for (name, filter) in [("dull", 0.6), ("flat", 1.0)] {
            for level in LEVELS {
                let hiss = at_level(noise(2, filter), level);
                let change = db(&suppressed(&hiss)[SECOND..]) - level;
                assert!(change < -20.0, "{name} at {level} dBFS: {change} dB");
            }
        }
    }

    #[test]
    fn a_voice_comes_through_from_its_first_frame() {
        // Another pitch than the one of the warm-up.
        let voice = voice(1, 190.0);
        let out = suppressed(&voice);
        let change = db(&out) - db(&voice[..out.len()]);
        assert!(change.abs() < 0.2, "{change} dB");
        let tenth = SECOND / 10;
        let start = db(&out[..tenth]) - db(&voice[..tenth]);
        assert!(start.abs() < 1.0, "{start} dB in the first tenth");
    }

    #[test]
    fn nothing_of_the_warm_up_is_heard() {
        let mut suppressor = RnNoise::default();
        for index in 0..100 {
            let mut frame = [0.0; FRAME];
            suppressor.process(&mut frame);
            let peak = frame.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            // A third of the smallest step of a 16-bit sample.
            assert!(peak < 1e-5, "{peak} in frame {index}");
        }
    }

    #[test]
    fn hiss_leaves_the_pauses_of_a_voice_and_the_voice_stays() {
        // Talks for 0.7 seconds and pauses for 0.5.
        let cycle = SECOND * 6 / 5;
        let mut voice = voice(4, 140.0);
        for (at, sample) in voice.iter_mut().enumerate() {
            if at % cycle >= SECOND * 7 / 10 {
                *sample = 0.0;
            }
        }
        for level in LEVELS {
            let hiss = at_level(noise(4, 0.6), level);
            let before: Vec<f32> = voice.iter().zip(&hiss).map(|(v, h)| v + h).collect();
            let after = suppressed(&before);
            // The third time it talks, and the pause after that.
            let change = |from: usize, to: usize| {
                let span = 2 * cycle + SECOND * from / 100..2 * cycle + SECOND * to / 100;
                db(&after[span.clone()]) - db(&before[span])
            };
            let pause = change(85, 115);
            assert!(pause < -20.0, "{pause} dB at {level} dBFS");
            let talk = change(5, 65);
            assert!(talk.abs() < 1.0, "{talk} dB at {level} dBFS");
        }
    }
}
