//! Finds the person in the camera's picture, for a program of its own beside the page. There
//! is no `wasm-bindgen` in it, so whatever thread draws the background can run it.
//!
//! `build.sh` makes it with SIMD, which `aulora-person` explains.
use aulora_person::{Finder, Pace, SIZE};

/// How much of each new mask is taken, as in 1.x. Otherwise the edge of a person flickers.
const NEW: f32 = 0.6;

/// One camera.
pub struct Cover {
    finder: Finder,
    pace: Pace,
    picture: Vec<u8>,
    found: Vec<u8>,
    /// Nothing until the first picture was looked at. Then cover all of it.
    mask: Option<Vec<u8>>,
}

impl Default for Cover {
    fn default() -> Self {
        Self {
            finder: Finder::default(),
            pace: Pace::default(),
            picture: vec![0; SIZE * 4],
            found: vec![0; SIZE],
            mask: None,
        }
    }
}

impl Cover {
    /// Whether to look for the person in the next picture.
    pub fn is_due(&self) -> bool {
        self.pace.is_due()
    }

    /// How long all of the work for a picture took, in milliseconds. True if this computer
    /// can't keep up.
    pub fn took(&mut self, milliseconds: f32) -> bool {
        self.pace.took(milliseconds);
        self.pace.is_too_slow()
    }

    /// Looks at what is in `picture`, as a canvas gives it: red, green, blue and one more.
    pub fn look(&mut self) {
        let pixels = self.picture.as_chunks::<4>().0.iter();
        let rgb: Vec<u8> = pixels.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect();
        if !self.finder.find(&rgb, &mut self.found) {
            return;
        }
        let Some(mask) = &mut self.mask else {
            self.mask = Some(self.found.clone());
            return;
        };
        for (value, found) in mask.iter_mut().zip(&self.found) {
            let last = f32::from(*value);
            *value = (last + (f32::from(*found) - last) * NEW).round() as u8;
        }
    }
}

/// What the script calls. There is one camera in each copy of this file.
#[cfg(target_family = "wasm")]
mod beside_the_page {
    use super::Cover;
    use std::{cell::RefCell, ptr};

    thread_local! {
        static COVER: RefCell<Cover> = RefCell::default();
    }

    /// Where to write 256 by 144 pixels of four bytes before `cover_look`. The first call
    /// reads the weights.
    #[unsafe(no_mangle)]
    pub extern "C" fn cover_picture() -> *const u8 {
        COVER.with_borrow(|cover| cover.picture.as_ptr())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn cover_look() {
        COVER.with_borrow_mut(Cover::look);
    }

    /// Where the mask is, one byte for each pixel, or 0 before there is one.
    #[unsafe(no_mangle)]
    pub extern "C" fn cover_mask() -> *const u8 {
        COVER.with_borrow(|cover| {
            cover
                .mask
                .as_ref()
                .map_or(ptr::null(), |mask| mask.as_ptr())
        })
    }

    /// Whether to call `cover_look` for the next picture.
    #[unsafe(no_mangle)]
    pub extern "C" fn cover_is_due() -> bool {
        COVER.with_borrow(Cover::is_due)
    }

    /// How long all of the work for a picture took, with the drawing. True if this computer
    /// can't keep up: the camera then has to go off.
    #[unsafe(no_mangle)]
    pub extern "C" fn cover_took(milliseconds: f32) -> bool {
        COVER.with_borrow_mut(|cover| cover.took(milliseconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIGURE: &[u8] = include_bytes!("../../../../crates/person/tests/pictures/figure.rgb");

    #[test]
    fn a_mask_follows_softly() {
        let mut cover = Cover::default();
        assert!(cover.mask.is_none());
        let pixels = cover.picture.as_chunks_mut::<4>().0.iter_mut();
        for (pixel, rgb) in pixels.zip(FIGURE.as_chunks::<3>().0) {
            pixel[..3].copy_from_slice(rgb);
        }
        cover.look();
        let first = cover.mask.clone().expect("a mask");
        // In the middle of the face, and in a corner.
        let (face, corner) = (55 * 256 + 128, 0);
        assert!(first[face] > 250 && first[corner] < 5);
        // The person is gone. The mask forgets them in a few pictures, and not at once.
        cover.picture.fill(190);
        cover.look();
        let second = cover.mask.as_ref().expect("a mask")[face];
        assert!((90..=230).contains(&second), "{second}");
        for _ in 0..8 {
            cover.look();
        }
        assert!(cover.mask.as_ref().expect("a mask")[face] < 40);
        // Fast enough, and then not at all.
        assert!(cover.is_due() && !cover.took(10.0));
        assert!((0..60).any(|_| cover.took(500.0)));
    }
}
