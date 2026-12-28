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

    #[test]
    fn steady_noise_loses_most_of_its_energy() {
        let mut suppressor = RnNoise::default();
        let mut seed = 1_u32;
        let (mut before, mut after) = (0.0, 0.0);
        for index in 0..300 {
            let mut frame = [0.0; FRAME];
            for sample in &mut frame {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *sample = (seed >> 16) as f32 / 65_536.0 * 0.1 - 0.05;
            }
            let energy = |frame: &[f32]| frame.iter().map(|s| s * s).sum::<f32>();
            let noisy = energy(&frame);
            suppressor.process(&mut frame);
            if index >= 200 {
                before += noisy;
                after += energy(&frame);
            }
        }
        assert!(after < before / 10.0, "{before} -> {after}");
    }
}
