//! What the network has learned. `data/convert.py` wrote it, in the order of `net.rs`.
use crate::layers::{LANES, Lane};

const WEIGHTS: &[u8] = include_bytes!("weights.bin");

pub struct Reader(&'static [u8]);

impl Reader {
    pub fn new() -> Self {
        Self(WEIGHTS)
    }

    pub fn lanes(&mut self, count: usize) -> Vec<Lane> {
        let (these, rest) = self.0.split_at(count * LANES * 2);
        self.0 = rest;
        let lanes = these.as_chunks::<{ LANES * 2 }>().0;
        lanes
            .iter()
            .map(|bytes| {
                let mut lane = [0.0; LANES];
                for (value, bytes) in lane.iter_mut().zip(bytes.as_chunks::<2>().0) {
                    *value = wide(u16::from_le_bytes(*bytes));
                }
                lane
            })
            .collect()
    }

    /// Whether the network took all of it, and so each number at its place.
    pub fn is_done(&self) -> bool {
        self.0.is_empty()
    }
}

/// A number of 16 bits in 32. None of the weights is infinite.
fn wide(half: u16) -> f32 {
    let sign = if half >> 15 == 1 { -1.0 } else { 1.0 };
    let (power, part) = (u32::from((half >> 10) & 31), u32::from(half & 1023));
    let size = if power == 0 {
        // The smallest ones have no leading 1. This is 2 to the power of -24.
        part as f32 * f32::from_bits(103 << 23)
    } else {
        f32::from_bits(((power + 112) << 23) | (part << 13))
    };
    sign * size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_numbers_become_wide_ones() {
        let known = [
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3555, 0.333_251_95),
            (0x7bff, 65_504.0),
            (0x0400, 0.000_061_035_156),
            (0x0001, 5.960_464_5e-8),
            (0x0000, 0.0),
        ];
        for (half, expected) in known {
            assert_eq!(wide(half), expected, "{half:#x}");
        }
    }
}
