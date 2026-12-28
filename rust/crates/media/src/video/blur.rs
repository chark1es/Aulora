//! Background blur and replacement (V13): the compositing, without a model.
//!
//! A [`Segmenter`] finds the person: [`super::covers`] has it for computers. Without one
//! the camera stays off, and the engine says that the effect is unavailable. A computer
//! that can't keep up gets no camera either. The room is never sent without its cover.

use std::time::{Duration, Instant};

use aulora_person::Pace;

use super::I420Frame;
use crate::settings::BlurStrength;

pub const MASK_WIDTH: usize = 256;
pub const MASK_HEIGHT: usize = 144;
pub const MASK_SIZE: usize = MASK_WIDTH * MASK_HEIGHT;

/// How much of each new mask is taken, so that edges don't flicker.
const SMOOTHING: f32 = 0.6;

/// Finds the person in a picture.
pub trait Segmenter: Send {
    /// Gets a 256 by 144 RGB picture and fills in how likely each pixel is part
    /// of the person, 0 to 255. Returns false when it has no answer, and the
    /// last mask stays.
    fn segment(&mut self, rgb: &[u8], at: Duration, mask: &mut [u8; MASK_SIZE]) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Backdrop {
    Blur(BlurStrength),
    /// It fills the picture, and what is too wide or too high for that is left out.
    Image(I420Frame),
}

pub struct BackgroundEffect {
    segmenter: Box<dyn Segmenter>,
    backdrop: Backdrop,
    /// Of an image, the part with the shape of the camera's picture, and that picture's size.
    fitted: Option<((u32, u32), I420Frame)>,
    mask: Box<[u8; MASK_SIZE]>,
    fresh: Box<[u8; MASK_SIZE]>,
    has_mask: bool,
    rgb: Vec<u8>,
    small: [Vec<u8>; 3],
    scratch: Vec<u8>,
    started: Instant,
    pace: Pace,
}

impl BackgroundEffect {
    pub fn new(segmenter: Box<dyn Segmenter>, backdrop: Backdrop) -> Self {
        Self {
            segmenter,
            backdrop,
            fitted: None,
            mask: Box::new([255; MASK_SIZE]),
            fresh: Box::new([0; MASK_SIZE]),
            has_mask: false,
            rgb: vec![0; MASK_SIZE * 3],
            small: Default::default(),
            scratch: Vec::new(),
            started: Instant::now(),
            pace: Pace::default(),
        }
    }

    pub fn set_backdrop(&mut self, backdrop: Backdrop) {
        self.backdrop = backdrop;
        self.fitted = None;
    }

    /// This computer can't keep up, and that stays so. The camera has to go off.
    pub fn is_too_slow(&self) -> bool {
        self.pace.is_too_slow()
    }

    /// Replaces everything but the person. Until the first mask arrives the
    /// whole picture is covered: showing the room for a moment would defeat the
    /// point.
    pub fn apply(&mut self, frame: &mut I420Frame) {
        let begun = Instant::now();
        if self.pace.is_due() {
            self.segment(frame);
        }
        self.composite(frame);
        self.pace.took(begun.elapsed().as_secs_f32() * 1_000.0);
    }

    fn segment(&mut self, frame: &I420Frame) {
        let (width, height) = (frame.width as usize, frame.height as usize);
        let half = frame.chroma_width();
        for (index, pixel) in self.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let x = (index % MASK_WIDTH * 2 + 1) * width / (MASK_WIDTH * 2);
            let y = (index / MASK_WIDTH * 2 + 1) * height / (MASK_HEIGHT * 2);
            let luma = 298 * (i32::from(frame.y[y * width + x]) - 16) + 128;
            let u = i32::from(frame.u[y / 2 * half + x / 2]) - 128;
            let v = i32::from(frame.v[y / 2 * half + x / 2]) - 128;
            pixel[0] = ((luma + 409 * v) >> 8).clamp(0, 255) as u8;
            pixel[1] = ((luma - 100 * u - 208 * v) >> 8).clamp(0, 255) as u8;
            pixel[2] = ((luma + 516 * u) >> 8).clamp(0, 255) as u8;
        }
        let at = self.started.elapsed();
        if !self.segmenter.segment(&self.rgb, at, &mut self.fresh) {
            return;
        }
        if self.has_mask {
            for (old, new) in self.mask.iter_mut().zip(self.fresh.iter()) {
                let before = f32::from(*old);
                *old = (before + (f32::from(*new) - before) * SMOOTHING).round() as u8;
            }
        } else {
            self.mask.copy_from_slice(&*self.fresh);
            self.has_mask = true;
        }
    }

    fn composite(&mut self, frame: &mut I420Frame) {
        if let Backdrop::Image(image) = &self.backdrop {
            let camera = (frame.width, frame.height);
            if self.fitted.as_ref().is_none_or(|(size, _)| *size != camera) {
                self.fitted = Some((camera, fit(image, camera)));
            }
        }
        let size = (frame.width as usize, frame.height as usize);
        let chroma = (frame.chroma_width(), frame.chroma_height());
        let mask = self.has_mask.then_some(&*self.mask);
        let planes = [&mut frame.y, &mut frame.u, &mut frame.v];
        for (index, plane) in planes.into_iter().enumerate() {
            let size = if index == 0 { size } else { chroma };
            match &self.backdrop {
                Backdrop::Blur(strength) => {
                    // A smaller copy is cheaper to blur and looks the same. The
                    // colour planes are already half size.
                    let scale = if index == 0 { 4 } else { 2 };
                    let small = &mut self.small[index];
                    let reduced = shrink(plane, size, scale, small);
                    let (passes, radius) = match strength {
                        BlurStrength::Light => (2, 3),
                        BlurStrength::Strong => (3, 7),
                    };
                    for _ in 0..passes {
                        box_blur(small, reduced, radius, &mut self.scratch);
                    }
                    blend(plane, size, mask, small, reduced);
                }
                Backdrop::Image(image) => {
                    let image = self.fitted.as_ref().map_or(image, |(_, image)| image);
                    let (source, reduced) = match index {
                        0 => (&image.y, (image.width as usize, image.height as usize)),
                        1 => (&image.u, (image.chroma_width(), image.chroma_height())),
                        _ => (&image.v, (image.chroma_width(), image.chroma_height())),
                    };
                    blend(plane, size, mask, source, reduced);
                }
            }
        }
    }
}

/// The largest part around the middle of `image` that has the shape of `to`.
fn fit(image: &I420Frame, to: (u32, u32)) -> I420Frame {
    if image.width < 2 || image.height < 2 || to.0 == 0 || to.1 == 0 {
        return image.clone();
    }
    // Even, so that the colours stay where they are.
    let side = |own: u32, other: u32, shape: (u32, u32)| {
        let wanted = u64::from(other) * u64::from(shape.0) / u64::from(shape.1);
        (wanted.min(u64::from(own)).max(2) as usize) & !1
    };
    let wide = side(image.width, image.height, to);
    let high = side(image.height, image.width, (to.1, to.0));
    let left = ((image.width as usize - wide) / 2) & !1;
    let top = ((image.height as usize - high) / 2) & !1;
    let cut = |plane: &[u8], stride: usize, scale: usize| {
        let rows = plane.chunks_exact(stride).skip(top / scale);
        rows.take(high / scale)
            .flat_map(|row| &row[left / scale..(left + wide) / scale])
            .copied()
            .collect::<Vec<u8>>()
    };
    I420Frame {
        width: wide as u32,
        height: high as u32,
        y: cut(&image.y, image.width as usize, 1),
        u: cut(&image.u, image.chroma_width(), 2),
        v: cut(&image.v, image.chroma_width(), 2),
        rotation: image.rotation,
    }
}

/// Averages blocks of `scale` by `scale`. Returns the new size.
fn shrink(
    plane: &[u8],
    (width, height): (usize, usize),
    scale: usize,
    out: &mut Vec<u8>,
) -> (usize, usize) {
    let (small_width, small_height) = (width.div_ceil(scale), height.div_ceil(scale));
    out.clear();
    for top in (0..height).step_by(scale) {
        for left in (0..width).step_by(scale) {
            let (bottom, right) = ((top + scale).min(height), (left + scale).min(width));
            let sum: u32 = (top..bottom)
                .flat_map(|row| &plane[row * width + left..row * width + right])
                .map(|value| u32::from(*value))
                .sum();
            out.push((sum / ((bottom - top) * (right - left)) as u32) as u8);
        }
    }
    (small_width, small_height)
}

/// One horizontal and one vertical box blur. Repeated, it comes close to a
/// Gaussian, and its cost doesn't depend on the radius.
fn box_blur(
    plane: &mut [u8],
    (width, height): (usize, usize),
    radius: usize,
    scratch: &mut Vec<u8>,
) {
    scratch.clear();
    scratch.resize(plane.len(), 0);
    blur_lines(plane, scratch, (height, width), (width, 1), radius);
    blur_lines(scratch, plane, (width, height), (1, width), radius);
}

fn blur_lines(
    from: &[u8],
    to: &mut [u8],
    (lines, length): (usize, usize),
    (line_step, step): (usize, usize),
    radius: usize,
) {
    let window = (radius * 2 + 1) as u32;
    for line in 0..lines {
        let at = |index: usize| line * line_step + index.min(length - 1) * step;
        // The edge repeats outwards.
        let mut sum = u32::from(from[at(0)]) * (radius as u32 + 1);
        for index in 1..=radius {
            sum += u32::from(from[at(index)]);
        }
        for index in 0..length {
            to[at(index)] = (sum / window) as u8;
            sum += u32::from(from[at(index + radius + 1)]);
            sum -= u32::from(from[at(index.saturating_sub(radius))]);
        }
    }
}

/// Puts `back`, scaled to fit, behind the person.
fn blend(
    plane: &mut [u8],
    (width, height): (usize, usize),
    mask: Option<&[u8; MASK_SIZE]>,
    back: &[u8],
    back_size: (usize, usize),
) {
    if back_size.0 == 0 || back_size.1 == 0 || width == 0 {
        return;
    }
    for (row, line) in plane.chunks_exact_mut(width).enumerate() {
        let back_row = Row::new(back, back_size, row, height);
        let mask_row = mask.map(|mask| Row::new(mask, (MASK_WIDTH, MASK_HEIGHT), row, height));
        for (column, value) in line.iter_mut().enumerate() {
            let person = mask_row
                .as_ref()
                .map_or(0, |mask| edge(mask.at(column, width)));
            if person == 256 {
                continue;
            }
            let behind = back_row.at(column, width);
            let front = u32::from(*value);
            *value = ((front * person + behind * (256 - person)) >> 8) as u8;
        }
    }
}

/// A smooth step from background to person, 0 to 256: certain at both ends and
/// soft between, as in 1.x's shader.
fn edge(confidence: u32) -> u32 {
    const LOW: u32 = 89; // 0.35
    const HIGH: u32 = 191; // 0.75
    if confidence >= HIGH {
        return 256;
    }
    let t = confidence.saturating_sub(LOW) * 256 / (HIGH - LOW);
    (t * t * (768 - 2 * t)) >> 16
}

/// Reads one row of a scaled plane with linear filtering.
struct Row<'a> {
    above: &'a [u8],
    below: &'a [u8],
    weight: u32,
    width: usize,
}

impl<'a> Row<'a> {
    fn new(plane: &'a [u8], size: (usize, usize), row: usize, rows: usize) -> Self {
        let (top, weight) = position(row, rows, size.1);
        let line = |index: usize| &plane[index * size.0..][..size.0];
        Self {
            above: line(top),
            below: line((top + 1).min(size.1 - 1)),
            weight,
            width: size.0,
        }
    }

    fn at(&self, column: usize, columns: usize) -> u32 {
        let (left, weight) = position(column, columns, self.width);
        let right = (left + 1).min(self.width - 1);
        let mix =
            |line: &[u8]| u32::from(line[left]) * (256 - weight) + u32::from(line[right]) * weight;
        (mix(self.above) * (256 - self.weight) + mix(self.below) * self.weight) >> 16
    }
}

/// Where the middle of pixel `index` of `count` falls among `size` pixels, and
/// how far towards the next one, in 1/256.
fn position(index: usize, count: usize, size: usize) -> (usize, u32) {
    let scaled = ((index * 2 + 1) * size * 128 / count).saturating_sub(128);
    let whole = (scaled / 256).min(size - 1);
    (whole, (scaled % 256) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says that the left half of the picture is the person.
    struct LeftHalf {
        calls: u32,
        answer: bool,
    }
    impl Segmenter for LeftHalf {
        fn segment(&mut self, rgb: &[u8], _: Duration, mask: &mut [u8; MASK_SIZE]) -> bool {
            assert_eq!(rgb.len(), MASK_SIZE * 3);
            self.calls += 1;
            for (index, value) in mask.iter_mut().enumerate() {
                *value = if index % MASK_WIDTH < MASK_WIDTH / 2 {
                    255
                } else {
                    0
                };
            }
            self.answer
        }
    }

    /// One-pixel stripes: any blur flattens them.
    fn stripes() -> I420Frame {
        let mut frame = I420Frame::new(640, 360);
        for (index, y) in frame.y.iter_mut().enumerate() {
            *y = if index.is_multiple_of(2) { 40 } else { 200 };
        }
        frame
    }

    fn effect(answer: bool, backdrop: Backdrop) -> BackgroundEffect {
        BackgroundEffect::new(Box::new(LeftHalf { calls: 0, answer }), backdrop)
    }

    #[test]
    fn the_person_stays_sharp_and_the_room_does_not() {
        for strength in [BlurStrength::Light, BlurStrength::Strong] {
            let mut frame = stripes();
            effect(true, Backdrop::Blur(strength)).apply(&mut frame);
            let row = &frame.y[100 * 640..101 * 640];
            assert_eq!(row[..300], stripes().y[..300]);
            for value in &row[340..] {
                assert!(value.abs_diff(120) <= 2, "{value}");
            }
        }
    }

    #[test]
    fn nothing_of_the_room_shows_before_the_first_mask() {
        let mut frame = stripes();
        effect(false, Backdrop::Blur(BlurStrength::Strong)).apply(&mut frame);
        assert!(frame.y.iter().all(|value| value.abs_diff(120) <= 2));
    }

    #[test]
    fn an_image_replaces_the_room() {
        let mut image = I420Frame::new(16, 9);
        image.y.fill(77);
        image.u.fill(33);
        let mut frame = stripes();
        effect(true, Backdrop::Image(image)).apply(&mut frame);
        assert_eq!(frame.y[100 * 640 + 600], 77);
        assert_eq!(frame.u[50 * 320 + 300], 33);
        assert_eq!(frame.u[50 * 320 + 10], 128);
    }

    #[test]
    fn an_image_of_another_shape_loses_its_edges_and_is_never_squeezed() {
        // Its outer columns are dark, and only the middle has the camera's shape.
        let mut wide = I420Frame::new(64, 18);
        for (index, y) in wide.y.iter_mut().enumerate() {
            *y = if (16..48).contains(&(index % 64)) {
                200
            } else {
                20
            };
        }
        let part = fit(&wide, (1280, 720));
        assert_eq!((part.width, part.height), (32, 18));
        assert!(part.y.iter().all(|value| *value == 200));
        assert_eq!(
            (part.y.len(), part.u.len(), part.v.len()),
            (32 * 18, 16 * 9, 16 * 9)
        );
        let high = fit(&I420Frame::new(37, 91), (640, 480));
        assert_eq!((high.width, high.height), (36, 26));
        assert_eq!(high.u.len(), 18 * 13);
        // Too small to cut, and it is stretched as it is.
        assert_eq!(fit(&I420Frame::new(1, 9), (640, 480)).height, 9);
        let mut frame = stripes();
        effect(true, Backdrop::Image(wide)).apply(&mut frame);
        assert_eq!(frame.y[100 * 640 + 639], 200);
    }

    #[test]
    fn blur_keeps_a_flat_picture_flat_up_to_its_edges() {
        let mut plane = vec![90; 20 * 5];
        box_blur(&mut plane, (20, 5), 7, &mut vec![]);
        assert!(plane.iter().all(|value| *value == 90));
    }
}
