//! The noise gate: silence below a level, with hysteresis and soft edges.

use super::{FRAME, RATE};

/// How far below the opening level it closes, so speech near it doesn't chop.
const HYSTERESIS_DB: f32 = 8.0;
/// Stays open between words.
const HOLD_FRAMES: u32 = 20;
const ATTACK_MS: f32 = 3.0;
const RELEASE_MS: f32 = 60.0;

/// The opening level for the 0 to 1 slider, as in 1.x. Zero means no gate.
pub(super) fn open_level_db(threshold: f32) -> Option<f32> {
    (threshold > 0.0).then(|| -75.0 + threshold.min(1.0) * 45.0)
}

#[derive(Default)]
pub(super) struct Gate {
    open: bool,
    hold: u32,
    gain: f32,
}

impl Gate {
    pub(super) fn process(&mut self, frame: &mut [f32], threshold: f32) {
        let Some(level) = open_level_db(threshold) else {
            self.gain = 1.0;
            return;
        };
        let power = frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32;
        let db = 10.0 * power.max(1e-12).log10();
        if db >= level {
            self.open = true;
            self.hold = HOLD_FRAMES;
        } else if db < level - HYSTERESIS_DB {
            self.hold = self.hold.saturating_sub(1);
            self.open &= self.hold > 0;
        }
        let (target, ms) = if self.open {
            (1.0, ATTACK_MS)
        } else {
            (0.0, RELEASE_MS)
        };
        let step = 1_000.0 / (ms * RATE as f32);
        for sample in frame {
            self.gain += (target - self.gain).clamp(-step, step);
            *sample *= self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amplitude: f32) -> Vec<f32> {
        (0..FRAME)
            .map(|i| amplitude * (i as f32 * 0.1).sin())
            .collect()
    }

    fn after(gate: &mut Gate, frames: usize, amplitude: f32, threshold: f32) -> f32 {
        let mut last = vec![];
        for _ in 0..frames {
            last = tone(amplitude);
            gate.process(&mut last, threshold);
        }
        last.iter().fold(0.0, |peak: f32, s| peak.max(s.abs()))
    }

    #[test]
    fn it_opens_for_speech_and_closes_on_noise() {
        let mut gate = Gate::default();
        // 0.5 opens at -52.5 dB.
        assert_eq!(after(&mut gate, 5, 0.0005, 0.5), 0.0);
        assert!(after(&mut gate, 2, 0.2, 0.5) > 0.19);
        assert!(after(&mut gate, 5, 0.0005, 0.5) > 0.0, "held between words");
        assert_eq!(after(&mut gate, 40, 0.0005, 0.5), 0.0);
    }

    #[test]
    fn a_level_between_the_two_thresholds_keeps_its_state() {
        // 0.0025 of peak is about -55 dB: under the opening level only.
        let mut gate = Gate::default();
        assert_eq!(after(&mut gate, 30, 0.0025, 0.5), 0.0);
        after(&mut gate, 2, 0.2, 0.5);
        assert!(after(&mut gate, 60, 0.0025, 0.5) > 0.002);
    }

    #[test]
    fn zero_turns_it_off() {
        let mut gate = Gate::default();
        assert!(after(&mut gate, 1, 0.0005, 0.0) > 0.0004);
    }
}
