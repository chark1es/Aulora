//! Picture formats.

/// Planar YUV 4:2:0, tightly packed, in the BT.601 studio range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct I420Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl I420Frame {
    pub fn new(width: u32, height: u32) -> Self {
        let mut frame = Self::default();
        frame.reset(width, height);
        frame
    }

    /// Changes the size, keeping the memory. New frames are black.
    pub fn reset(&mut self, width: u32, height: u32) {
        (self.width, self.height) = (width, height);
        let chroma = self.chroma_width() * self.chroma_height();
        self.y.resize(width as usize * height as usize, 16);
        self.u.resize(chroma, 128);
        self.v.resize(chroma, 128);
    }

    pub fn chroma_width(&self) -> usize {
        self.width.div_ceil(2) as usize
    }

    pub fn chroma_height(&self) -> usize {
        self.height.div_ceil(2) as usize
    }
}

/// Four bytes a pixel, blue first, which is what GPUI uploads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BgraFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// A captured picture on its way to the encoder.
#[derive(Clone, Copy, Debug)]
pub enum Picture<'a> {
    I420(&'a I420Frame),
    Bgra {
        width: u32,
        height: u32,
        /// Bytes from one row to the next.
        stride: usize,
        data: &'a [u8],
    },
}

impl Picture<'_> {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::I420(frame) => (frame.width, frame.height),
            Self::Bgra { width, height, .. } => (*width, *height),
        }
    }
}
