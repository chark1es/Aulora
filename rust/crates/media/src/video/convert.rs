//! Pixel conversions for cameras and the self-view. Decoded remote video and
//! shares use libyuv through the LiveKit adapter instead.

use super::{BgraFrame, I420Frame};

fn clip(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

impl I420Frame {
    /// Packed YUYV 4:2:2. Returns false, leaving the frame alone, when `data`
    /// is shorter than the size says.
    pub fn read_yuyv(&mut self, width: u32, height: u32, data: &[u8]) -> bool {
        let stride = width as usize * 2;
        if !width.is_multiple_of(2) || width == 0 || data.len() < stride * height as usize {
            return false;
        }
        self.reset(width, height);
        let half = self.chroma_width();
        for (row, line) in data.chunks_exact(stride).take(height as usize).enumerate() {
            let y = &mut self.y[row * width as usize..][..width as usize];
            for (y, pair) in y.iter_mut().zip(line.as_chunks::<2>().0) {
                *y = pair[0];
            }
            if row.is_multiple_of(2) {
                let u = &mut self.u[row / 2 * half..][..half];
                let v = &mut self.v[row / 2 * half..][..half];
                for ((u, v), four) in u.iter_mut().zip(v).zip(line.as_chunks::<4>().0) {
                    (*u, *v) = (four[1], four[3]);
                }
            }
        }
        true
    }

    /// Y, then interleaved UV at half size. Returns false when `data` is short.
    pub fn read_nv12(&mut self, width: u32, height: u32, data: &[u8]) -> bool {
        let luma = width as usize * height as usize;
        let chroma = width.div_ceil(2) as usize * height.div_ceil(2) as usize;
        if luma == 0 || data.len() < luma + chroma * 2 {
            return false;
        }
        self.reset(width, height);
        self.y.copy_from_slice(&data[..luma]);
        let pairs = data[luma..].as_chunks::<2>().0;
        for ((u, v), pair) in self.u.iter_mut().zip(&mut self.v).zip(pairs) {
            (*u, *v) = (pair[0], pair[1]);
        }
        true
    }

    /// Packed RGB in any order, `pixel` bytes apart, with red, green and blue at
    /// the given offsets. Returns false when `data` is short.
    pub fn read_rgb(
        &mut self,
        width: u32,
        height: u32,
        data: &[u8],
        pixel: usize,
        [red, green, blue]: [usize; 3],
    ) -> bool {
        let stride = width as usize * pixel;
        if stride == 0 || height == 0 || data.len() < stride * height as usize {
            return false;
        }
        self.reset(width, height);
        let half = self.chroma_width();
        for (row, line) in data.chunks_exact(stride).take(height as usize).enumerate() {
            for (column, at) in line.chunks_exact(pixel).enumerate() {
                let [r, g, b] = [red, green, blue].map(|offset| i32::from(at[offset]));
                self.y[row * width as usize + column] =
                    clip(((66 * r + 129 * g + 25 * b + 128) >> 8) + 16);
                if row.is_multiple_of(2) && column.is_multiple_of(2) {
                    let index = row / 2 * half + column / 2;
                    self.u[index] = clip(((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128);
                    self.v[index] = clip(((112 * r - 94 * g - 18 * b + 128) >> 8) + 128);
                }
            }
        }
        true
    }

    /// Writes this picture for the screen, mirrored if asked, reusing `out`.
    pub fn write_bgra(&self, out: &mut BgraFrame, mirror: bool) {
        let width = self.width as usize;
        (out.width, out.height) = (self.width, self.height);
        out.data.resize(width * self.height as usize * 4, 0);
        let half = self.chroma_width();
        for (row, line) in out.data.chunks_exact_mut((width * 4).max(1)).enumerate() {
            let y = &self.y[row * width..][..width];
            let u = &self.u[row / 2 * half..][..half];
            let v = &self.v[row / 2 * half..][..half];
            for (column, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let from = if mirror { width - 1 - column } else { column };
                let y = 298 * (i32::from(y[from]) - 16) + 128;
                let u = i32::from(u[from / 2]) - 128;
                let v = i32::from(v[from / 2]) - 128;
                pixel[0] = clip((y + 516 * u) >> 8);
                pixel[1] = clip((y - 100 * u - 208 * v) >> 8);
                pixel[2] = clip((y + 409 * v) >> 8);
                pixel[3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red on the left, blue on the right.
    fn halves() -> I420Frame {
        let mut rgb = vec![];
        for _ in 0..4 {
            for column in 0..8 {
                rgb.extend(if column < 4 { [255, 0, 0] } else { [0, 0, 255] });
            }
        }
        let mut frame = I420Frame::default();
        assert!(frame.read_rgb(8, 4, &rgb, 3, [0, 1, 2]));
        frame
    }

    fn near(pixel: &[u8], expected: [u8; 4]) {
        for (a, b) in pixel.iter().zip(expected) {
            assert!(a.abs_diff(b) <= 3, "{pixel:?} is not {expected:?}");
        }
    }

    #[test]
    fn colours_survive_the_round_trip_and_only_the_view_is_mirrored() {
        let frame = halves();
        let mut out = BgraFrame::default();
        frame.write_bgra(&mut out, false);
        near(&out.data[..4], [0, 0, 255, 255]);
        near(&out.data[28..32], [255, 0, 0, 255]);
        frame.write_bgra(&mut out, true);
        near(&out.data[..4], [255, 0, 0, 255]);
        assert_eq!(frame, halves());
    }

    #[test]
    fn camera_layouts_agree() {
        let expected = halves();
        let mut yuyv = vec![];
        for row in 0..4 {
            for column in (0..8).step_by(2) {
                let chroma = row / 2 * 4 + column / 2;
                yuyv.extend([
                    expected.y[row * 8 + column],
                    expected.u[chroma],
                    expected.y[row * 8 + column + 1],
                    expected.v[chroma],
                ]);
            }
        }
        let mut frame = I420Frame::default();
        assert!(frame.read_yuyv(8, 4, &yuyv));
        assert_eq!(frame, expected);

        let mut nv12 = expected.y.clone();
        for (u, v) in expected.u.iter().zip(&expected.v) {
            nv12.extend([*u, *v]);
        }
        let mut frame = I420Frame::default();
        assert!(frame.read_nv12(8, 4, &nv12));
        assert_eq!(frame, expected);
    }

    #[test]
    fn a_short_buffer_is_refused() {
        let mut frame = I420Frame::default();
        assert!(!frame.read_yuyv(8, 4, &[0; 63]));
        assert!(!frame.read_nv12(8, 4, &[0; 47]));
        assert!(!frame.read_rgb(8, 4, &[0; 95], 3, [0, 1, 2]));
        assert!(!frame.read_yuyv(0, 0, &[]));
        assert_eq!(frame, I420Frame::default());
    }
}
