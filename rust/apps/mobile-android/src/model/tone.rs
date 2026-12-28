//! The synthetic sound that the audio check plays, and a detector for it.

use std::f64::consts::TAU;

pub const RATE: usize = 48_000;
/// Samples in 20 ms.
pub const BLOCK: usize = RATE / 50;
/// Eight whole waves fit in a block, so blocks join without a click and the
/// detector sees nothing of it in other frequencies.
const FREQUENCY: usize = 400;

pub fn fill(block: &mut [i16]) {
    for (index, sample) in block.iter_mut().enumerate() {
        let angle = TAU * (index * FREQUENCY % RATE) as f64 / RATE as f64;
        *sample = (angle.sin() * 0.2 * f64::from(i16::MAX)) as i16;
    }
}

/// How much of a block's energy is the tone, in thousandths. Silence has none.
pub fn share(block: &[i16]) -> u32 {
    let (mut sine, mut cosine, mut energy) = (0.0, 0.0, 0.0);
    for (index, &sample) in block.iter().enumerate() {
        let angle = TAU * (index * FREQUENCY % RATE) as f64 / RATE as f64;
        let sample = f64::from(sample);
        sine += sample * angle.sin();
        cosine += sample * angle.cos();
        energy += sample * sample;
    }
    if energy == 0.0 {
        return 0;
    }
    let tone = 2.0 * (sine * sine + cosine * cosine) / block.len() as f64;
    (1000.0 * tone / energy).round().clamp(0.0, 1000.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_detector_hears_the_tone_at_any_phase_and_nothing_else() {
        let mut tone = [0; BLOCK * 2];
        fill(&mut tone);
        for start in [0, 7, 60, 333] {
            assert!(share(&tone[start..start + BLOCK]) > 990);
        }
        assert_eq!(share(&[0; BLOCK]), 0);
        let other: Vec<i16> = (0..BLOCK)
            .map(|i| ((TAU * i as f64 * 1000.0 / RATE as f64).sin() * 8000.0) as i16)
            .collect();
        assert!(share(&other) < 10);
        // A deterministic hiss, which spreads its energy over every frequency.
        let mut seed = 1_u32;
        let noise: Vec<i16> = (0..BLOCK)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 18) as i16 - 8192
            })
            .collect();
        assert!(share(&noise) < 50);
    }
}
