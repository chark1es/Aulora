//! PNG, JPEG and WebP pictures, turned and cropped. Edits are kept as what they
//! are and made once, on the picture as it was opened, however many there were:
//! undoing them all gives the file back, and a JPEG is compressed again once.

use crate::{Refusal, history::History};
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageError, Limits,
    codecs::{
        jpeg::{JpegDecoder, JpegEncoder, PixelDensity, PixelDensityUnit},
        png::{PngDecoder, PngEncoder},
        webp::{WebPDecoder, WebPEncoder},
    },
    metadata::Orientation,
};
use serde::{Deserialize, Serialize};
use std::{io::Cursor, panic::AssertUnwindSafe};

#[derive(Clone, Copy, Debug)]
pub struct ImageLimits {
    /// The file as given.
    pub input: usize,
    /// Pixels along either side, and in all.
    pub side: u32,
    pub pixels: u64,
    /// Edits that stand at one time.
    pub edits: usize,
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            input: 100 << 20,
            side: 20_000,
            pixels: 60_000_000,
            edits: 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}

impl ImageKind {
    /// From the file's first bytes; its name says nothing sure.
    pub fn of(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else {
            None
        }
    }
}

/// Each works on the picture as the edits before it left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum ImageEdit {
    /// A quarter turn clockwise, or anticlockwise.
    RotateRight,
    RotateLeft,
    /// Keep this part, in pixels from the top left as the picture is shown.
    Crop {
        left: u32,
        top: u32,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ImageModel {
    pub kind: ImageKind,
    /// As shown now, edits made.
    pub width: u32,
    pub height: u32,
    pub can_undo: bool,
    pub can_redo: bool,
    pub changed: bool,
    /// Saving compresses the picture again, which costs a little quality.
    pub lossy: bool,
}

/// Pixels to show, four bytes each: red, green, blue and alpha, not multiplied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct Saved {
    pub bytes: Vec<u8>,
    /// Whether the file held a camera's notes, text or the like, which an
    /// edited picture is saved without: they may hold a small copy of what was
    /// cropped away, or where the picture was taken.
    pub dropped_metadata: bool,
}

/// The part of the opened picture that is shown, and how it is turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct View {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    /// Quarter turns clockwise, 0 to 3.
    turns: u8,
}

impl View {
    fn size(&self) -> (u32, u32) {
        match self.turns % 2 {
            0 => (self.width, self.height),
            _ => (self.height, self.width),
        }
    }

    /// The view after one more edit. None if a crop isn't inside it.
    fn then(self, edit: ImageEdit) -> Option<Self> {
        let turned = |by| Self {
            turns: (self.turns + by) % 4,
            ..self
        };
        let (left, top, width, height) = match edit {
            ImageEdit::RotateRight => return Some(turned(1)),
            ImageEdit::RotateLeft => return Some(turned(3)),
            ImageEdit::Crop {
                left,
                top,
                width,
                height,
            } => (left, top, width, height),
        };
        let shown = self.size();
        let right = left.checked_add(width).filter(|&r| r <= shown.0)?;
        let bottom = top.checked_add(height).filter(|&b| b <= shown.1)?;
        if width == 0 || height == 0 {
            return None;
        }
        // The same corner in the picture as it was opened.
        let (x, y) = match self.turns {
            0 => (left, top),
            1 => (top, self.height - right),
            2 => (self.width - right, self.height - bottom),
            _ => (self.width - bottom, left),
        };
        let (width, height) = match self.turns % 2 {
            0 => (width, height),
            _ => (height, width),
        };
        Some(Self {
            left: self.left + x,
            top: self.top + y,
            width,
            height,
            turns: self.turns,
        })
    }
}

const TOO_LARGE: Refusal = Refusal("the picture is too large to open");
const DAMAGED: Refusal = Refusal("the picture is damaged or uses something that isn't supported");
const ANIMATED: Refusal = Refusal("the picture is animated, and an edit would lose its frames");

fn why(error: ImageError) -> Refusal {
    match error {
        ImageError::Limits(_) => TOO_LARGE,
        _ => DAMAGED,
    }
}

struct Decoded {
    image: DynamicImage,
    profile: Option<Vec<u8>>,
    /// By its camera's note the file holds it on its side, and it was put upright. The file's
    /// sizes on paper are still those of what it holds.
    aside: bool,
}

/// Decode what a header says is small enough, turned the way its camera's note
/// says it was held.
fn pixels(mut decoder: impl ImageDecoder, limits: &ImageLimits) -> Result<Decoded, Refusal> {
    let (width, height) = decoder.dimensions();
    let many = u64::from(width) * u64::from(height) > limits.pixels;
    if width > limits.side || height > limits.side || many {
        return Err(TOO_LARGE);
    }
    if width == 0 || height == 0 {
        return Err(DAMAGED);
    }
    decoder.set_limits(allowed(limits)).map_err(why)?;
    let profile = decoder.icc_profile().map_err(why)?;
    // A note that can't be read turns nothing, as elsewhere.
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(why)?;
    image.apply_orientation(turned);
    let aside = matches!(
        turned,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(Decoded {
        image,
        profile,
        aside,
    })
}

fn allowed(limits: &ImageLimits) -> Limits {
    let mut allowed = Limits::default();
    allowed.max_image_width = Some(limits.side);
    allowed.max_image_height = Some(limits.side);
    // Eight bytes a pixel, twice over, and some for tables and small pictures.
    allowed.max_alloc = Some(limits.pixels.saturating_mul(16).saturating_add(64 << 20));
    allowed
}

fn decode(kind: ImageKind, bytes: &[u8], limits: &ImageLimits) -> Result<Decoded, Refusal> {
    let input = Cursor::new(bytes);
    match kind {
        ImageKind::Png => {
            let decoder = PngDecoder::with_limits(input, allowed(limits)).map_err(why)?;
            if decoder.is_apng().map_err(why)? {
                return Err(ANIMATED);
            }
            pixels(decoder, limits)
        }
        ImageKind::Jpeg => {
            // A decoder fills in grey what a cut-off file lacks, and an edit
            // would keep that.
            if !bytes.windows(2).any(|w| w == [0xff, 0xd9]) {
                return Err(DAMAGED);
            }
            match components(bytes).ok_or(DAMAGED)? {
                1 | 3 => {}
                4 => {
                    let print =
                        "the picture's colours are for print, and an edit would change them";
                    return Err(Refusal(print));
                }
                _ => return Err(DAMAGED),
            }
            pixels(JpegDecoder::new(input).map_err(why)?, limits)
        }
        ImageKind::Webp => {
            let decoder = WebPDecoder::new(input).map_err(why)?;
            if decoder.has_animation() {
                return Err(ANIMATED);
            }
            pixels(decoder, limits)
        }
    }
}

/// How many colours a JPEG's frame header gives each pixel.
fn components(bytes: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        // A marker may be padded with any number of 0xff.
        let marker = bytes.get(at..)?.iter().position(|&b| b != 0xff)?;
        if marker == 0 {
            return None;
        }
        at += marker;
        let kind = bytes[at];
        let length = bytes.get(at + 1..at + 3)?;
        // Every start of frame but the tables and codes numbered among them.
        if (0xc0..=0xcf).contains(&kind) && !matches!(kind, 0xc4 | 0xc8 | 0xcc) {
            return bytes.get(at + 8).copied();
        }
        if matches!(kind, 0xd9 | 0xda) {
            return None;
        }
        at += 1 + usize::from(u16::from_be_bytes([length[0], length[1]]));
    }
}

/// Whether a file holds anything but its picture and how to draw it.
fn noted(kind: ImageKind, bytes: &[u8]) -> bool {
    let holds = |names: &[&[u8]]| {
        let mut names = names.iter();
        names.any(|name| bytes.windows(name.len()).any(|w| w == *name))
    };
    match kind {
        ImageKind::Png => holds(&[b"eXIf", b"tEXt", b"zTXt", b"iTXt"]),
        ImageKind::Jpeg => holds(&[b"Exif\0", b"http://ns.adobe.com/", b"Photoshop 3.0"]),
        ImageKind::Webp => holds(&[b"EXIF", b"XMP "]),
    }
}

/// What a PNG says about its colours and its size on paper, by the length of what is in it.
/// Without the first six its colours would be read as others.
const SAID: [(&[u8; 4], usize); 7] = [
    (b"gAMA", 4),
    (b"cHRM", 32),
    (b"sRGB", 1),
    (b"cICP", 4),
    (b"mDCV", 24),
    (b"cLLI", 8),
    (b"pHYs", 9),
];
/// The signature and the header, which comes first in every PNG.
const HEAD: usize = 33;

fn crc(data: &[u8]) -> u32 {
    let step = |sum: u32, &byte: &u8| {
        (0..8).fold(sum ^ u32::from(byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
        })
    };
    !data.iter().fold(u32::MAX, step)
}

/// Those chunks of a PNG, to put behind the header of the edited one. `aside` says that it lies
/// on its side now, next to how this file holds it.
fn said(bytes: &[u8], aside: bool) -> Vec<u8> {
    let (mut made, mut seen, mut at) = (Vec::new(), Vec::new(), HEAD);
    while let Some(length) = bytes.get(at..at + 4) {
        let length = u32::from_be_bytes([length[0], length[1], length[2], length[3]]) as usize;
        // Its name, what is in it, and a sum over both.
        let Some((body, rest)) = bytes[at + 4..].split_at_checked(length.saturating_add(4)) else {
            break;
        };
        let (name, data) = body.split_at(4);
        if name == b"IDAT" {
            break;
        }
        let known = SAID
            .iter()
            .any(|(own, long)| name == *own && data.len() == *long);
        // Nobody follows one whose sum is wrong, or a second one.
        if known && rest.starts_with(&crc(body).to_be_bytes()) && !seen.contains(&name) {
            seen.push(name);
            let mut body = body.to_vec();
            if name == b"pHYs" && aside {
                body[4..12].rotate_left(4);
            }
            made.extend(&bytes[at..at + 4]);
            made.extend(&body);
            made.extend(crc(&body).to_be_bytes());
        }
        at += length + 12;
    }
    made
}

/// How large a JPEG is on paper, if it says so.
fn density(bytes: &[u8], aside: bool) -> Option<PixelDensity> {
    let head = bytes.get(..18)?;
    let unit = match head[13] {
        0 => PixelDensityUnit::PixelAspectRatio,
        1 => PixelDensityUnit::Inches,
        2 => PixelDensityUnit::Centimeters,
        _ => return None,
    };
    let across = u16::from_be_bytes([head[14], head[15]]);
    let down = u16::from_be_bytes([head[16], head[17]]);
    let whole = head[2..4] == [0xff, 0xe0] && head[6..11] == *b"JFIF\0";
    (whole && across > 0 && down > 0).then_some(PixelDensity {
        density: if aside {
            (down, across)
        } else {
            (across, down)
        },
        unit,
    })
}

/// How much of a JPEG's detail a save keeps, of 100.
const QUALITY: u8 = 95;

fn encoded(
    mut encoder: impl ImageEncoder,
    image: &DynamicImage,
    profile: Option<&Vec<u8>>,
) -> Result<(), Refusal> {
    const FAILED: Refusal = Refusal("the picture couldn't be written");
    if let Some(profile) = profile {
        // Without it the colours would be read as others.
        encoder
            .set_icc_profile(profile.clone())
            .map_err(|_| FAILED)?;
    }
    image.write_with_encoder(encoder).map_err(|_| FAILED)
}

pub struct Picture<'a> {
    bytes: &'a [u8],
    kind: ImageKind,
    limits: ImageLimits,
    image: DynamicImage,
    profile: Option<Vec<u8>>,
    aside: bool,
    history: History<ImageEdit>,
}

impl<'a> Picture<'a> {
    pub fn open(bytes: &'a [u8], limits: ImageLimits) -> Result<Self, Refusal> {
        if bytes.len() > limits.input {
            return Err(TOO_LARGE);
        }
        let kind = ImageKind::of(bytes).ok_or(Refusal("not a PNG, JPEG or WebP picture"))?;
        // The decoders are other people's code: one that gives up on a file
        // mustn't take the program with it.
        let decoded = std::panic::catch_unwind(AssertUnwindSafe(|| decode(kind, bytes, &limits)));
        let Decoded {
            image,
            profile,
            aside,
        } = decoded.unwrap_or(Err(DAMAGED))?;
        Ok(Self {
            bytes,
            kind,
            limits,
            image,
            profile,
            aside,
            history: History::default(),
        })
    }

    fn whole(&self) -> View {
        View {
            left: 0,
            top: 0,
            width: self.image.width(),
            height: self.image.height(),
            turns: 0,
        }
    }

    fn view(&self) -> View {
        let edits = self.history.standing();
        // Each was found to fit when it was made.
        edits.fold(self.whole(), |view, &edit| view.then(edit).unwrap_or(view))
    }

    pub fn model(&self) -> ImageModel {
        let view = self.view();
        let (width, height) = view.size();
        ImageModel {
            kind: self.kind,
            width,
            height,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            changed: view != self.whole(),
            lossy: self.kind == ImageKind::Jpeg,
        }
    }

    /// Makes one edit as a step of the undo group `group`.
    pub fn apply(&mut self, group: u64, edit: ImageEdit) -> Result<(), Refusal> {
        if self.history.standing().count() >= self.limits.edits {
            return Err(Refusal("too many edits at once"));
        }
        let inside = self.view().then(edit);
        inside.ok_or(Refusal("the part to keep isn't inside the picture"))?;
        self.history.push(group, edit, 0);
        Ok(())
    }

    /// Takes back the last group. False if there is none.
    pub fn undo(&mut self) -> bool {
        self.history.undo().is_some()
    }

    /// Makes the last group taken back again. False if there is none.
    pub fn redo(&mut self) -> bool {
        self.history.redo().is_some()
    }

    fn edited(&self) -> DynamicImage {
        let view = self.view();
        let kept = self
            .image
            .crop_imm(view.left, view.top, view.width, view.height);
        match view.turns {
            0 => kept,
            1 => kept.rotate90(),
            2 => kept.rotate180(),
            _ => kept.rotate270(),
        }
    }

    /// The picture as it is now, made smaller if a side is longer than `side`.
    pub fn preview(&self, side: u32) -> Preview {
        let mut shown = self.edited();
        let side = side.max(1);
        if shown.width() > side || shown.height() > side {
            shown = shown.thumbnail(side, side);
        }
        let rgba = shown.into_rgba8();
        Preview {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        }
    }

    /// The file to save: the one opened if nothing is changed, else a new one
    /// of the same kind.
    pub fn save(&self) -> Result<Saved, Refusal> {
        if self.view() == self.whole() {
            return Ok(Saved {
                bytes: self.bytes.to_vec(),
                dropped_metadata: false,
            });
        }
        let (image, profile) = (self.edited(), self.profile.as_ref());
        // Turned on its side twice, by the camera's note and by hand, it isn't.
        let aside = self.aside != (self.view().turns % 2 == 1);
        let mut bytes = Vec::new();
        match self.kind {
            ImageKind::Png => {
                encoded(PngEncoder::new(&mut bytes), &image, profile)?;
                bytes.splice(HEAD..HEAD, said(self.bytes, aside));
            }
            ImageKind::Jpeg => {
                let mut encoder = JpegEncoder::new_with_quality(&mut bytes, QUALITY);
                if let Some(density) = density(self.bytes, aside) {
                    encoder.set_pixel_density(density);
                }
                encoded(encoder, &image, profile)?;
            }
            ImageKind::Webp => encoded(WebPEncoder::new_lossless(&mut bytes), &image, profile)?,
        }
        Ok(Saved {
            bytes,
            dropped_metadata: noted(self.kind, self.bytes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(left: u32, top: u32, width: u32, height: u32) -> ImageEdit {
        ImageEdit::Crop {
            left,
            top,
            width,
            height,
        }
    }

    /// Every order of turns and crops shows what doing them one by one shows.
    #[test]
    fn a_view_is_what_its_edits_make() {
        let mut pixels = image::RgbImage::new(7, 5);
        for (x, y, pixel) in pixels.enumerate_pixels_mut() {
            *pixel = image::Rgb([x as u8, y as u8, 0]);
        }
        let whole = DynamicImage::from(pixels);
        let edits = [
            ImageEdit::RotateRight,
            ImageEdit::RotateLeft,
            crop(1, 0, 2, 3),
            crop(0, 1, 2, 2),
        ];
        for first in edits {
            for second in edits {
                for third in edits {
                    let mut view = View {
                        left: 0,
                        top: 0,
                        width: 7,
                        height: 5,
                        turns: 0,
                    };
                    let mut shown = whole.clone();
                    for edit in [first, second, third] {
                        let Some(next) = view.then(edit) else { break };
                        view = next;
                        shown = match edit {
                            ImageEdit::RotateRight => shown.rotate90(),
                            ImageEdit::RotateLeft => shown.rotate270(),
                            ImageEdit::Crop {
                                left,
                                top,
                                width,
                                height,
                            } => shown.crop_imm(left, top, width, height),
                        };
                    }
                    let part = whole.crop_imm(view.left, view.top, view.width, view.height);
                    let part = match view.turns {
                        0 => part,
                        1 => part.rotate90(),
                        2 => part.rotate180(),
                        _ => part.rotate270(),
                    };
                    assert_eq!(part, shown, "{first:?} {second:?} {third:?}");
                }
            }
        }
    }
}
