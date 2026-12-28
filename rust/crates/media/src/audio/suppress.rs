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

    // White noise would be the wrong test: this network takes only about 5 dB
    // off it. A fan or an engine is loudest at the bottom, like this.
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
    fn a_voice_stays() {
        let change = change(|at| {
            let time = at as f32 / 48_000.0;
            let tone = |hz: f32| (std::f32::consts::TAU * (hz * time).fract()).sin();
            let voice: f32 = (1..25).map(|k| tone(140.0 * k as f32) / k as f32).sum();
            0.15 * voice * (0.5 + 0.5 * tone(4.0))
        });
        assert!(change > -3.0, "{change} dB");
    }
}
