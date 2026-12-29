//! Pictures are turned and cropped, saved in their own format, and refused
//! when an edit would lose something or opening them would cost too much.

use aulora_plain::{ImageEdit, ImageKind, ImageLimits, Picture, Preview};
use image::{
    DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, Rgba, RgbaImage,
    codecs::{
        jpeg::{JpegEncoder, PixelDensity, PixelDensityUnit},
        png::PngEncoder,
    },
};
use std::io::Cursor;

/// A picture whose every pixel says where it was.
fn marked(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 200, 255]))
}

fn written(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn open(bytes: &[u8]) -> Picture<'_> {
    Picture::open(bytes, ImageLimits::default()).unwrap()
}

fn refused(bytes: &[u8], limits: ImageLimits) -> &'static str {
    Picture::open(bytes, limits).err().expect("a refusal").0
}

const CROP: ImageEdit = ImageEdit::Crop {
    left: 1,
    top: 2,
    width: 3,
    height: 4,
};

fn pixel(shown: &Preview, x: u32, y: u32) -> &[u8] {
    let at = ((y * shown.width + x) * 4) as usize;
    &shown.rgba[at..at + 4]
}

#[test]
fn a_turned_and_cropped_picture_is_saved_in_its_own_format() {
    let image = DynamicImage::from(marked(12, 8));
    for (format, kind) in [
        (ImageFormat::Png, ImageKind::Png),
        (ImageFormat::WebP, ImageKind::Webp),
    ] {
        let before = written(&image, format);
        let mut picture = open(&before);
        picture.apply(1, ImageEdit::RotateRight).unwrap();
        picture.apply(2, CROP).unwrap();
        let model = picture.model();
        assert_eq!((model.width, model.height), (3, 4));
        assert!(model.changed && !model.lossy);
        let saved = picture.save().unwrap();
        assert_eq!(ImageKind::of(&saved.bytes), Some(kind));
        let shown = open(&saved.bytes).preview(100);
        // A right turn puts column y and row 7 - x of the old at x, y.
        assert_eq!(pixel(&shown, 0, 0), [2, 6, 200, 255]);
        assert_eq!(pixel(&shown, 2, 3), [5, 4, 200, 255]);
        assert_eq!(shown, picture.preview(100));
    }
}

#[test]
fn undoing_everything_gives_the_file_back() {
    let before = written(&DynamicImage::from(marked(12, 8)), ImageFormat::Png);
    let mut picture = open(&before);
    picture.apply(1, ImageEdit::RotateLeft).unwrap();
    picture.apply(1, CROP).unwrap();
    assert!(picture.undo() && !picture.undo());
    assert_eq!(picture.save().unwrap().bytes, before);
    assert!(picture.redo());
    assert_ne!(picture.save().unwrap().bytes, before);
    // Four turns are none.
    let mut picture = open(&before);
    for group in 0..4 {
        picture.apply(group, ImageEdit::RotateRight).unwrap();
    }
    assert!(!picture.model().changed);
    assert_eq!(picture.save().unwrap().bytes, before);
}

#[test]
fn a_crop_outside_the_picture_is_refused() {
    let before = written(&DynamicImage::from(marked(12, 8)), ImageFormat::Png);
    let mut picture = open(&before);
    for (left, top, width, height) in [
        (0, 0, 13, 1),
        (12, 0, 1, 1),
        (0, 0, 0, 1),
        (u32::MAX, 0, 2, 1),
        (0, 7, 1, 2),
    ] {
        let crop = ImageEdit::Crop {
            left,
            top,
            width,
            height,
        };
        let found = picture.apply(1, crop).unwrap_err().0;
        assert_eq!(found, "the part to keep isn't inside the picture");
    }
    assert!(!picture.model().can_undo);
}

#[test]
fn sixteen_bits_and_a_colour_profile_survive() {
    let deep =
        image::ImageBuffer::from_fn(4, 2, |x, y| image::Rgb([x as u16 * 1000, y as u16, 65535]));
    let deep = DynamicImage::ImageRgb16(deep);
    let mut before = Vec::new();
    let mut encoder = PngEncoder::new(&mut before);
    encoder
        .set_icc_profile(b"a synthetic profile".to_vec())
        .unwrap();
    deep.write_with_encoder(encoder).unwrap();
    let mut picture = open(&before);
    picture.apply(1, ImageEdit::RotateRight).unwrap();
    let saved = picture.save().unwrap().bytes;
    let mut decoder = image::codecs::png::PngDecoder::new(Cursor::new(&saved)).unwrap();
    let profile = image::ImageDecoder::icc_profile(&mut decoder).unwrap();
    assert_eq!(profile.as_deref(), Some(&b"a synthetic profile"[..]));
    let now = DynamicImage::from_decoder(decoder).unwrap();
    let turned = deep.rotate90();
    assert_eq!((now.width(), now.color()), (2, turned.color()));
    assert_eq!(now.as_bytes(), turned.as_bytes());
}

fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&name[..], data].concat();
    let length = (data.len() as u32).to_be_bytes();
    [&length[..], &body, &crc(&body).to_be_bytes()].concat()
}

#[test]
fn colours_and_the_size_on_paper_survive() {
    let image = DynamicImage::from(marked(12, 8));
    let size = |across: u32, down: u32| {
        let both = [across.to_be_bytes(), down.to_be_bytes()].concat();
        chunk(b"pHYs", &[&both[..], &[1]].concat())
    };
    // Light as in a film with bright highlights, and how dark the values are.
    let colours = [
        chunk(b"cICP", &[9, 16, 0, 1]),
        chunk(b"gAMA", &45_455_u32.to_be_bytes()),
    ];
    let colours = colours.concat();
    let mut wrong = chunk(b"sRGB", &[0]);
    wrong[9] ^= 1;
    let mut before = written(&image, ImageFormat::Png);
    let own = [
        &colours[..],
        &size(11_811, 5_906),
        &wrong,
        &chunk(b"cHRM", &[0; 3]),
    ]
    .concat();
    before.splice(33..33, own);
    let mut picture = open(&before);
    picture.apply(1, CROP).unwrap();
    let kept = [&colours[..], &size(11_811, 5_906)].concat();
    let saved = picture.save().unwrap().bytes;
    assert_eq!(&saved[33..33 + kept.len()], kept);
    assert_eq!(open(&saved).preview(100), picture.preview(100));
    // On its side, so is its paper.
    picture.apply(2, ImageEdit::RotateRight).unwrap();
    let saved = picture.save().unwrap().bytes;
    let kept = [&colours[..], &size(5_906, 11_811)].concat();
    assert_eq!(&saved[33..33 + kept.len()], kept);
    for name in [b"sRGB", b"cHRM"] {
        assert!(!saved.windows(4).any(|w| w == name));
    }

    let mut before = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut before, 95);
    encoder.set_pixel_density(PixelDensity {
        density: (300, 150),
        unit: PixelDensityUnit::Inches,
    });
    let plain = DynamicImage::from(image.to_rgb8());
    plain.write_with_encoder(encoder).unwrap();
    let mut picture = open(&before);
    picture.apply(1, ImageEdit::RotateLeft).unwrap();
    let saved = picture.save().unwrap().bytes;
    assert_eq!(saved[13..18], [1, 0, 150, 1, 44]);
}

/// An Exif note of one entry: which way up the camera was.
fn held(orientation: u8) -> Vec<u8> {
    let mut note = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    note.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
    note
}

#[test]
fn a_photo_is_shown_upright_and_saved_without_its_notes() {
    let photo =
        image::RgbImage::from_fn(16, 8, |x, _| image::Rgb([if x < 8 { 250 } else { 5 }; 3]));
    let mut before = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut before, 95);
    encoder.set_exif_metadata(held(6)).unwrap();
    encoder
        .write_image(photo.as_raw(), 16, 8, ExtendedColorType::Rgb8)
        .unwrap();
    let mut picture = open(&before);
    // Held a quarter turn off: the light half is on top.
    let shown = picture.preview(100);
    assert_eq!((shown.width, shown.height), (8, 16));
    assert!(pixel(&shown, 4, 2)[0] > 200 && pixel(&shown, 4, 13)[0] < 60);
    // Nothing changed, so nothing is written again.
    let kept = picture.save().unwrap();
    assert!(kept.bytes == before && !kept.dropped_metadata);
    picture.apply(1, ImageEdit::RotateRight).unwrap();
    assert!(picture.model().lossy);
    let saved = picture.save().unwrap();
    assert!(saved.dropped_metadata);
    assert!(!saved.bytes.windows(4).any(|w| w == b"Exif"));
    let shown = open(&saved.bytes).preview(100);
    assert_eq!((shown.width, shown.height), (16, 8));
    assert!(pixel(&shown, 13, 4)[0] > 200 && pixel(&shown, 2, 4)[0] < 60);
}

/// How many dots stand on an inch is said of the file's own sides, before anybody turns it.
#[test]
fn the_size_on_paper_follows_the_way_the_camera_was_held() {
    let image = DynamicImage::from(marked(12, 8));
    let size = |across: u32, down: u32| {
        let both = [across.to_be_bytes(), down.to_be_bytes()].concat();
        chunk(b"pHYs", &[&both[..], &[1]].concat())
    };
    let mut photo = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut photo, 95);
    encoder.set_exif_metadata(held(6)).unwrap();
    encoder.set_pixel_density(PixelDensity {
        density: (300, 150),
        unit: PixelDensityUnit::Inches,
    });
    let plain = DynamicImage::from(image.to_rgb8());
    plain.write_with_encoder(encoder).unwrap();
    let mut drawn = written(&image, ImageFormat::Png);
    drawn.splice(33..33, [size(300, 150), chunk(b"eXIf", &held(6))].concat());
    for (edit, across, down) in [(CROP, 150, 300), (ImageEdit::RotateRight, 300, 150)] {
        let mut picture = open(&photo);
        assert_eq!((picture.model().width, picture.model().height), (8, 12));
        picture.apply(1, edit).unwrap();
        let saved = picture.save().unwrap().bytes;
        let said = [1, u8::try_from(across >> 8).unwrap(), across as u8];
        assert_eq!(saved[13..16], said, "{edit:?}");
        assert_eq!(saved[16..18], (down as u16).to_be_bytes(), "{edit:?}");

        let mut picture = open(&drawn);
        assert_eq!((picture.model().width, picture.model().height), (8, 12));
        picture.apply(1, edit).unwrap();
        let (saved, kept) = (picture.save().unwrap().bytes, size(across, down));
        assert_eq!(&saved[33..33 + kept.len()], kept, "{edit:?}");
    }
}

#[test]
fn a_preview_is_no_larger_than_asked() {
    let before = written(&DynamicImage::from(marked(100, 50)), ImageFormat::Png);
    let shown = open(&before).preview(10);
    assert_eq!((shown.width, shown.height), (10, 5));
    assert_eq!(shown.rgba.len(), 200);
}

/// A PNG that claims to be of any size and holds next to nothing.
fn claiming(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = b"IHDR".to_vec();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    for chunk in [header, b"IDAT".to_vec(), b"IEND".to_vec()] {
        bytes.extend((chunk.len() as u32 - 4).to_be_bytes());
        bytes.extend(&chunk);
        bytes.extend(crc(&chunk).to_be_bytes());
    }
    bytes
}

fn crc(data: &[u8]) -> u32 {
    let step = |sum: u32, &byte: &u8| {
        (0..8).fold(sum ^ u32::from(byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
        })
    };
    !data.iter().fold(u32::MAX, step)
}

#[test]
fn a_picture_too_large_is_refused_before_it_is_decoded() {
    let large = "the picture is too large to open";
    let limits = ImageLimits::default();
    for (width, height) in [(60_000, 10), (10, 60_000), (19_000, 19_000)] {
        assert_eq!(refused(&claiming(width, height), limits), large);
    }
    let whole = written(&DynamicImage::from(marked(12, 8)), ImageFormat::Png);
    for limits in [
        ImageLimits {
            pixels: 95,
            ..limits
        },
        ImageLimits { side: 11, ..limits },
        ImageLimits {
            input: 20,
            ..limits
        },
    ] {
        assert_eq!(refused(&whole, limits), large);
    }
    let limits = ImageLimits {
        pixels: 96,
        side: 12,
        ..limits
    };
    assert!(Picture::open(&whole, limits).is_ok());
}

#[test]
fn what_an_edit_would_ruin_is_refused() {
    let limits = ImageLimits::default();
    assert_eq!(
        refused(b"GIF89a", limits),
        "not a PNG, JPEG or WebP picture"
    );
    let damaged = "the picture is damaged or uses something that isn't supported";
    let image = DynamicImage::from(marked(64, 64));
    let whole = written(&image, ImageFormat::Png);
    assert_eq!(refused(&whole[..whole.len() / 2], limits), damaged);
    let photo = written(&DynamicImage::from(image.to_rgb8()), ImageFormat::Jpeg);
    assert_eq!(refused(&photo[..photo.len() - 2], limits), damaged);
    // Four colours in the frame header mean it is meant for print.
    let mut print = photo;
    let frame = print.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    print[frame + 9] = 4;
    let why = "the picture's colours are for print, and an edit would change them";
    assert_eq!(refused(&print, limits), why);
    // An animation's control chunk, before the first image data.
    let mut animated = whole;
    let mut chunk = b"acTL".to_vec();
    chunk.extend([0, 0, 0, 2, 0, 0, 0, 0]);
    let sum = crc(&chunk).to_be_bytes();
    let framed = [&8u32.to_be_bytes()[..], &chunk, &sum].concat();
    let data = animated.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
    animated.splice(data..data, framed);
    let why = "the picture is animated, and an edit would lose its frames";
    assert_eq!(refused(&animated, limits), why);
}

/// Damage of any kind ends in a picture or a refusal.
#[test]
fn damaged_pictures_do_not_panic() {
    let image = DynamicImage::from(marked(24, 16));
    let rgb = DynamicImage::from(image.to_rgb8());
    let files = [
        written(&image, ImageFormat::Png),
        written(&rgb, ImageFormat::Jpeg),
        written(&image, ImageFormat::WebP),
    ];
    let limits = ImageLimits {
        pixels: 1 << 20,
        ..ImageLimits::default()
    };
    for whole in files {
        for at in 0..whole.len().min(2_000) {
            let _ = Picture::open(&whole[..at], limits);
            for bit in [1, 0x80, 0xff] {
                let mut bent = whole.clone();
                bent[at] ^= bit;
                if let Ok(picture) = Picture::open(&bent, limits) {
                    picture.preview(8);
                }
            }
        }
    }
}
