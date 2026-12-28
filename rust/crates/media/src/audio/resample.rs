//! A small windowed-sinc resampler for devices that don't run at 48 kHz.

use std::f32::consts::PI;

/// Zero crossings on each side of the centre.
const WINGS: usize = 12;

pub struct Resampler {
    from: u32,
    to: u32,
    channels: usize,
    /// Input frames kept from the last call, then the new ones.
    history: Vec<f32>,
    /// Where the next output sample falls, in input frames from `history[0]`.
    position: f64,
    half: usize,
    cutoff: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32, channels: usize) -> Self {
        // Going down, the filter also has to remove what no longer fits.
        let cutoff = (to as f32 / from as f32).min(1.0);
        let half = (WINGS as f32 / cutoff).ceil() as usize;
        Self {
            from,
            to,
            channels,
            history: vec![0.0; half * channels],
            position: half as f64,
            half,
            cutoff,
        }
    }

    /// Adds the converted `input` (interleaved) to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.from == self.to {
            out.extend_from_slice(input);
            return;
        }
        self.history.extend_from_slice(input);
        let frames = self.history.len() / self.channels;
        let step = f64::from(self.from) / f64::from(self.to);
        while self.position as usize + self.half < frames {
            let centre = self.position as usize;
            let offset = (self.position - centre as f64) as f32;
            let start = out.len();
            out.resize(start + self.channels, 0.0);
            let mut total = 0.0;
            for tap in centre + 1 - self.half..=centre + self.half {
                let distance = tap as f32 - centre as f32 - offset;
                let weight = self.weight(distance);
                total += weight;
                for channel in 0..self.channels {
                    out[start + channel] += weight * self.history[tap * self.channels + channel];
                }
            }
            for sample in &mut out[start..] {
                *sample /= total;
            }
            self.position += step;
        }
        let spent = (self.position as usize).saturating_sub(self.half);
        self.history.drain(..spent * self.channels);
        self.position -= spent as f64;
    }

    fn weight(&self, distance: f32) -> f32 {
        let x = distance * self.cutoff;
        let window = 0.5 + 0.5 * (PI * distance / self.half as f32).cos();
        if x.abs() < 1e-6 {
            window
        } else {
            (PI * x).sin() / (PI * x) * window
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (2.0 * PI * hz * i as f32 / rate as f32).sin())
            .collect()
    }

    fn convert(from: u32, hz: f32) -> Vec<f32> {
        let mut resampler = Resampler::new(from, 48_000, 1);
        let mut out = vec![];
        for block in tone(from, hz, from as usize).chunks(441) {
            resampler.process(block, &mut out);
        }
        out
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn length_pitch_and_level_survive() {
        for from in [16_000, 44_100, 96_000] {
            let out = convert(from, 1_000.0);
            assert!(out.len().abs_diff(48_000) < 60, "{from}: {}", out.len());
            let middle = &out[4_800..43_200];
            assert!(
                (rms(middle) - 0.707).abs() < 0.02,
                "{from}: {}",
                rms(middle)
            );
            let crossings = middle.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0);
            assert!(crossings.count().abs_diff(800) <= 1, "{from}");
        }
    }

    #[test]
    fn what_no_longer_fits_is_removed_instead_of_folded() {
        assert!(rms(&convert(96_000, 30_000.0)[4_800..43_200]) < 0.05);
    }

    #[test]
    fn stereo_channels_stay_apart() {
        let mut resampler = Resampler::new(44_100, 48_000, 2);
        let input: Vec<f32> = (0..4_410).flat_map(|_| [0.5, -0.25]).collect();
        let mut out = vec![];
        resampler.process(&input, &mut out);
        let late = &out[out.len() - 2..];
        assert!((late[0] - 0.5).abs() < 1e-3 && (late[1] + 0.25).abs() < 1e-3);
    }
}
