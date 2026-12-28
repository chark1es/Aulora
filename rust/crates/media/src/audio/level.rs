//! Levels for the meters, and who is speaking.

/// 1.x's fall-off of 0.37 in 100 ms, per 10 ms frame.
const DECAY: f32 = 0.905;
const SPEAKING_ON: f32 = 0.08;
const SPEAKING_OFF: f32 = 0.035;

/// A level from 0 to 1 that rises at once and falls slowly.
#[derive(Clone, Copy, Debug, Default)]
pub struct Meter(f32);

impl Meter {
    pub fn update(&mut self, samples: impl ExactSizeIterator<Item = f32>) -> f32 {
        let count = samples.len().max(1) as f32;
        let rms = (samples.map(|s| s * s).sum::<f32>() / count).sqrt();
        self.0 = (rms * 3.0).min(1.0).max(self.0 * DECAY);
        self.0
    }

    pub fn level(&self) -> f32 {
        self.0
    }
}

/// Turns a level into "speaking", with two thresholds so it doesn't flicker.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpeakingDetector(bool);

impl SpeakingDetector {
    pub fn update(&mut self, level: f32) -> bool {
        self.0 = level > if self.0 { SPEAKING_OFF } else { SPEAKING_ON };
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_jump_up_and_fall_slowly() {
        let mut meter = Meter::default();
        assert!((meter.update([0.1; 480].into_iter()) - 0.3).abs() < 1e-3);
        for _ in 0..10 {
            meter.update([0.0; 480].into_iter());
        }
        assert!((meter.level() - 0.3 * 0.37).abs() < 0.01);
        assert_eq!(meter.update([1.0; 480].into_iter()), 1.0);
        assert!(meter.update([].into_iter()) < 1.0);
    }

    #[test]
    fn speaking_does_not_flicker_between_the_thresholds() {
        let mut speaking = SpeakingDetector::default();
        assert!(!speaking.update(0.05));
        assert!(speaking.update(0.09));
        assert!(speaking.update(0.05));
        assert!(!speaking.update(0.03));
    }
}
