//! AVFoundation. It is made for the main thread, and nothing in it waits.

use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, Message as _, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_av_foundation::{
    AVAssetReferenceRestrictions, AVAssetResourceLoader, AVAssetResourceLoaderDelegate,
    AVAssetResourceLoadingRequest, AVAudioTimePitchAlgorithmTimeDomain, AVPlayer, AVPlayerItem,
    AVPlayerItemStatus, AVPlayerItemVideoOutput, AVPlayerTimeControlStatus, AVURLAsset,
    AVURLAssetReferenceRestrictionsKey,
};
use objc2_core_foundation::CFString;
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{
    NSData, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};

use super::Input;
use crate::{Engine, Frame, Kind, Look, Order, Problem, State, fitting};
use aulora_media_kind::Reader;

/// In parts of a second that go well into those of films and sounds.
const PARTS: i32 = 90_000;
/// So near to its end a file counts as played to it.
const END: f64 = 0.25;

/// So much goes to it at once, and so much before it has to wait a little between two of them.
/// It says that it has enough by taking its question back, and needs a moment for that.
const ONCE: u64 = 256 * 1024;
const AT_FIRST: u64 = 8 * 1024 * 1024;
const A_LITTLE: Duration = Duration::from_millis(5);

/// What the system calls these formats. It plays no others.
fn system_name(ending: &str) -> Option<&'static str> {
    Some(match ending {
        "mp4" => "public.mpeg-4",
        "mov" => "com.apple.quicktime-movie",
        "m4a" => "com.apple.m4a-audio",
        "mp3" => "public.mp3",
        "aac" => "public.aac-audio",
        "wav" => "com.microsoft.waveform-audio",
        "aiff" => "public.aiff-audio",
        "caf" => "com.apple.coreaudio-format",
        "flac" => "org.xiph.flac",
        "amr" => "org.3gpp.adaptive-multi-rate-audio",
        _ => return None,
    })
}

struct Feeds {
    reader: Reader,
    name: &'static str,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Drop` isn't implemented.
    #[unsafe(super(NSObject))]
    #[name = "AuloraComingFile"]
    #[ivars = Feeds]
    struct Feeder;

    // SAFETY: the protocol asks for nothing that NSObject doesn't have.
    unsafe impl NSObjectProtocol for Feeder {}

    // SAFETY: the method has the signature that the protocol declares.
    unsafe impl AVAssetResourceLoaderDelegate for Feeder {
        #[unsafe(method(resourceLoader:shouldWaitForLoadingOfRequestedResource:))]
        fn waits(
            &self,
            _loader: &AVAssetResourceLoader,
            request: &AVAssetResourceLoadingRequest,
        ) -> bool {
            let Feeds { reader, name } = self.ivars();
            let (reader, name) = (reader.clone(), *name);
            let asked = Asked(request.retain());
            let thread = std::thread::Builder::new().name("player file".into());
            thread.spawn(move || asked.answer(&reader, name)).is_ok()
        }
    }
);

/// A question of the player for a piece of the file.
struct Asked(Retained<AVAssetResourceLoadingRequest>);

// SAFETY: the system hands it out on a queue and takes its answer from any thread. From here on
// only one thread has it.
// nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
unsafe impl Send for Asked {}

impl Asked {
    /// Waits for the parts that it needs, in a thread of its own.
    fn answer(self, reader: &Reader, name: &str) {
        // SAFETY: plain questions and answers to a live request, whose numbers are of this file.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            if let Some(about) = self.0.contentInformationRequest() {
                about.setContentType(Some(&NSString::from_str(name)));
                about.setContentLength(reader.size().cast_signed());
                about.setByteRangeAccessSupported(true);
            }
            let Some(data) = self.0.dataRequest() else {
                return self.0.finishLoading();
            };
            let begins = u64::try_from(data.requestedOffset()).unwrap_or_default();
            let end = if data.requestsAllDataToEndOfResource() {
                reader.size()
            } else {
                let length = u64::try_from(data.requestedLength()).unwrap_or_default();
                begins.saturating_add(length).min(reader.size())
            };
            let mut at = begins;
            while at < end {
                let mut bytes = vec![0; ONCE.min(end - at) as usize];
                let read = reader.fill(at, &mut bytes);
                if self.0.isCancelled() {
                    return;
                }
                if read.is_err() {
                    return self.0.finishLoadingWithError(None);
                }
                data.respondWithData(&NSData::with_bytes(&bytes));
                at += bytes.len() as u64;
                if at - begins > AT_FIRST {
                    std::thread::sleep(A_LITTLE);
                }
            }
            self.0.finishLoading();
        }
    }
}

/// The file for the player, and whoever gives it the parts if it is still coming.
fn asset(
    input: Input,
    kind: &Kind,
) -> Result<(Retained<AVURLAsset>, Option<Retained<Feeder>>), Problem> {
    let (url, feeder) = match input {
        Input::File(path) => {
            let path = NSString::from_str(path.to_str().ok_or(Problem::Unread)?);
            (NSURL::fileURLWithPath(&path), None)
        }
        Input::Parts(reader) => {
            let missing = || Problem::Missing(kind.words());
            let name = system_name(kind.ending).ok_or_else(missing)?;
            // Nobody knows such addresses, so the system asks the feeder.
            let address = format!("aulora-copy://file/Aulora.{}", kind.ending);
            let url = NSURL::URLWithString(&NSString::from_str(&address));
            let feeder = Feeder::alloc().set_ivars(Feeds { reader, name });
            // SAFETY: `init` of NSObject has this signature.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            let feeder: Retained<Feeder> = unsafe { msg_send![super(feeder), init] };
            (url.ok_or(Problem::Unread)?, Some(feeder))
        }
    };
    let nothing_elsewhere = number(AVAssetReferenceRestrictions::ForbidAll.0);
    // SAFETY: the key and the type of its value are those of the documentation. The loader
    // doesn't keep the feeder, so whoever gets the asset keeps both.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let asset = unsafe {
        let key = AVURLAssetReferenceRestrictionsKey;
        let options = NSDictionary::from_retained_objects(&[key], &[nothing_elsewhere]);
        let asset = AVURLAsset::URLAssetWithURL_options(&url, Some(&options));
        if let Some(feeder) = &feeder {
            let queue = DispatchQueue::new("dev.spwnd.aulora.player-file", None);
            let own = ProtocolObject::from_ref(&**feeder);
            asset
                .resourceLoader()
                .setDelegate_queue(Some(own), Some(&queue));
        }
        asset
    };
    Ok((asset, feeder))
}

pub struct Mac {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    /// For the pictures, once it is known how large they are.
    output: Option<Retained<AVPlayerItemVideoOutput>>,
    kind: Kind,
    speed: f64,
    /// Somebody wants to hear it. It pauses by itself at the end.
    plays: bool,
    /// The system doesn't keep it.
    _feeder: Option<Retained<Feeder>>,
}

/// Both are the same object to the system.
fn text(key: &'static CFString) -> &'static NSString {
    // SAFETY: CFString and NSString are toll-free bridged, and both types only stand for an
    // object behind a reference.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe { &*std::ptr::from_ref(key).cast::<NSString>() }
}

fn number(value: usize) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(Retained::into_super(
        NSNumber::new_usize(value),
    )))
}

impl Mac {
    pub fn open(input: Input, kind: &Kind) -> Result<Self, Problem> {
        let main = MainThreadMarker::new().ok_or(Problem::Nothing)?;
        let (asset, feeder) = asset(input, kind)?;
        // SAFETY: the player is made and kept on the main thread, and the time stretching is
        // one of its constants.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let item = AVPlayerItem::playerItemWithAsset(&asset, main);
            if let Some(keeps_pitch) = AVAudioTimePitchAlgorithmTimeDomain {
                item.setAudioTimePitchAlgorithm(keeps_pitch);
            }
            let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
            // Only here, and not on a television in the same network.
            player.setAllowsExternalPlayback(false);
            Ok(Self {
                player,
                item,
                output: None,
                kind: kind.clone(),
                speed: 1.,
                plays: false,
                _feeder: feeder,
            })
        }
    }

    fn at(&self) -> f64 {
        // SAFETY: plain questions to live objects.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let at = unsafe { self.item.currentTime().seconds() };
        if at.is_finite() { at.max(0.) } else { 0. }
    }

    fn length(&self) -> Option<f64> {
        // SAFETY: as above.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let length = unsafe { self.item.duration().seconds() };
        (length.is_finite() && length > 0.).then_some(length)
    }

    fn is_at_end(&self) -> bool {
        self.length()
            .is_some_and(|length| self.at() + END >= length)
    }

    fn seek(&self, to: f64) {
        // SAFETY: plain numbers for a live object. Without room on both sides it goes to this
        // very moment, and not to the next whole picture.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let (to, exactly) = (CMTime::with_seconds(to, PARTS), CMTime::new(0, 1));
            self.player
                .seekToTime_toleranceBefore_toleranceAfter(to, exactly, exactly);
        }
    }

    /// Asks for the pictures, as large as they are drawn.
    fn wants_pictures(&mut self) {
        // SAFETY: a plain question to a live object.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let size = unsafe { self.item.presentationSize() };
        let whole = (size.width as u32, size.height as u32);
        if self.output.is_some() || whole.0 == 0 || whole.1 == 0 {
            return;
        }
        // SAFETY: constants of the system.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let (points, across, down) = unsafe {
            (
                text(kCVPixelBufferPixelFormatTypeKey),
                text(kCVPixelBufferWidthKey),
                text(kCVPixelBufferHeightKey),
            )
        };
        let mut keys = vec![points];
        let mut values = vec![number(kCVPixelFormatType_32BGRA as usize)];
        let fits = fitting(whole.0, whole.1);
        if fits != whole {
            // The output has them as they are stored, and the item says how they are seen.
            let stored = self.kind.stored;
            let lies = stored.is_some_and(|(wide, high)| (wide > high) != (whole.0 > whole.1));
            let (wide, high) = if lies { (fits.1, fits.0) } else { fits };
            keys.extend([across, down]);
            values.extend([number(wide as usize), number(high as usize)]);
        }
        let attributes = NSDictionary::from_retained_objects(&keys, &values);
        // SAFETY: the keys and the types of their values are those of the documentation.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
                AVPlayerItemVideoOutput::alloc(),
                Some(&attributes),
            );
            self.item.addOutput(&output);
            self.output = Some(output);
        }
    }
}

impl Engine for Mac {
    fn order(&mut self, order: Order) {
        // SAFETY: plain orders to a live player on the main thread.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            match order {
                Order::Play => {
                    if self.is_at_end() {
                        self.seek(0.);
                    }
                    self.plays = true;
                    self.player.setRate(self.speed as f32);
                }
                Order::Pause => {
                    self.plays = false;
                    self.player.pause();
                }
                Order::Seek(to) => self.seek(to),
                Order::Volume(volume) => self.player.setVolume(volume as f32),
                Order::Speed(speed) => {
                    self.speed = speed;
                    if self.plays && self.player.rate() != 0. {
                        self.player.setRate(speed as f32);
                    }
                }
            }
        }
    }

    fn look(&mut self) -> Look {
        // SAFETY: plain questions to live objects.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let (status, waits) = unsafe { (self.item.status(), self.player.timeControlStatus()) };
        let mut look = Look {
            at: self.at(),
            length: self.length(),
            ..Look::default()
        };
        if status == AVPlayerItemStatus::Failed {
            // What it says itself is for programmers. It read the file, so what is in there
            // is the likely reason.
            look.problem = Some(Problem::Missing(self.kind.words()));
            return look;
        }
        if status != AVPlayerItemStatus::ReadyToPlay {
            return look;
        }
        if self.kind.is_film {
            self.wants_pictures();
        }
        look.state = if waits != AVPlayerTimeControlStatus::Paused {
            State::Playing
        } else if self.plays && self.is_at_end() {
            State::Ended
        } else {
            State::Paused
        };
        look
    }

    fn frame(&mut self) -> Option<Frame> {
        let output = self.output.as_ref()?;
        // SAFETY: the time comes from the item that the output belongs to, and nobody needs
        // to know when the picture is due.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let buffer = unsafe {
            let now = self.item.currentTime();
            if !output.hasNewPixelBufferForItemTime(now) {
                return None;
            }
            output.copyPixelBufferForItemTime_itemTimeForDisplay(now, std::ptr::null_mut())?
        };
        picture(&buffer)
    }
}

fn picture(buffer: &CVPixelBuffer) -> Option<Frame> {
    let only_read = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: the buffer is locked while its rows are read, and has as many bytes as rows of
    // that length. Without the lock nothing is read.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        if CVPixelBufferLockBaseAddress(buffer, only_read) != 0 {
            return None;
        }
        let (wide, high) = (
            CVPixelBufferGetWidth(buffer),
            CVPixelBufferGetHeight(buffer),
        );
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let start = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
        let frame = (!start.is_null()).then(|| {
            let rows = std::slice::from_raw_parts(start, stride * high);
            Frame::from_rows(rows, stride, wide as u32, high as u32)
        });
        CVPixelBufferUnlockBaseAddress(buffer, only_read);
        frame.flatten()
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        // SAFETY: a plain order. It would go on for a moment otherwise.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { self.player.pause() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::{samples, while_it_comes};
    use std::io::Cursor;

    /// The player itself needs the main thread, which belongs to the tests. What it reads the
    /// file with doesn't.
    #[test]
    fn avfoundation_reads_a_file_while_it_comes() {
        let sound = samples::silence();
        let kind = aulora_media_kind::look_at(&mut Cursor::new(&sound)).unwrap();
        let length = while_it_comes("avfoundation", &sound, 1_000, move |reader| {
            let (asset, _feeder) = asset(Input::Parts(reader), &kind).unwrap();
            // SAFETY: a plain question to a live asset, which waits for the answer.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe { asset.duration().seconds() }
        });
        assert!((length - 0.25).abs() < 0.01, "{length}");
    }
}
