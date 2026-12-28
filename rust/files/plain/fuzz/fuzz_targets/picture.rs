//! Any bytes open as a picture or are refused, and one that opens can be
//! turned, saved and opened again.
#![no_main]

use aulora_plain::{ImageEdit, ImageLimits, Picture};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = ImageLimits {
        pixels: 1 << 18,
        ..ImageLimits::default()
    };
    let Ok(mut picture) = Picture::open(data, limits) else {
        return;
    };
    picture.apply(1, ImageEdit::RotateRight).unwrap();
    let shown = picture.model();
    let saved = picture.save().unwrap().bytes;
    let again = Picture::open(&saved, limits).unwrap().model();
    assert_eq!((again.width, again.height), (shown.width, shown.height));
    assert!(picture.undo());
    assert_eq!(picture.save().unwrap().bytes, data);
});
