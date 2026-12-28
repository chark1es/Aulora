//! Media Foundation, with the engine that Edge once played its films with. All of it lives in
//! one thread, see `thread`.

use std::{os::windows::ffi::OsStrExt as _, path::Path};

use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use windows::{
    Win32::{
        Foundation::{RECT, S_OK},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
            WICBitmapCacheOnDemand,
        },
        Media::MediaFoundation::{
            CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFByteStream, IMFMediaEngine,
            IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify,
            IMFMediaEngineNotify_Impl, MF_ACCESSMODE_READ, MF_FILE_ACCESSMODE, MF_FILE_FLAGS,
            MF_FILE_OPENMODE, MF_FILEFLAGS_NONE, MF_MEDIA_ENGINE_CALLBACK,
            MF_MEDIA_ENGINE_ERR_DECODE, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
            MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_VERSION, MFSTARTUP_NOSOCKET,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::{BSTR, HRESULT, IUnknown, Interface as _, PCWSTR},
};

use crate::{Engine, Frame, Kind, Look, Order, Problem, State, fitting};

/// Four bytes for each point: blue, green, red and one that means nothing.
const BGRA: u32 = 87;
/// It knows the length and the size from here on, and has a picture from the next on.
const HAS_METADATA: u16 = 1;
const HAS_DATA: u16 = 2;

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type CreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type CreateFile = unsafe extern "system" fn(
    MF_FILE_ACCESSMODE,
    MF_FILE_OPENMODE,
    MF_FILE_FLAGS,
    PCWSTR,
    *mut Option<IMFByteStream>,
) -> HRESULT;

/// Media Foundation itself. Some editions of Windows come without it, and the app has to start
/// there too, so it is looked for only here.
struct Foundation {
    library: Library,
    has_com: bool,
}

impl Foundation {
    fn start() -> Result<Self, Problem> {
        // SAFETY: only the system's own folder is searched, the types of the functions are
        // those of the documentation, and what starts here ends in `drop`, in this thread.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let library = Library::load_with_flags("mfplat.dll", LOAD_LIBRARY_SEARCH_SYSTEM32);
            let library = library.map_err(|_| Problem::Nothing)?;
            let startup = library.get::<Startup>(b"MFStartup\0");
            let startup = *startup.map_err(|_| Problem::Nothing)?;
            let has_com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let foundation = Self { library, has_com };
            // Without its network. Nothing here may lead there.
            startup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .ok()
                .map_err(|_| Problem::Nothing)?;
            Ok(foundation)
        }
    }

    fn attributes(&self) -> Option<IMFAttributes> {
        // SAFETY: as documented. It leaves an object behind that is ours, or nothing.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let create = *self
                .library
                .get::<CreateAttributes>(b"MFCreateAttributes\0")
                .ok()?;
            let mut made = None;
            create(&raw mut made, 2).ok().ok()?;
            made
        }
    }

    fn file(&self, path: &Path) -> Option<IMFByteStream> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: as above, and the path ends with a zero and lives longer than the call.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let create = *self.library.get::<CreateFile>(b"MFCreateFile\0").ok()?;
            let mut made = None;
            let mode = MF_OPENMODE_FAIL_IF_NOT_EXIST;
            let path = PCWSTR(path.as_ptr());
            create(
                MF_ACCESSMODE_READ,
                mode,
                MF_FILEFLAGS_NONE,
                path,
                &raw mut made,
            )
            .ok()
            .ok()?;
            made
        }
    }
}

impl Drop for Foundation {
    fn drop(&mut self) {
        // SAFETY: it belongs to the start in this thread, and nothing of it is left by now.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            if let Ok(shutdown) = self.library.get::<Shutdown>(b"MFShutdown\0") {
                let _ = shutdown();
            }
            if self.has_com {
                CoUninitialize();
            }
        }
    }
}

/// The engine wants to tell someone. `look` asks it instead.
#[windows_core::implement(IMFMediaEngineNotify)]
struct Nobody;

impl IMFMediaEngineNotify_Impl for Nobody_Impl {
    fn EventNotify(&self, _: u32, _: usize, _: u32) -> windows_core::Result<()> {
        Ok(())
    }
}

/// Its fields go in this order, and Media Foundation has to go last.
pub struct Windows {
    engine: IMFMediaEngine,
    images: Option<IWICImagingFactory>,
    kind: Kind,
    speed: f64,
    /// When the newest picture was due.
    last: Option<i64>,
    _foundation: Foundation,
}

impl Windows {
    pub fn open(path: &Path, kind: &Kind) -> Result<Self, Problem> {
        let foundation = Foundation::start()?;
        let attributes = foundation.attributes().ok_or(Problem::Nothing)?;
        let file = foundation.file(path).ok_or(Problem::Unread)?;
        // Only its ending counts. The engine never opens it, since it gets the open file.
        let name = BSTR::from(format!("aulora.{}", kind.ending));
        // SAFETY: all objects are live and belong to this thread. The engine keeps those that
        // it still needs.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let nobody: IMFMediaEngineNotify = Nobody.into();
            let made = attributes
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &nobody)
                .and_then(|()| attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, BGRA))
                .and_then(|()| {
                    let engines: IMFMediaEngineClassFactory = CoCreateInstance(
                        &CLSID_MFMediaEngineClassFactory,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )?;
                    engines.CreateInstance(0, &attributes)
                });
            let engine = made.map_err(|_| Problem::Nothing)?;
            let images = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
            let opened = Self {
                engine,
                images: images.ok(),
                kind: kind.clone(),
                speed: 1.,
                last: None,
                _foundation: foundation,
            };
            let more: windows_core::Result<IMFMediaEngineEx> = opened.engine.cast();
            more.and_then(|more| more.SetSourceFromByteStream(&file, &name))
                .map_err(|_| opened.missing())?;
            Ok(opened)
        }
    }

    fn missing(&self) -> Problem {
        Problem::Missing(self.kind.words())
    }

    /// The time of a new picture that is due now.
    fn due(&self) -> Option<i64> {
        let mut time = 0;
        // SAFETY: as documented. It says with another success that there is no new one, which
        // the usual call hides.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let due = unsafe {
            (self.engine.vtable().OnVideoStreamTick)(self.engine.as_raw(), &raw mut time)
        };
        (due == S_OK).then_some(time)
    }
}

impl Engine for Windows {
    fn order(&mut self, order: Order) {
        // SAFETY: plain orders to a live engine in its own thread. What fails shows in `look`.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let _ = unsafe {
            match order {
                // It begins again by itself after the end.
                Order::Play => self
                    .engine
                    .SetPlaybackRate(self.speed)
                    .and_then(|()| self.engine.Play()),
                Order::Pause => self.engine.Pause(),
                Order::Seek(to) => self.engine.SetCurrentTime(to),
                Order::Volume(volume) => self.engine.SetVolume(volume),
                Order::Speed(speed) => {
                    self.speed = speed;
                    self.engine.SetPlaybackRate(speed)
                }
            }
        };
    }

    fn look(&mut self) -> Look {
        // SAFETY: plain questions to a live engine in its own thread.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let error = self
                .engine
                .GetError()
                .ok()
                .map(|error| error.GetErrorCode());
            let problem = match error {
                None | Some(0) => None,
                Some(code) if i32::from(code) == MF_MEDIA_ENGINE_ERR_DECODE.0 => {
                    Some(Problem::Broken)
                }
                Some(_) => Some(self.missing()),
            };
            let length = self.engine.GetDuration();
            let at = self.engine.GetCurrentTime();
            let ready = self.engine.GetReadyState();
            let is_known = ready >= HAS_METADATA;
            let state = if !is_known {
                State::Opening
            } else if self.engine.IsEnded().as_bool() {
                State::Ended
            } else if self.engine.IsPaused().as_bool() {
                State::Paused
            } else {
                State::Playing
            };
            // A film whose picture it can't show plays its sound.
            let is_blind = is_known && self.kind.is_film && !self.engine.HasVideo().as_bool();
            let film = self.kind.codecs.first().filter(|_| is_blind);
            Look {
                state,
                at: if at.is_finite() { at.max(0.) } else { 0. },
                length: (length.is_finite() && length > 0.).then_some(length),
                lacks: film.map(|film| (*film).to_owned()),
                problem,
            }
        }
    }

    fn frame(&mut self) -> Option<Frame> {
        // SAFETY: plain questions to a live engine in its own thread.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let (has_film, ready) = unsafe { (self.engine.HasVideo(), self.engine.GetReadyState()) };
        if !has_film.as_bool() || ready < HAS_DATA {
            return None;
        }
        let due = self.due()?;
        if self.last == Some(due) {
            return None;
        }
        let images = self.images.as_ref()?;
        let (mut wide, mut high) = (0, 0);
        // SAFETY: the numbers and the bitmap live longer than the calls, and the bytes are as
        // many as the rows of the bitmap have.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let size = self
                .engine
                .GetNativeVideoSize(Some(&raw mut wide), Some(&raw mut high));
            size.ok()?;
            let (wide, high) = fitting(wide, high);
            if wide == 0 || high == 0 {
                return None;
            }
            let picture = images
                .CreateBitmap(
                    wide,
                    high,
                    &GUID_WICPixelFormat32bppBGRA,
                    WICBitmapCacheOnDemand,
                )
                .ok()?;
            let whole = RECT {
                left: 0,
                top: 0,
                right: wide.cast_signed(),
                bottom: high.cast_signed(),
            };
            let target: IUnknown = picture.cast().ok()?;
            self.engine
                .TransferVideoFrame(&target, None, &whole, None)
                .ok()?;
            let mut bytes = vec![0; wide as usize * high as usize * 4];
            picture
                .CopyPixels(std::ptr::null(), wide * 4, &mut bytes)
                .ok()?;
            for point in bytes.as_chunks_mut::<4>().0 {
                point[3] = 0xff;
            }
            self.last = Some(due);
            Some(Frame { wide, high, bytes })
        }
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        // SAFETY: a last order to a live engine. It lets go of the file with it.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let _ = unsafe { self.engine.Shutdown() };
    }
}
