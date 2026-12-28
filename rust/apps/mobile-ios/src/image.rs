//! Reads and makes pictures with ImageIO, away from the main thread. A picture can come from
//! anyone, so its size is looked at before anything of it is in memory.
use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use aulora_api::attachments::MAX_THUMBNAIL;
use aulora_screens::pictures::Reading;
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CFURL,
};
use objc2_core_graphics::CGImage;
use objc2_image_io::{
    CGImageDestination, CGImageSource, kCGImageDestinationLossyCompressionQuality,
    kCGImagePropertyOrientation, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceShouldCacheImmediately, kCGImageSourceThumbnailMaxPixelSize,
};
use objc2_ui_kit::UIImage;

/// The longest side of the small picture that goes along. The desktop app makes the same.
const SMALL: u32 = 640;
/// What an iPhone reads of the person's own. Its camera makes 48 million, and a panorama a little
/// more.
const MOST_PIXELS: u64 = 100_000_000;
const JPEG: &str = "public.jpeg";
const PNG: &str = "public.png";
/// These go as they are. Every app can show them, and `aulora-screens` takes out where they
/// were taken.
const AS_THEY_ARE: [(&str, &str); 4] = [
    (JPEG, "image/jpeg"),
    (PNG, "image/png"),
    ("com.compuserve.gif", "image/gif"),
    ("org.webmproject.webp", "image/webp"),
];

/// One at a time, because ten photos at once are more than iOS lets an app have. So it is never
/// for the main thread.
static TURN: Mutex<()> = Mutex::new(());

type Words = CFDictionary<CFString, CFType>;

fn words(pairs: &[(&CFString, &CFType)]) -> CFRetained<Words> {
    let (keys, values): (Vec<&CFString>, Vec<&CFType>) = pairs.iter().copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}

/// What is known of a picture that goes into a message.
pub struct About {
    pub mime: String,
    /// Width and height, as someone sees it.
    pub shape: (u32, u32),
    /// Nothing if the picture itself is small.
    pub small: Option<Vec<u8>>,
}

struct Source {
    source: CFRetained<CGImageSource>,
    shape: (u32, u32),
}

impl Source {
    fn file(path: &Path, reading: Reading) -> Option<Self> {
        let url = CFURL::from_file_path(path)?;
        // SAFETY: there are no options.
        Self::new(unsafe { CGImageSource::with_url(&url, None) }?, reading)
    }

    fn bytes(bytes: &[u8], reading: Reading) -> Option<Self> {
        let data = CFData::from_bytes(bytes);
        // SAFETY: there are no options.
        Self::new(unsafe { CGImageSource::with_data(&data, None) }?, reading)
    }

    /// Reads only its head.
    fn new(source: CFRetained<CGImageSource>, reading: Reading) -> Option<Self> {
        // SAFETY: there are no options.
        let about = unsafe { source.properties_at_index(0, None) }?;
        // SAFETY: ImageIO names each property with a string, and every value is an object.
        let about: CFRetained<Words> = unsafe { CFRetained::cast_unchecked(about) };
        let number = |name: &CFString| {
            let value = about.get(name)?;
            u32::try_from(value.downcast_ref::<CFNumber>()?.as_i64()?).ok()
        };
        // SAFETY: constants on every iOS.
        let (wide, high, turned) = unsafe {
            (
                number(kCGImagePropertyPixelWidth)?,
                number(kCGImagePropertyPixelHeight)?,
                number(kCGImagePropertyOrientation),
            )
        };
        // SAFETY: takes nothing.
        let kind = unsafe { source.r#type() };
        let is_jpeg = kind.is_some_and(|kind| kind.to_string() == JPEG);
        let pixels = u64::from(wide) * u64::from(high);
        if pixels > MOST_PIXELS || !reading.allows((wide, high), is_jpeg) {
            return None;
        }
        // From 5 on, the picture lies on its side.
        let shape = if turned.is_some_and(|turned| turned >= 5) {
            (high, wide)
        } else {
            (wide, high)
        };
        Some(Self { source, shape })
    }

    fn kind(&self) -> String {
        // SAFETY: takes nothing.
        let kind = unsafe { self.source.r#type() };
        kind.map_or_else(String::new, |kind| kind.to_string())
    }

    fn longest(&self) -> u32 {
        self.shape.0.max(self.shape.1)
    }

    /// The first picture in it, upright, with no side longer than `side`.
    fn draw(&self, side: u32) -> Option<CFRetained<CGImage>> {
        let side = CFNumber::new_i64(i64::from(side.min(self.longest())));
        let yes = CFBoolean::new(true);
        // SAFETY: constants on every iOS.
        let options: [(&CFString, &CFType); 4] = unsafe {
            [
                (kCGImageSourceCreateThumbnailFromImageAlways, yes),
                (kCGImageSourceCreateThumbnailWithTransform, yes),
                (kCGImageSourceShouldCacheImmediately, yes),
                (kCGImageSourceThumbnailMaxPixelSize, &side),
            ]
        };
        let options = words(&options);
        // SAFETY: each option has the kind of value that it expects.
        unsafe { self.source.thumbnail_at_index(0, Some((*options).as_ref())) }
    }

    fn small(&self) -> Option<Vec<u8>> {
        if self.longest() <= SMALL {
            return None;
        }
        let less = self.draw(SMALL)?;
        let kind = self.kind();
        let has_holes = kind != JPEG && AS_THEY_ARE.iter().any(|(own, _)| *own == kind);
        let kinds = if has_holes {
            &[PNG, JPEG][..]
        } else {
            &[JPEG][..]
        };
        let mut made = kinds.iter().filter_map(|kind| pack(&less, kind));
        made.find(|bytes| bytes.len() as u64 <= MAX_THUMBNAIL)
    }
}

/// Puts one picture into a file or into the memory, and nothing else: no place, no time and
/// no name of the camera.
fn write(to: &CGImageDestination, image: &CGImage, quality: f64) -> bool {
    let quality = CFNumber::new_f64(quality);
    // SAFETY: a constant on every iOS.
    let options: [(&CFString, &CFType); 1] =
        unsafe { [(kCGImageDestinationLossyCompressionQuality, &quality)] };
    let options = words(&options);
    // SAFETY: the option has the kind of value that it expects, and this comes once.
    unsafe {
        to.add_image(image, Some((*options).as_ref()));
        to.finalize()
    }
}

fn pack(image: &CGImage, kind: &str) -> Option<Vec<u8>> {
    let data = CFMutableData::new(None, 0)?;
    let kind = CFString::from_str(kind);
    // SAFETY: there are no options, and nobody else changes the data.
    let to = unsafe { CGImageDestination::with_data(&data, &kind, 1, None) }?;
    write(&to, image, 0.8).then(|| data.to_vec())
}

/// Makes a JPEG of all of it, upright.
fn convert(source: &Source, into: &Path) -> Option<About> {
    let image = source.draw(source.longest())?;
    let url = CFURL::from_file_path(into)?;
    let kind = CFString::from_str(JPEG);
    // SAFETY: there are no options.
    let to = unsafe { CGImageDestination::with_url(&url, &kind, 1, None) }?;
    write(&to, &image, 0.9).then(|| About {
        mime: "image/jpeg".into(),
        shape: source.shape,
        small: source.small(),
    })
}

/// The same with everything that the photo says about itself, also which way up it is.
fn convert_whole(source: &Source, into: &Path) -> Option<About> {
    let url = CFURL::from_file_path(into)?;
    let kind = CFString::from_str(JPEG);
    // SAFETY: there are no options.
    let to = unsafe { CGImageDestination::with_url(&url, &kind, 1, None) }?;
    let quality = CFNumber::new_f64(0.95);
    // SAFETY: a constant on every iOS.
    let options: [(&CFString, &CFType); 1] =
        unsafe { [(kCGImageDestinationLossyCompressionQuality, &quality)] };
    let options = words(&options);
    // SAFETY: the option has the kind of value that it expects, and this comes once.
    let is_made = unsafe {
        to.add_image_from_source(&source.source, 0, Some((*options).as_ref()));
        to.finalize()
    };
    is_made.then(|| About {
        mime: "image/jpeg".into(),
        shape: source.shape,
        // Drive makes no use of it.
        small: None,
    })
}

/// Makes a file of what the camera has just seen.
pub fn take_shot(shot: &UIImage, into: &Path) -> Option<About> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| {
        // Nothing is lost here that anyone could see, and ImageIO turns it upright.
        let bytes = shot.jpeg_representation(1.)?.to_vec();
        convert(&Source::bytes(&bytes, Reading::Own)?, into)
    })
}

/// Copies a photo of the phone's library to `into`. What not every app and browser can show
/// becomes JPEG, in full size. For Drive it is `whole`, with everything that it says about
/// itself, because there somebody is asked about the place.
pub fn take_photo(from: &Path, into: &Path, whole: bool) -> Option<About> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| {
        let source = Source::file(from, Reading::Own)?;
        let kind = source.kind();
        let as_it_is = AS_THEY_ARE.iter().find(|(own, _)| *own == kind);
        let Some((_, mime)) = as_it_is else {
            return if whole {
                convert_whole(&source, into)
            } else {
                convert(&source, into)
            };
        };
        fs::copy(from, into).ok()?;
        Some(About {
            mime: (*mime).into(),
            shape: source.shape,
            small: source.small(),
        })
    })
}

/// The longest side of a picture for a profile that is drawn again. Nobody sees it larger.
const PORTRAIT: u32 = 1024;

/// A smaller JPEG of a picture, upright, for a profile.
pub fn portrait(path: &Path) -> Option<Vec<u8>> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| {
        let image = Source::file(path, Reading::Own)?.draw(PORTRAIT)?;
        pack(&image, JPEG)
    })
}

/// The size of a picture, and the small one for it.
pub type Inspected = ((u32, u32), Option<Vec<u8>>);

/// For a picture in a file that goes as it is.
pub fn inspect(path: &Path) -> Option<Inspected> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| {
        let source = Source::file(path, Reading::Own)?;
        Some((source.shape, source.small()))
    })
}

/// A picture that is ready to be shown, and how much memory it takes.
pub type Drawn = (Retained<UIImage>, usize);

fn drawn(source: Option<Source>, side: u32) -> Option<Drawn> {
    let image = source?.draw(side)?;
    let size = CGImage::width(Some(&image)) * CGImage::height(Some(&image)) * 4;
    Some((UIImage::imageWithCGImage(&image), size))
}

/// The preview of a picture that someone sent.
pub fn of_bytes(bytes: &[u8], side: u32) -> Option<Drawn> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| drawn(Source::bytes(bytes, Reading::Preview), side))
}

/// One that someone opened.
pub fn of_file(path: &Path, side: u32) -> Option<Drawn> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    autoreleasepool(|_| drawn(Source::file(path, Reading::Whole), side))
}

/// What stands in for a picture until it is there. This phone has made it, and it is so small that
/// the main thread draws it, which may not wait for a turn.
pub fn stand_in(bytes: &[u8]) -> Option<Retained<UIImage>> {
    /// As large as it is.
    const SIDE: u32 = 32;
    let source = Source::bytes(bytes, Reading::Preview);
    let source = source.filter(|source| source.longest() <= SIDE);
    autoreleasepool(|_| drawn(source, SIDE)).map(|(image, _)| image)
}
