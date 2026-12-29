//! What AVFoundation needs to play a file of which parts are still missing. The desktop on macOS
//! and the iPhone's app both read with it. Elsewhere this crate is empty.
#![cfg(target_vendor = "apple")]

use std::{ops::Range, path::Path};

use aulora_media_kind::{Feed, Kind, Question, Reader};
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread as _, DefinedClass as _, Message as _, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_av_foundation::{
    AVAssetReferenceRestrictions, AVAssetResourceLoader, AVAssetResourceLoaderDelegate,
    AVAssetResourceLoadingDataRequest, AVAssetResourceLoadingRequest, AVURLAsset,
    AVURLAssetReferenceRestrictionsKey,
};
use objc2_foundation::{
    NSData, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};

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
    feed: Feed<Asked>,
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

    // SAFETY: the methods have the signatures that the protocol declares.
    unsafe impl AVAssetResourceLoaderDelegate for Feeder {
        #[unsafe(method(resourceLoader:shouldWaitForLoadingOfRequestedResource:))]
        fn waits(
            &self,
            _loader: &AVAssetResourceLoader,
            request: &AVAssetResourceLoadingRequest,
        ) -> bool {
            let Feeds { feed, name } = self.ivars();
            // SAFETY: plain answers to a live request, whose numbers are of this file.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe {
                if let Some(about) = request.contentInformationRequest() {
                    about.setContentType(Some(&NSString::from_str(name)));
                    about.setContentLength(feed.size().cast_signed());
                    about.setByteRangeAccessSupported(true);
                }
                // Without `return`: the macro makes a `Bool` only of the last value.
                match request.dataRequest() {
                    Some(data) => feed.ask(Asked {
                        request: request.retain(),
                        data,
                    }),
                    None => {
                        request.finishLoading();
                        true
                    }
                }
            }
        }

        /// Such as when somebody has chosen another place meanwhile.
        #[unsafe(method(resourceLoader:didCancelLoadingRequest:))]
        fn is_cancelled(&self, _: &AVAssetResourceLoader, _: &AVAssetResourceLoadingRequest) {
            // It says so itself by now.
            self.ivars().feed.cancelled();
        }
    }
);

/// A question of the player for a piece of the file.
pub struct Asked {
    request: Retained<AVAssetResourceLoadingRequest>,
    data: Retained<AVAssetResourceLoadingDataRequest>,
}

// SAFETY: the system hands both out on a queue and takes its answer from any thread. From here on
// only one thread has them.
// nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
unsafe impl Send for Asked {}

impl Question for Asked {
    fn range(&self) -> Range<u64> {
        // SAFETY: plain questions to a live request.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let begins = u64::try_from(self.data.requestedOffset()).unwrap_or_default();
            if self.data.requestsAllDataToEndOfResource() {
                return begins..u64::MAX;
            }
            let length = u64::try_from(self.data.requestedLength()).unwrap_or_default();
            begins..begins.saturating_add(length)
        }
    }

    fn is_cancelled(&self) -> bool {
        // SAFETY: as above.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { self.request.isCancelled() }
    }

    fn give(&self, bytes: &[u8]) {
        // SAFETY: the next bytes of what a live request wants.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { self.data.respondWithData(&NSData::with_bytes(bytes)) };
    }

    fn end(self, is_whole: bool) {
        // SAFETY: the last word to a live request.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            if is_whole {
                self.request.finishLoading();
            } else {
                self.request.finishLoadingWithError(None);
            }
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
            let feeder = Feeder::alloc().set_ivars(Feeds {
                feed: Feed::new(reader),
                name,
            });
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
