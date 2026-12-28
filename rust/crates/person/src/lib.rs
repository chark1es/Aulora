//! Finds the person in front of a camera, for a background that is blurred or replaced.
//!
//! A picture goes in and a mask comes out, and that is all: there is no camera, no
//! drawing, no thread and no clock. It is the model that 1.x has, Google's Selfie
//! Segmenter for wide pictures, worked out by plain Rust instead of a runtime.
mod layers;
mod net;
mod pace;
mod weights;

pub use pace::Pace;

/// Scale the camera's picture to this, whatever its form is.
pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 144;
/// Of a mask, in bytes. A picture has three times as many.
pub const SIZE: usize = WIDTH * HEIGHT;

/// The network, ready to look at pictures. It keeps nothing of them, so one can be used
/// for several cameras.
pub struct Finder(net::Net);

impl Default for Finder {
    fn default() -> Self {
        Self(net::Net::read())
    }
}

impl Finder {
    /// `rgb` has the pixels row by row. `mask` gets how sure it is that each of them is
    /// part of a person, from 0 to 255. Returns false, and leaves the mask alone, if one
    /// of them doesn't have its size.
    pub fn find(&self, rgb: &[u8], mask: &mut [u8]) -> bool {
        if rgb.len() != SIZE * 3 || mask.len() != SIZE {
            return false;
        }
        for (value, sure) in mask.iter_mut().zip(self.0.run(rgb)) {
            *value = (sure * 255.0).round() as u8;
        }
        true
    }
}
