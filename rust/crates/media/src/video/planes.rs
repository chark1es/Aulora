//! Decoded pictures as they come, for an app that draws them itself, as on phones.

/// How far a picture has to be turned clockwise to stand upright. Phones send what the
/// sensor sees, and say how they were held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Rotation {
    /// From degrees, as Android and `AVCaptureConnection` have them. Anything between is
    /// rounded to the nearest quarter.
    pub fn from_degrees(degrees: i32) -> Self {
        match (degrees.rem_euclid(360) + 45) / 90 {
            1 => Self::Quarter,
            2 => Self::Half,
            3 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }

    /// Whether width and height change places.
    pub fn is_sideways(self) -> bool {
        matches!(self, Self::Quarter | Self::ThreeQuarters)
    }

    pub fn upright(self, (width, height): (u32, u32)) -> (u32, u32) {
        if self.is_sideways() {
            (height, width)
        } else {
            (width, height)
        }
    }
}

/// Planar YUV 4:2:0 in the BT.601 studio range, in memory that is only there for the call
/// that brought it. Copy it once, to where it is drawn from.
#[derive(Clone, Copy, Debug)]
pub struct Planes<'a> {
    /// Before it is turned.
    pub width: u32,
    pub height: u32,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    /// Bytes from one row to the next, of each plane.
    pub strides: [usize; 3],
    /// Turn it by this first.
    pub rotation: Rotation,
    /// Then swap left and right: the person sees themselves as in a mirror.
    pub mirror: bool,
}

impl Planes<'_> {
    /// Copies it as NV12, such as into the two planes of a `CVPixelBuffer` with
    /// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`. It isn't turned: whoever draws it
    /// does that. Returns false, and writes nothing, if there isn't room for it.
    pub fn write_nv12(
        &self,
        luma: &mut [u8],
        luma_stride: usize,
        chroma: &mut [u8],
        chroma_stride: usize,
    ) -> bool {
        let (width, height) = (self.width as usize, self.height as usize);
        let (half, rows) = (width.div_ceil(2), height.div_ceil(2));
        // The last row may be shorter than a whole stride.
        let holds = |plane: usize, stride: usize, row: usize, rows: usize| {
            stride >= row && plane >= stride * (rows - 1) + row
        };
        if width == 0
            || height == 0
            || !holds(luma.len(), luma_stride, width, height)
            || !holds(chroma.len(), chroma_stride, half * 2, rows)
            || !holds(self.y.len(), self.strides[0], width, height)
            || !holds(self.u.len(), self.strides[1], half, rows)
            || !holds(self.v.len(), self.strides[2], half, rows)
        {
            return false;
        }
        let from = self.y.chunks(self.strides[0]);
        for (to, from) in luma.chunks_mut(luma_stride).zip(from).take(height) {
            to[..width].copy_from_slice(&from[..width]);
        }
        let u = self.u.chunks(self.strides[1]);
        let v = self.v.chunks(self.strides[2]);
        for (to, (u, v)) in chroma.chunks_mut(chroma_stride).zip(u.zip(v)).take(rows) {
            let pairs = to[..half * 2].as_chunks_mut::<2>().0;
            for ((pair, u), v) in pairs.iter_mut().zip(u).zip(v) {
                *pair = [*u, *v];
            }
        }
        true
    }
}

/// Gets each new picture of a tile, on a media thread. It has to be quick, since the next
/// picture waits for it. It may not call the engine, nor wait for a thread that does: both would
/// wait for each other for good.
pub type PlaneSink = Box<dyn FnMut(Planes<'_>) + Send>;

/// Turns four bytes for each pixel. `out` is as large as `flat`.
pub(crate) fn turn(flat: &[u8], (width, height): (u32, u32), rotation: Rotation, out: &mut [u8]) {
    let (width, height) = (width as usize, height as usize);
    for (index, pixel) in flat.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (index % width, index / width);
        let to = match rotation {
            Rotation::None => index,
            Rotation::Quarter => x * height + (height - 1 - y),
            Rotation::Half => width * height - 1 - index,
            Rotation::ThreeQuarters => (width - 1 - x) * height + y,
        };
        out[to * 4..to * 4 + 4].copy_from_slice(pixel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_become_quarters() {
        for (degrees, rotation) in [
            (0, Rotation::None),
            (90, Rotation::Quarter),
            (180, Rotation::Half),
            (270, Rotation::ThreeQuarters),
            (-90, Rotation::ThreeQuarters),
            (359, Rotation::None),
            (450, Rotation::Quarter),
        ] {
            assert_eq!(Rotation::from_degrees(degrees), rotation, "{degrees}");
        }
        assert_eq!(Rotation::Quarter.upright((4, 2)), (2, 4));
        assert_eq!(Rotation::Half.upright((4, 2)), (4, 2));
    }

    #[test]
    fn planes_become_nv12_with_the_strides_of_both_sides() {
        // Three wide and three high, with a byte of nothing after each row.
        let planes = Planes {
            width: 3,
            height: 3,
            y: &[1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9],
            u: &[10, 11, 0, 12, 13],
            v: &[20, 21, 0, 22, 23],
            strides: [4, 3, 3],
            rotation: Rotation::None,
            mirror: false,
        };
        let (mut luma, mut chroma) = ([0; 15], [0; 10]);
        assert!(planes.write_nv12(&mut luma, 5, &mut chroma, 5));
        assert_eq!(luma, [1, 2, 3, 0, 0, 4, 5, 6, 0, 0, 7, 8, 9, 0, 0]);
        assert_eq!(chroma, [10, 20, 11, 21, 0, 12, 22, 13, 23, 0]);
        let mut small = [0; 8];
        assert!(!planes.write_nv12(&mut small, 3, &mut chroma, 5));
        assert!(!planes.write_nv12(&mut luma, 2, &mut chroma, 5));
        assert_eq!(small, [0; 8]);
    }

    #[test]
    fn a_turn_puts_the_corner_where_it_belongs() {
        // Two wide and one high: A left of B.
        let (a, b) = ([1; 4], [2; 4]);
        let flat = [a, b].concat();
        for (rotation, expected) in [
            (Rotation::None, [a, b]),
            (Rotation::Quarter, [a, b]),
            (Rotation::Half, [b, a]),
            (Rotation::ThreeQuarters, [b, a]),
        ] {
            let mut out = vec![0; 8];
            turn(&flat, (2, 1), rotation, &mut out);
            assert_eq!(out, expected.concat(), "{rotation:?}");
        }
    }
}
