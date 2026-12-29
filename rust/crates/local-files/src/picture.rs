//! Pictures in messages. They come from anyone, so there are limits before anything is made
//! of them, and a decoder that breaks takes nothing with it.
use aulora_api::attachments::MAX_THUMBNAIL;
use gpui::RenderImage;
use image::{
    DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader, Limits,
    codecs::jpeg::JpegEncoder,
};
use std::{
    io::{BufRead, Cursor, Seek},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

/// The longest side of a small picture, for a row on a sharp screen.
const SMALL: u32 = 640;
const LONGEST: u32 = 20_000;
const MEMORY: u64 = 512 * 1024 * 1024;
/// No side of what is drawn in a row is longer than this. Nobody asked for those.
const IN_A_ROW: u32 = 720;
/// Pictures that came from someone are read one at a time. A small file can say that it has very
/// many pixels, and several of those would be too much.
static TURN: Mutex<()> = Mutex::new(());

/// Whether a picture that is drawn with no side longer than `most` may have so many pixels. The
/// phones have the same rule. A photo of a phone has twelve million, and some have fifty.
fn is_fine((wide, high): (u32, u32), format: ImageFormat, most: u32) -> bool {
    let pixels = u64::from(wide) * u64::from(high);
    let limit = match format {
        _ if most > IN_A_ROW => MEMORY / 4,
        ImageFormat::Jpeg => 50_000_000,
        _ => 16_000_000,
    };
    (1..=limit).contains(&pixels)
}

/// What the server takes for a picture, and says so.
pub fn is_picture(mime: Option<&str>) -> bool {
    matches!(
        mime,
        Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
    )
}

/// `most` is the longest side of what comes of it.
fn decode(reader: ImageReader<impl BufRead + Seek>, most: u32) -> Option<DynamicImage> {
    let mut reader = reader.with_guessed_format().ok()?;
    let format = reader.format()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(LONGEST);
    limits.max_image_height = Some(LONGEST);
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let picture = catch_unwind(AssertUnwindSafe(|| {
        let mut decoder = reader.into_decoder().ok()?;
        // Not every decoder keeps to the limit by itself.
        if !is_fine(decoder.dimensions(), format, most) {
            return None;
        }
        let turned = decoder.orientation().ok()?;
        let mut picture = DynamicImage::from_decoder(decoder).ok()?;
        picture.apply_orientation(turned);
        Some(picture)
    }));
    picture.ok().flatten()
}

pub struct Small {
    /// Of the picture itself, as it is seen.
    pub size: (u32, u32),
    /// Nothing if the picture is small enough by itself.
    pub bytes: Option<Vec<u8>>,
}

/// Looks at a file on this computer, and makes a small picture of it for others. Nothing if
/// it isn't a picture.
pub fn small(path: &Path) -> Option<Small> {
    let picture = decode(ImageReader::open(path).ok()?, LONGEST)?;
    let size = (picture.width(), picture.height());
    let mut small = Small { size, bytes: None };
    if size.0 <= SMALL && size.1 <= SMALL {
        return Some(small);
    }
    let less = picture.thumbnail(SMALL, SMALL);
    let mut bytes = vec![];
    let made = if less.color().has_alpha() {
        less.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
    } else {
        less.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, 80))
    };
    let fits = made.is_ok() && bytes.len() as u64 <= MAX_THUMBNAIL;
    small.bytes = fits.then_some(bytes);
    Some(small)
}

/// A picture for this computer only, drawn anew as a JPEG with no side longer than `most`. So
/// it is small, and where it was taken isn't in it any more. Nothing if it isn't a picture.
pub fn redrawn(path: &Path, most: u32) -> Option<Vec<u8>> {
    let mut picture = decode(ImageReader::open(path).ok()?, LONGEST)?;
    if picture.width() > most || picture.height() > most {
        picture = picture.thumbnail(most, most);
    }
    let mut bytes = vec![];
    let encoder = JpegEncoder::new_with_quality(&mut bytes, 85);
    picture.into_rgb8().write_with_encoder(encoder).ok()?;
    Some(bytes)
}

/// The width and height of a picture, and red, green and blue of each pixel, row by row.
pub fn pixels(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let picture = decode(ImageReader::new(Cursor::new(bytes)), LONGEST)?.into_rgb8();
    Some((picture.width(), picture.height(), picture.into_raw()))
}

/// What the window draws, with no side longer than `most`. Nothing if this can't be drawn. It
/// waits until no other one is read, so never call it in the main thread.
pub fn drawn(bytes: &[u8], most: u32) -> Option<Arc<RenderImage>> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut picture = decode(ImageReader::new(Cursor::new(bytes)), most)?;
    if picture.width() > most || picture.height() > most {
        picture = picture.thumbnail(most, most);
    }
    let mut picture = picture.into_rgba8();
    // GPUI wants the colors the other way round.
    for pixel in picture.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

/// The same picture after so many quarter turns clockwise. Nothing if it has no pixels.
pub fn turned(picture: &Arc<RenderImage>, turns: u8) -> Option<Arc<RenderImage>> {
    if turns.is_multiple_of(4) {
        return Some(picture.clone());
    }
    let size = picture.size(0);
    let wide = u32::try_from(size.width.0).ok()?;
    let high = u32::try_from(size.height.0).ok()?;
    let own = image::RgbaImage::from_raw(wide, high, picture.as_bytes(0)?.to_vec())?;
    let turned = match turns % 4 {
        1 => image::imageops::rotate90(&own),
        2 => image::imageops::rotate180(&own),
        _ => image::imageops::rotate270(&own),
    };
    Some(Arc::new(RenderImage::new(vec![Frame::new(turned)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(wide: u32, high: u32, color: [u8; 4]) -> Vec<u8> {
        let picture = RgbaImage::from_pixel(wide, high, Rgba(color));
        let mut bytes = vec![];
        let to = &mut Cursor::new(&mut bytes);
        picture.write_to(to, ImageFormat::Png).unwrap();
        bytes
    }

    #[test]
    fn a_picture_for_this_computer_is_small_and_drawn_anew() {
        let name = format!("aulora-redrawn-{}.png", std::process::id());
        let file = std::env::temp_dir().join(name);
        std::fs::write(&file, png(3_000, 1_000, [200, 100, 50, 255])).unwrap();
        let drawn = redrawn(&file, 1_280);
        std::fs::write(&file, "no picture").unwrap();
        let other = redrawn(&file, 1_280);
        std::fs::remove_file(&file).unwrap();
        assert!(other.is_none());
        let drawn = drawn.unwrap();
        assert!(drawn.starts_with(&[0xff, 0xd8]), "a JPEG");
        let (wide, high, rgb) = pixels(&drawn).unwrap();
        assert_eq!((wide, rgb.len()), (1_280, (wide * high * 3) as usize));
        assert!(high.abs_diff(427) <= 1, "{high}");
        for (found, wanted) in rgb.iter().zip([200, 100, 50]) {
            assert!(found.abs_diff(wanted) <= 4, "{found} for {wanted}");
        }
        assert!(pixels(b"no picture").is_none());
    }

    #[test]
    fn a_picture_turns_clockwise() {
        // Red and green beside each other.
        let mut picture = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255]));
        picture.put_pixel(1, 0, Rgba([0, 255, 0, 255]));
        let mut bytes = vec![];
        let to = &mut Cursor::new(&mut bytes);
        picture.write_to(to, ImageFormat::Png).unwrap();
        let own = drawn(&bytes, 100).unwrap();
        let colors = |turns| {
            let turned = turned(&own, turns).unwrap();
            let size = turned.size(0);
            let first = turned.as_bytes(0).unwrap()[..3].to_vec();
            ((size.width.0, size.height.0), first)
        };
        // Blue comes first here.
        let (red, green) = (vec![0, 0, 255], vec![0, 255, 0]);
        assert_eq!(colors(0), ((2, 1), red.clone()));
        assert_eq!(colors(1), ((1, 2), red));
        assert_eq!(colors(2), ((2, 1), green.clone()));
        assert_eq!(colors(3), ((1, 2), green));
    }

    #[test]
    fn a_large_picture_gets_a_small_one_and_a_small_one_doesnt() {
        let path = std::env::temp_dir().join(format!("aulora-small-{}", std::process::id()));
        for (size, is_made) in [((2_000, 1_000), true), ((640, 480), false)] {
            std::fs::write(&path, png(size.0, size.1, [9, 8, 7, 255])).unwrap();
            let made = small(&path).unwrap();
            assert_eq!((made.size, made.bytes.is_some()), (size, is_made));
            let again = small(&path).unwrap();
            assert_eq!(
                made.bytes, again.bytes,
                "after a restart it has to be the same"
            );
            if let Some(bytes) = made.bytes {
                let less = decode(ImageReader::new(Cursor::new(bytes)), LONGEST).unwrap();
                assert_eq!((less.width(), less.height()), (640, 320));
            }
        }
        std::fs::write(&path, "no picture").unwrap();
        assert!(small(&path).is_none());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_small_file_with_very_many_pixels_is_not_read_for_a_row() {
        let huge = (10_000, 10_000);
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            assert!(!is_fine(huge, format, IN_A_ROW));
            assert!(is_fine((4_032, 3_024), format, IN_A_ROW));
            assert!(!is_fine((0, 10), format, IN_A_ROW));
            assert!(!is_fine((LONGEST, LONGEST), format, LONGEST));
        }
        assert!(is_fine(huge, ImageFormat::Png, 8_192), "someone opened it");
        assert!(!is_fine((8_000, 6_000), ImageFormat::WebP, IN_A_ROW));
        assert!(is_fine((8_000, 6_000), ImageFormat::Jpeg, IN_A_ROW));
        // What is read of it has as many as its head says.
        let picture = png(5_000, 4_000, [9; 4]);
        assert!(drawn(&picture, IN_A_ROW).is_none());
        assert!(drawn(&picture, IN_A_ROW + 1).is_some());
    }

    #[test]
    fn what_is_drawn_has_the_windows_order_of_colors() {
        let shown = drawn(&png(4, 2, [1, 2, 3, 255]), 2).unwrap();
        assert_eq!(shown.as_bytes(0).unwrap(), [3, 2, 1, 255].repeat(2));
        assert!(drawn(b"\x89PNG\r\n\x1a\n and nothing else", 100).is_none());
        // It says that it is huge, and holds nothing.
        let mut huge = png(1, 1, [0; 4]);
        huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(drawn(&huge, 100).is_none());
    }
}
