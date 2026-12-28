//! What AVFoundation needs to play a file of which parts are still missing. The desktop on macOS
//! and the iPhone's app both read with it. Elsewhere this crate is empty.
#![cfg(target_vendor = "apple")]

use std::{path::Path, time::Duration};

use aulora_media_kind::{Kind, Reader};
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread as _, DefinedClass as _, Message as _, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_av_foundation::{
    AVAssetReferenceRestrictions, AVAssetResourceLoader, AVAssetResourceLoaderDelegate,
    AVAssetResourceLoadingRequest, AVURLAsset, AVURLAssetReferenceRestrictionsKey,
};
use objc2_foundation::{
    NSData, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};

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

pub struct Feeds {
    reader: Reader,
    name: &'static str,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Drop` isn't implemented.
    #[unsafe(super(NSObject))]
    #[name = "AuloraComingFile"]
    #[ivars = Feeds]
    pub struct Feeder;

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

/// Where a player reads.
pub enum Source<'a> {
    /// The system opens it itself.
    File(&'a Path),
    /// One that can still be coming. Keep its leash too, and drop that before the player.
    Parts(Reader),
}

/// Why there is no asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unplayable {
    /// The system plays nothing of this kind.
    Kind,
    /// It can't say where the file is.
    File,
}

/// The file for an `AVPlayerItem`, and whoever gives it the parts if it is still coming. The
/// system doesn't keep that one, so keep it as long as the player. Nothing that the file names
/// somewhere else is fetched.
///
/// # Errors
///
/// If the system wouldn't play it anyway.
pub fn asset(
    source: Source<'_>,
    kind: &Kind,
) -> Result<(Retained<AVURLAsset>, Option<Retained<Feeder>>), Unplayable> {
    let (url, feeder) = match source {
        Source::File(path) => {
            let path = NSString::from_str(path.to_str().ok_or(Unplayable::File)?);
            (NSURL::fileURLWithPath(&path), None)
        }
        Source::Parts(reader) => {
            let name = system_name(kind.ending).ok_or(Unplayable::Kind)?;
            // Nobody knows such addresses, so the system asks the feeder.
            let address = format!("aulora-copy://file/Aulora.{}", kind.ending);
            let url = NSURL::URLWithString(&NSString::from_str(&address));
            let feeder = Feeder::alloc().set_ivars(Feeds { reader, name });
            // SAFETY: `init` of NSObject has this signature.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            let feeder: Retained<Feeder> = unsafe { msg_send![super(feeder), init] };
            (url.ok_or(Unplayable::File)?, Some(feeder))
        }
    };
    let nothing_elsewhere = NSNumber::new_usize(AVAssetReferenceRestrictions::ForbidAll.0);
    let nothing_elsewhere: Retained<AnyObject> = nothing_elsewhere.into();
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

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::{look_at, samples, while_it_comes};
    use std::io::Cursor;

    /// The player itself needs the main thread, which belongs to the tests. What it reads the
    /// file with doesn't.
    #[test]
    fn avfoundation_reads_a_file_while_it_comes() {
        let sound = samples::silence();
        let kind = look_at(&mut Cursor::new(&sound)).unwrap();
        let length = while_it_comes("avfoundation", &sound, 1_000, move |reader| {
            let (asset, _feeder) = asset(Source::Parts(reader), &kind).unwrap();
            // SAFETY: a plain question to a live asset, which waits for the answer.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe { asset.duration().seconds() }
        });
        assert!((length - 0.25).abs() < 0.01, "{length}");
    }
}
