//! What AVFoundation needs to play a file of which parts are still missing. The desktop on macOS
//! and the iPhone's app both read with it. Elsewhere this crate is empty.
#![cfg(target_vendor = "apple")]

use std::{ops::Range, path::Path, sync::Arc};

use aulora_media_kind::{Feed, Kind, Question, Reader};
use dispatch2::{DispatchQueue, DispatchRetained};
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
    NSData, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};

/// Writes down what the system asks and gets, for the test. An app does nothing here.
macro_rules! note {
    ($($words:tt)*) => {
        #[cfg(test)]
        tests::note(format!($($words)*));
    };
}

/// Why a question gets no answer. The system passes it on below its own error, so whoever reads
/// that knows whether it was us.
#[derive(Clone, Copy, Debug)]
enum Unanswered {
    NoThread = 1,
    /// The player has gone, the rest never comes, or the copy can't be read.
    Gone = 2,
}

impl Unanswered {
    fn error(self) -> Retained<NSError> {
        let domain = NSString::from_str("dev.spwnd.aulora.player-file");
        NSError::new(self as isize, &domain)
    }
}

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
    feed: Arc<Feed<Asked>>,
    name: &'static str,
    /// The system asks on it, one question after the other.
    queue: DispatchRetained<DispatchQueue>,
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
            note!("{request:p} comes");
            let Feeds { feed, name, queue } = self.ivars();
            let (feed, name) = (Arc::clone(feed), *name);
            let taken = Taken(request.retain());
            // Behind this call on the same queue. Otherwise the feed's thread could be done with
            // the question before the system knows that anybody takes it.
            queue.exec_async(move || taken.begin(&feed, name));
            true
        }

        /// Such as when somebody has chosen another place meanwhile.
        #[unsafe(method(resourceLoader:didCancelLoadingRequest:))]
        fn is_cancelled(
            &self,
            _: &AVAssetResourceLoader,
            _request: &AVAssetResourceLoadingRequest,
        ) {
            // It says so itself by now.
            note!("{_request:p} is taken back");
            self.ivars().feed.cancelled();
        }
    }
);

/// What the system wants to know, before anybody has looked at it.
struct Taken(Retained<AVAssetResourceLoadingRequest>);

// SAFETY: the system takes its answer from any thread, and only one has it at a time.
// nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
unsafe impl Send for Taken {}

impl Taken {
    /// Says what kind of file it is, and passes on which piece is wanted.
    fn begin(self, feed: &Feed<Asked>, name: &str) {
        let Self(request) = self;
        // SAFETY: plain answers to a live request, whose numbers are of this file.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            if request.isCancelled() {
                note!("{:p} was taken back before we looked", &*request);
                return;
            }
            note!(
                "{:p} wants {:?} (from, length, all to the end), and the kind and size: {}",
                &*request,
                request.dataRequest().map(|data| (
                    data.requestedOffset(),
                    data.requestedLength(),
                    data.requestsAllDataToEndOfResource()
                )),
                request.contentInformationRequest().is_some(),
            );
            if let Some(about) = request.contentInformationRequest() {
                about.setContentType(Some(&NSString::from_str(name)));
                about.setContentLength(feed.size().cast_signed());
                about.setByteRangeAccessSupported(true);
            }
            let Some(data) = request.dataRequest() else {
                note!("{:p} ends without data", &*request);
                return request.finishLoading();
            };
            let asked = Asked {
                request: request.clone(),
                data,
            };
            if !feed.ask(asked) {
                let why = Unanswered::NoThread;
                note!("{:p} fails: {why:?}", &*request);
                request.finishLoadingWithError(Some(&why.error()));
            }
        }
    }
}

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
        unsafe {
            self.data.respondWithData(&NSData::with_bytes(bytes));
            note!(
                "{:p} gets {} bytes, and is at {}",
                &*self.request,
                bytes.len(),
                self.data.currentOffset(),
            );
        }
    }

    fn end(self, is_whole: bool) {
        // SAFETY: the last word to a live request.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            if is_whole {
                note!("{:p} ends well", &*self.request);
                self.request.finishLoading();
            } else {
                let why = Unanswered::Gone;
                note!("{:p} fails: {why:?}", &*self.request);
                self.request.finishLoadingWithError(Some(&why.error()));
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
/// Open it only once `Coming::look_at` knows its kind. AVFoundation waits less than ten seconds for
/// what it needs to open a file, and as long as it takes for everything else. A sound of less than
/// about 16 kB has to be here whole. In the apps every file up to 4 MiB is one part, so it is.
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
                feed: Arc::new(Feed::new(reader)),
                name,
                queue: DispatchQueue::new("dev.spwnd.aulora.player-file", None),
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
            let own = ProtocolObject::from_ref(&**feeder);
            asset
                .resourceLoader()
                .setDelegate_queue(Some(own), Some(&feeder.ivars().queue));
        }
        asset
    };
    Ok((asset, feeder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::{Coming, LocalCopy, clear, look_at, samples, while_it_slowly_comes};
    use std::{
        io::Cursor,
        sync::{Mutex, PoisonError},
        time::{Duration, Instant},
    };

    /// As in the apps, see `aulora_api::attachments::PART`. Only the last part of a file is
    /// smaller.
    const PART: usize = 4 * 1024 * 1024;
    /// So much of a part goes to the system at once.
    const PIECE: usize = 256 * 1024;

    /// The notes are those of one test.
    static ALONE: Mutex<()> = Mutex::new(());
    static NOTES: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());

    pub(super) fn note(words: String) {
        let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        notes.push((Instant::now(), words));
    }

    /// What was written down since the last call, each with its milliseconds since `begin`.
    fn noted(begin: Instant) -> String {
        let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        let line = |(at, words): (Instant, String)| {
            let at = at.saturating_duration_since(begin).as_secs_f64() * 1000.;
            format!("\n    {at:.2} {words}")
        };
        notes.drain(..).map(line).collect()
    }

    /// An error, and what each of them says is behind it.
    fn chain(error: Option<Retained<NSError>>) -> String {
        let mut all = vec![];
        let mut next = error;
        while let Some(error) = next.filter(|_| all.len() < 8) {
            let reason = error.localizedFailureReason();
            let reason = reason.map(|words| words.to_string()).unwrap_or_default();
            all.push(format!("{} {} ({reason})", error.domain(), error.code()));
            next = error.underlyingErrors().firstObject();
        }
        all.join(" < ")
    }

    /// How long it is, and what the system says about that: 2 is well, and 3 has an error.
    fn length_of(asset: &AVURLAsset) -> (f64, String) {
        let key = NSString::from_str("duration");
        let mut error: Option<Retained<NSError>> = None;
        // SAFETY: plain questions to a live asset, and the first one waits for the answer. The
        // second one has these types in the documentation.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let length = asset.duration().seconds();
            let status: isize = msg_send![asset, statusOfValueForKey: &*key, error: &mut error];
            (length, format!("status {status} {}", chain(error)))
        }
    }

    fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let inside = parts.concat();
        let size = u32::try_from(inside.len() + 8).unwrap();
        [&size.to_be_bytes()[..], name, &inside].concat()
    }

    fn numbers(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|one| one.to_be_bytes()).collect()
    }

    /// What describes so many moments of silence, four bytes each, which begin at byte 28.
    fn index(moments: u32) -> Vec<u8> {
        const RATE: u32 = 44_100;
        let matrix = numbers(&[0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000]);
        let sound = [
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0][..],
            &[0, 2, 0, 16, 0, 0, 0, 0],
            &numbers(&[RATE << 16]),
        ];
        let table = boxed(
            b"stbl",
            &[
                &boxed(b"stsd", &[&numbers(&[0, 1]), &boxed(b"sowt", &sound)]),
                &boxed(b"stts", &[&numbers(&[0, 1, moments, 1])]),
                &boxed(b"stsc", &[&numbers(&[0, 1, 1, moments, 1])]),
                &boxed(b"stsz", &[&numbers(&[0, 4, moments])]),
                &boxed(b"stco", &[&numbers(&[0, 1, 28])]),
            ],
        );
        let place = [&numbers(&[0, 1])[..], &boxed(b"url ", &[&numbers(&[1])])];
        let media = [
            boxed(b"mdhd", &[&numbers(&[0, 0, 0, RATE, moments, 0])]),
            boxed(b"hdlr", &[&[0; 4], b"mhlrsoun", &[0; 13]]),
            boxed(
                b"minf",
                &[
                    &boxed(b"smhd", &[&[0; 8]]),
                    &boxed(b"dinf", &[&boxed(b"dref", &place)]),
                    &table,
                ],
            ),
        ];
        let whole = [
            &numbers(&[0, 0, 0, RATE, moments, 0x1_0000, 0x100_0000, 0, 0])[..],
            &matrix,
            &numbers(&[0, 0, 0, 0, 0, 0, 2]),
        ];
        let track = [
            &numbers(&[7, 0, 0, 1, 0, moments, 0, 0, 0, 0x100_0000])[..],
            &matrix,
            &numbers(&[0, 0]),
        ];
        let track = [boxed(b"tkhd", &track), boxed(b"mdia", &[&media.concat()])];
        boxed(
            b"moov",
            &[&boxed(b"mvhd", &whole), &boxed(b"trak", &[&track.concat()])],
        )
    }

    /// One of up to this many bytes, and at most three less. It describes itself at its end, as
    /// films of many cameras do.
    fn film(size: usize) -> Vec<u8> {
        let moments = (size - 28 - index(0).len()) / 4;
        let kind = boxed(b"ftyp", &[b"qt  \x20\x05\x03\0qt  "]);
        let sound = boxed(b"mdat", &[&vec![0; moments * 4]]);
        [kind, sound, index(u32::try_from(moments).unwrap())].concat()
    }

    /// Silence too, which begins at byte 44.
    fn sound(size: usize) -> Vec<u8> {
        let size = u32::try_from(size).unwrap();
        let mut file = b"RIFF".to_vec();
        file.extend((size - 8).to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        file.extend(44_100_u32.to_le_bytes());
        file.extend(176_400_u32.to_le_bytes());
        file.extend(b"\x04\0\x10\0data");
        file.extend((size - 44).to_le_bytes());
        file.resize(size as usize, 0);
        file
    }

    /// The apps open a player as soon as the kind is known. If the system needed more than that, a
    /// slow connection would make it give up.
    #[test]
    fn what_is_here_by_then_is_enough_to_open_a_file() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let place = std::env::temp_dir().join(format!("aulora-opens-{}", std::process::id()));
        for file in [
            sound(PART * 2 + 1_000),
            film(PART * 2 + 1_000),
            film(PART * 2 + 300),
        ] {
            let copy = LocalCopy::begin(&place).unwrap();
            let coming = Coming::new(copy, file.len() as u64, PART as u64).unwrap();
            let kind = loop {
                let from = usize::try_from(coming.next().unwrap()).unwrap();
                let part = &file[from..file.len().min(from + PART)];
                coming.put(from as u64, part).unwrap();
                if let Some(kind) = coming.look_at().unwrap() {
                    break kind;
                }
            };
            let ending = kind.ending;
            let begin = Instant::now();
            let (reader, leash) = coming.open();
            let (asset, _feeder) = asset(Source::Parts(reader), &kind).unwrap();
            let (length, says) = length_of(&asset);
            let notes = noted(begin);
            drop(leash);
            let right = file.len() as f64 / 176_400.;
            let is_right = (length - right).abs() < 0.01;
            assert!(is_right, "{ending}: {length} s, not {right}, {says}{notes}");
        }
        clear(&place);
    }

    /// The player itself needs the main thread, which belongs to the tests. What it reads the
    /// file with doesn't.
    #[test]
    fn avfoundation_reads_a_file_while_it_comes() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let files = [
            ("a small sound in one part", samples::silence()),
            (
                "a film whose index goes over in two pieces",
                film(PIECE + 300),
            ),
            ("a film whose index lies in two parts", film(PART + 300)),
            ("a film with a last part of a few bytes", film(PART + 4)),
        ];
        let mut wrong = vec![];
        for (name, file) in files {
            let kind = look_at(&mut Cursor::new(&file)).unwrap();
            let right = match file.len() {
                4_044 => 0.25,
                size => (size - 28 - index(0).len()) as f64 / 4. / 44_100.,
            };
            for pause in [5, 5, 5, 5, 5, 100, 100, 400] {
                let begin = Instant::now();
                let kind = kind.clone();
                let pace = (PART as u64, Duration::from_millis(pause));
                let (length, says) = while_it_slowly_comes("apple", &file, pace, move |reader| {
                    let (asset, _feeder) = asset(Source::Parts(reader), &kind).unwrap();
                    length_of(&asset)
                });
                let notes = noted(begin);
                if (length - right).abs() > 0.01 {
                    let words = format!("{name}, {pause} ms for a part: {length} s, not {right}");
                    wrong.push(format!("{words}, {says}{notes}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
