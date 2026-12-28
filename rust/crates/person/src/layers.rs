//! The few kinds of steps that the network is made of. Everything is worked out in eights,
//! in arrays of that length, so that a compiler makes SIMD of it by itself where a target
//! has that: there is no code for a certain processor here.
use crate::weights::Reader;

pub const LANES: usize = 8;
/// Eight values that lie beside each other.
pub type Lane = [f32; LANES];

/// What one step gives to the next: for each pixel a row of lanes.
pub struct Map {
    pub width: usize,
    pub height: usize,
    /// In lanes.
    pub depth: usize,
    pub values: Vec<Lane>,
}

impl Map {
    /// The same size with other values.
    fn with(&self, depth: usize, values: Vec<Lane>) -> Self {
        Self {
            width: self.width,
            height: self.height,
            depth,
            values,
        }
    }

    fn each(mut self, change: impl Fn(f32) -> f32) -> Self {
        for value in self.values.as_flattened_mut() {
            *value = change(*value);
        }
        self
    }

    pub fn positive(self) -> Self {
        self.each(|value| value.max(0.0))
    }

    /// `hard_swish`: nothing below -3, itself above 3, and a curve between them.
    pub fn swish(self) -> Self {
        self.each(|value| value * (value + 3.0).clamp(0.0, 6.0) / 6.0)
    }

    pub fn shares(self) -> Self {
        self.each(share)
    }

    pub fn plus(mut self, other: &Self) -> Self {
        for (value, more) in self.values.iter_mut().zip(&other.values) {
            for (value, more) in value.iter_mut().zip(more) {
                *value += more;
            }
        }
        self
    }

    /// Weighs what each pixel has with the same row of lanes.
    pub fn times(mut self, weights: &[Lane]) -> Self {
        for pixel in self.values.chunks_exact_mut(self.depth) {
            for (value, weight) in pixel.iter_mut().zip(weights) {
                for (value, weight) in value.iter_mut().zip(weight) {
                    *value *= weight;
                }
            }
        }
        self
    }

    /// The mean of all pixels, as a map with one.
    pub fn mean(&self) -> Self {
        let mut sums = vec![[0.0; LANES]; self.depth];
        for pixel in self.values.chunks_exact(self.depth) {
            for (sum, value) in sums.iter_mut().zip(pixel) {
                for (sum, value) in sum.iter_mut().zip(value) {
                    *sum += value;
                }
            }
        }
        let pixels = (self.width * self.height) as f32;
        let mean = Self {
            width: 1,
            height: 1,
            depth: self.depth,
            values: sums,
        };
        mean.each(|sum| sum / pixels)
    }

    /// Twice as wide and high, with soft steps between the pixels.
    pub fn doubled(&self) -> Self {
        let (width, height, depth) = (self.width * 2, self.height * 2, self.depth);
        let mut values = Vec::with_capacity(width * height * depth);
        let row = |y: usize| &self.values[y * self.width * depth..][..self.width * depth];
        let mut line = vec![[0.0; LANES]; self.width * depth];
        for y in 0..height {
            let (above, below, part) = between(y, self.height);
            for ((value, above), below) in line.iter_mut().zip(row(above)).zip(row(below)) {
                *value = mixed(above, below, part);
            }
            for x in 0..width {
                let (left, right, part) = between(x, self.width);
                let (left, right) = (&line[left * depth..][..depth], &line[right * depth..]);
                let pixel = left.iter().zip(right);
                values.extend(pixel.map(|(left, right)| mixed(left, right, part)));
            }
        }
        Self {
            width,
            height,
            depth,
            values,
        }
    }
}

/// The two of `count` pixels that a pixel of the doubled map lies between, and how far it
/// is towards the second.
fn between(at: usize, count: usize) -> (usize, usize, f32) {
    let (half, last) = (at / 2, count - 1);
    if at % 2 == 1 {
        (half, (half + 1).min(last), 0.25)
    } else if half == 0 {
        (0, 0, 0.0)
    } else {
        (half - 1, half, 0.75)
    }
}

fn mixed(from: &Lane, to: &Lane, part: f32) -> Lane {
    let mut mixed = *from;
    for (value, to) in mixed.iter_mut().zip(to) {
        *value += (to - *value) * part;
    }
    mixed
}

/// From 0 to 1.
pub fn share(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

/// Every output from every input of a pixel, with no other pixel in it.
pub struct Mix {
    inputs: usize,
    /// For eight outputs, the weights of the first input, of the second, and so on. Then
    /// the next eight.
    weights: Vec<Lane>,
    added: Vec<Lane>,
}

impl Mix {
    /// `outputs` is in lanes, and `inputs` is not.
    pub fn read(reader: &mut Reader, inputs: usize, outputs: usize) -> Self {
        Self {
            inputs,
            weights: reader.lanes(inputs * outputs),
            added: reader.lanes(outputs),
        }
    }

    pub fn of(&self, map: &Map) -> Map {
        map.with(self.added.len(), self.run(map.values.as_flattened()))
    }

    /// `values` has all inputs of one pixel after the other.
    pub fn run(&self, values: &[f32]) -> Vec<Lane> {
        let depth = self.added.len();
        let mut out = vec![[0.0; LANES]; values.len() / self.inputs * depth];
        // Four pixels at once keep a processor busy that can do the next sum before the
        // last is done.
        let pixels = values.chunks(self.inputs * 4);
        for (pixels, out) in pixels.zip(out.chunks_mut(depth * 4)) {
            let sides = self.weights.chunks_exact(self.inputs).zip(&self.added);
            for (at, (weights, added)) in sides.enumerate() {
                if pixels.len() == self.inputs * 4 {
                    let sums = four(pixels, weights, added);
                    for (pixel, sum) in out.chunks_exact_mut(depth).zip(sums) {
                        pixel[at] = sum;
                    }
                } else {
                    let pixels = pixels.chunks_exact(self.inputs);
                    for (pixel, inputs) in out.chunks_exact_mut(depth).zip(pixels) {
                        pixel[at] = one(inputs, weights, added);
                    }
                }
            }
        }
        out
    }
}

fn one(inputs: &[f32], weights: &[Lane], added: &Lane) -> Lane {
    let mut sum = *added;
    for (weights, input) in weights.iter().zip(inputs) {
        add(&mut sum, weights, *input);
    }
    sum
}

fn four(pixels: &[f32], weights: &[Lane], added: &Lane) -> [Lane; 4] {
    let inputs = weights.len();
    let (first, rest) = pixels.split_at(inputs);
    let (second, rest) = rest.split_at(inputs);
    let (third, fourth) = rest.split_at(inputs);
    let [mut a, mut b, mut c, mut d] = [*added; 4];
    let inputs = first.iter().zip(second).zip(third).zip(fourth);
    for (weights, (((first, second), third), fourth)) in weights.iter().zip(inputs) {
        add(&mut a, weights, *first);
        add(&mut b, weights, *second);
        add(&mut c, weights, *third);
        add(&mut d, weights, *fourth);
    }
    [a, b, c, d]
}

#[inline(always)]
fn add(sum: &mut Lane, weights: &Lane, input: f32) {
    for (sum, weight) in sum.iter_mut().zip(weights) {
        *sum += weight * input;
    }
}

/// Every output from the same input of the pixels around it.
pub struct Around {
    /// How wide and high the square around a pixel is.
    side: usize,
    /// 2 leaves out every other pixel.
    step: usize,
    weights: Vec<Lane>,
    added: Vec<Lane>,
}

impl Around {
    /// `depth` is in lanes.
    pub fn read(reader: &mut Reader, depth: usize, side: usize, step: usize) -> Self {
        Self {
            side,
            step,
            weights: reader.lanes(side * side * depth),
            added: reader.lanes(depth),
        }
    }

    pub fn of(&self, map: &Map) -> Map {
        let depth = map.depth;
        let (width, height) = (
            map.width.div_ceil(self.step),
            map.height.div_ceil(self.step),
        );
        let left = edge(map.width, width, self.side, self.step);
        let top = edge(map.height, height, self.side, self.step);
        let mut values = Vec::with_capacity(width * height * depth);
        for y in 0..height {
            for x in 0..width {
                let start = values.len();
                values.extend_from_slice(&self.added);
                let sums = &mut values[start..];
                for (row, weights) in self.weights.chunks_exact(self.side * depth).enumerate() {
                    let Some(row) = inside(y * self.step + row, top, map.height) else {
                        continue;
                    };
                    for (column, weights) in weights.chunks_exact(depth).enumerate() {
                        let Some(column) = inside(x * self.step + column, left, map.width) else {
                            continue;
                        };
                        let pixel = &map.values[(row * map.width + column) * depth..][..depth];
                        gather(sums, pixel, weights);
                    }
                }
            }
        }
        Map {
            width,
            height,
            depth,
            values,
        }
    }
}

/// How many pixels of the square stand out over the left or upper edge at first. If the
/// number is odd, one more does so on the other side.
pub fn edge(from: usize, to: usize, side: usize, step: usize) -> usize {
    ((to - 1) * step + side).saturating_sub(from) / 2
}

pub fn inside(at: usize, edge: usize, end: usize) -> Option<usize> {
    at.checked_sub(edge).filter(|at| *at < end)
}

fn gather(sums: &mut [Lane], pixel: &[Lane], weights: &[Lane]) {
    for ((sum, value), weight) in sums.iter_mut().zip(pixel).zip(weights) {
        for ((sum, value), weight) in sum.iter_mut().zip(value).zip(weight) {
            *sum += value * weight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(width: usize, height: usize, values: &[f32]) -> Map {
        Map {
            width,
            height,
            depth: 1,
            values: values.iter().map(|value| [*value; LANES]).collect(),
        }
    }

    fn firsts(map: &Map) -> Vec<f32> {
        map.values.iter().map(|lane| lane[0]).collect()
    }

    #[test]
    fn doubling_keeps_the_ends_and_goes_softly_between_them() {
        let wide = map(2, 1, &[0.0, 4.0]).doubled();
        assert_eq!((wide.width, wide.height), (4, 2));
        assert_eq!(firsts(&wide), [0.0, 1.0, 3.0, 4.0, 0.0, 1.0, 3.0, 4.0]);
        let high = map(1, 2, &[0.0, 4.0]).doubled();
        assert_eq!(firsts(&high), [0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 4.0, 4.0]);
    }

    #[test]
    fn a_square_around_a_pixel_ends_at_the_edge() {
        let around = |step| Around {
            side: 3,
            step,
            weights: vec![[1.0; LANES]; 9],
            added: vec![[0.5; LANES]],
        };
        let ones = map(4, 4, &[1.0; 16]);
        let all = around(1).of(&ones);
        assert_eq!(firsts(&all)[..4], [4.5, 6.5, 6.5, 4.5]);
        assert_eq!(firsts(&all)[4..8], [6.5, 9.5, 9.5, 6.5]);
        // Every other pixel: the square stands out on the right and below only.
        let some = around(2).of(&ones);
        assert_eq!((some.width, some.height), (2, 2));
        assert_eq!(firsts(&some), [9.5, 6.5, 6.5, 4.5]);
    }

    #[test]
    fn four_pixels_at_once_give_what_each_gives_alone() {
        let mix = Mix {
            inputs: 3,
            weights: (0..6).map(|at| [at as f32 - 2.0; LANES]).collect(),
            added: vec![[1.0; LANES], [-1.0; LANES]],
        };
        let values: Vec<f32> = (0..21).map(|at| (at * at % 7) as f32).collect();
        let pixels = values.as_chunks::<3>().0.iter();
        let alone: Vec<Lane> = pixels.flat_map(|pixel| mix.run(pixel)).collect();
        assert_eq!(mix.run(&values), alone);
        assert_eq!(alone.len(), 14);
    }

    #[test]
    fn curves_have_their_ends() {
        let line = || map(5, 1, &[-5.0, -3.0, -1.5, 3.0, 5.0]);
        assert_eq!(firsts(&line().swish()), [0.0, 0.0, -0.375, 3.0, 5.0]);
        assert_eq!(firsts(&line().positive()), [0.0, 0.0, 0.0, 3.0, 5.0]);
        assert_eq!(share(0.0), 0.5);
        assert!(share(20.0) > 0.999 && share(-20.0) < 0.001);
    }

    #[test]
    fn a_mean_is_one_pixel_that_weighs_the_others() {
        let map = map(2, 2, &[1.0, 2.0, 3.0, 6.0]);
        let mean = map.mean();
        assert_eq!((mean.width, mean.height, firsts(&mean)), (1, 1, vec![3.0]));
        assert_eq!(firsts(&map.times(&mean.values)), [3.0, 6.0, 9.0, 18.0]);
    }
}
