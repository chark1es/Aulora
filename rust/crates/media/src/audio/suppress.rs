//! Noise suppression (V11).
//!
//! The standard level is libwebrtc's spectral suppressor, which is signal
//! processing without a model. The enhanced level is RNNoise, whose small fixed
//! network is part of the library: it needs no download and no inference
//! runtime.

use nnnoiseless::DenoiseState;

use super::FRAME;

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

impl Default for RnNoise {
    fn default() -> Self {
        Self {
            state: DenoiseState::new(),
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

    /// The change in energy over the third second, in dB.
    fn change(mut sound: impl FnMut(usize) -> f32) -> f32 {
        let mut suppressor = RnNoise::default();
        let energy = |frame: &[f32]| frame.iter().map(|s| s * s).sum::<f32>();
        let (mut before, mut after) = (0.0, 0.0);
        for index in 0..300 {
            let mut frame: [f32; FRAME] = std::array::from_fn(|at| sound(index * FRAME + at));
            let loud = energy(&frame);
            suppressor.process(&mut frame);
            if index >= 200 {
                before += loud;
                after += energy(&frame);
            }
        }
        10.0 * (after.max(1e-12) / before).log10()
    }

    // Not hiss: without a voice the network can take many seconds to settle on
    // it, in 1.x too. See the README.
    #[test]
    fn the_hum_of_a_fan_goes_away() {
        let (mut seed, mut low) = (1_u32, 0.0);
        let change = change(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            low += 0.01 * ((seed >> 16) as f32 / 65_536.0 - 0.5 - low);
            low
        });
        assert!(change < -20.0, "{change} dB");
    }

    #[test]
    fn hiss_leaves_the_pauses_of_a_voice_and_the_voice_stays() {
        const SECOND: usize = 48_000;
        let db = |sound: &[f32]| {
            let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
            10.0 * power.max(1e-12).log10()
        };
        // Talks for 0.7 seconds and pauses for 0.5.
        let cycle = SECOND * 6 / 5;
        let voice: Vec<f32> = (0..SECOND * 4)
            .map(|at| {
                let time = at as f64 / SECOND as f64;
                let tone = |hz: f64| (std::f64::consts::TAU * (hz * time).fract()).sin();
                let sum: f64 = (1..25)
                    .map(|k| tone(140.0 * f64::from(k)) / f64::from(k))
                    .sum();
                let talking = at % cycle < SECOND * 7 / 10;
                if talking { 0.057 * sum as f32 } else { 0.0 }
            })
            .collect();
        let (mut seed, mut once, mut twice) = (1_u32, 0.0, 0.0);
        let hiss: Vec<f32> = (0..voice.len())
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                once += 0.6 * ((seed >> 16) as f32 / 65_536.0 - 0.5 - once);
                twice += 0.6 * (once - twice);
                twice
            })
            .collect();
        for level in [-60.0, -50.0, -40.0] {
            let gain = 10.0_f32.powf((level - db(&hiss)) / 20.0);
            let before: Vec<f32> = voice.iter().zip(&hiss).map(|(v, h)| v + h * gain).collect();
            let mut after = before.clone();
            let mut suppressor = RnNoise::default();
            for frame in after.chunks_exact_mut(FRAME) {
                suppressor.process(frame);
            }
            // The third pause and the third time it talks. What comes out is one
            // frame late.
            let change = |from: usize, to: usize| {
                db(&after[2 * cycle + from + FRAME..2 * cycle + to + FRAME])
                    - db(&before[2 * cycle + from..2 * cycle + to])
            };
            let pause = change(SECOND * 85 / 100, SECOND * 115 / 100);
            assert!(pause < -20.0, "{pause} dB at {level} dBFS");
            let talk = change(SECOND * 5 / 100, SECOND * 65 / 100);
            assert!(talk.abs() < 1.0, "{talk} dB at {level} dBFS");
        }
    }
}
