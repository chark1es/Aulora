//! Recording the phone's screen for a call. Android asks each time, and says on the screen that it
//! records.
//!
//! The order is Android's: someone allows it, the service says that it records the screen, and only
//! then the app may fetch the permission. After that `aulora-screens` decides whether anybody still
//! wants it. If nobody does, it goes back at once.
//!
//! The engine records on a thread of its own, which fetches the newest picture as often as the
//! engine wants one. Nothing here waits for the main thread, and the main thread for nothing here.

#[cfg(any(test, all(feature = "calls", target_os = "android")))]
use aulora_media::video::fit_within;

/// How large the recording is for a screen of this size. `most` is for one that is wider than
/// high, and counts the other way round for a phone that is held upright. Both sides are even,
/// which the encoders want.
#[cfg(any(test, all(feature = "calls", target_os = "android")))]
fn fit((width, height): (u32, u32), most: (u32, u32)) -> (u32, u32) {
    let limit = if width >= height {
        most
    } else {
        (most.1, most.0)
    };
    let (width, height) = fit_within((width, height), limit);
    ((width & !1).max(2), (height & !1).max(2))
}

#[cfg(all(feature = "calls", target_os = "android"))]
pub use native::{
    Screens, answered, ask, begin, claim, ended, follow, give_back, is_asking, is_held,
};

/// A build without calls has no button for it.
#[cfg(not(all(feature = "calls", target_os = "android")))]
pub use none::{answered, ask, claim, ended, follow, give_back, is_asking, is_held};

#[cfg(not(all(feature = "calls", target_os = "android")))]
mod none {
    use jni::{
        Env,
        errors::Result,
        sys::{jint, jlong},
    };

    use crate::android::{Activity, Intent};

    pub fn ask(_: &mut Env, _: &Activity) -> Result<()> {
        Ok(())
    }
    pub fn claim() {}
    pub fn answered(_: &mut Env, _: jint, _: &Intent) -> bool {
        false
    }
    pub fn give_back(_: &mut Env) {}
    pub fn follow(_: &mut Env, _: Option<bool>) {}
    pub fn ended(_: jlong) {}
    pub fn is_asking() -> bool {
        false
    }
    pub fn is_held() -> bool {
        false
    }
}

#[cfg(all(feature = "calls", target_os = "android"))]
mod native {
    use std::{
        cell::{Cell, RefCell},
        ptr::null_mut,
        slice,
        sync::{
            Arc, Mutex, OnceLock, PoisonError,
            atomic::{AtomicBool, AtomicI64, Ordering},
            mpsc::{Receiver, RecvTimeoutError, Sender, channel},
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use aulora_media::{
        audio::AudioSink,
        share::{
            Capture, Permission, ShareError, ShareEvent, ShareHost, ShareSink, ShareSource,
            SourceId, SystemAudio, SystemSound,
        },
        video::{Picture, ShareProfile},
    };
    use jni::{
        Env,
        errors::{Error, Result as Told},
        refs::Global,
        sys::{jint, jlong},
    };
    use ndk_sys::{
        AIMAGE_FORMATS, AImage, AImage_delete, AImage_getHeight, AImage_getPlaneData,
        AImage_getPlaneRowStride, AImage_getWidth, AImageReader, AImageReader_acquireLatestImage,
        AImageReader_delete, AImageReader_getWindow, AImageReader_new, ANativeWindow_toSurface,
        media_status_t,
    };

    use super::fit;
    use crate::{
        android::*,
        camera,
        net::{self, with_env},
    };

    const SERVICE: &str = "media_projection";
    /// A value of `DisplayManager`: what is on the phone's own screen, and nothing if the app
    /// drew nothing there itself.
    const FLAG_AUTO_MIRROR: jint = 16;
    /// One is kept to send it again, one is being fetched, and Android writes the third.
    const PICTURES: i32 = 3;
    /// A screen on which nothing moves gives no pictures. Whoever comes into the call meanwhile
    /// needs one all the same.
    const STILL: Duration = Duration::from_secs(1);
    /// How often to look whether someone has turned the phone.
    const LOOK: Duration = Duration::from_millis(500);
    /// How long the engine may take from its yes to the recording.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// What Android has allowed, from the main thread to the engine's.
    static PERMIT: Mutex<Option<Permit>> = Mutex::new(None);
    /// The app has such a permission, or records with it. The service has to say so meanwhile.
    static HELD: AtomicBool = AtomicBool::new(false);
    /// The last recording that Android has ended itself. Each has a number.
    static ENDED: AtomicI64 = AtomicI64::new(0);
    static WAKE: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

    thread_local! {
        /// Android's question stands there.
        static ASKS: Cell<bool> = const { Cell::new(false) };
        static LAST: Cell<jlong> = const { Cell::new(0) };
        /// Since when the engine has had time to begin. Nothing once it has, or if nobody waits.
        static WAITS: Cell<Option<Instant>> = const { Cell::new(None) };
        /// It has wanted to since then.
        static WANTED: Cell<bool> = const { Cell::new(false) };
        static MANAGER: RefCell<Option<Global<MediaProjectionManager<'static>>>> =
            const { RefCell::new(None) };
    }

    struct Permit {
        projection: Global<MediaProjection<'static>>,
        number: jlong,
    }

    /// Android stops recording, and says so on the screen.
    fn stop(projection: &Global<MediaProjection<'static>>) {
        // One that is over already has nothing to stop.
        let _ = with_env(|env| projection.stop(env));
        HELD.store(false, Ordering::Release);
        if let Some(wake) = WAKE.get() {
            // The service says what it does, and has to say less now.
            wake();
        }
    }

    /// Before the first call, on the main thread.
    pub fn begin(env: &mut Env, context: &Context) -> Told<()> {
        let name = env.new_string(SERVICE)?;
        let service = context.get_system_service(env, &name)?;
        let manager = env.cast_local::<MediaProjectionManager>(service)?;
        MANAGER.set(Some(env.new_global_ref(&manager)?));
        let _ = WAKE.set(Box::new(net::waker(env, net::CALLS)?));
        Ok(())
    }

    fn manager<'local>(env: &mut Env<'local>) -> Told<MediaProjectionManager<'local>> {
        MANAGER.with_borrow(|manager| match manager {
            Some(manager) => env.new_local_ref(manager),
            None => Err(Error::NullPtr("a manager for recording the screen")),
        })
    }

    pub fn is_asking() -> bool {
        ASKS.get()
    }

    pub fn is_held() -> bool {
        HELD.load(Ordering::Acquire)
    }

    /// Has Android ask what others may see.
    pub fn ask(env: &mut Env, activity: &Activity) -> Told<()> {
        let intent = manager(env)?.create_screen_capture_intent(env)?;
        ASKS.set(true);
        let asked = activity.start_activity_for_result(env, &intent, crate::app::SCREEN);
        if asked.is_err() {
            ASKS.set(false);
        }
        asked
    }

    /// Someone has answered. If they allowed it, the service has to say that it records the screen
    /// before [`answered`] can fetch that.
    pub fn claim() {
        HELD.store(true, Ordering::Release);
    }

    /// Fetches what someone has allowed. False if they refused, or if it can't be had.
    pub fn answered(env: &mut Env, result: jint, intent: &Intent) -> bool {
        // A value of `Activity`.
        const RESULT_OK: jint = -1;
        ASKS.set(false);
        if result != RESULT_OK || intent.is_null() || !is_held() {
            return false;
        }
        let number = LAST.get() + 1;
        LAST.set(number);
        let fetched = fetch(env, number, result, intent);
        let Ok(projection) = fetched else {
            env.exception_clear();
            return false;
        };
        WAITS.set(Some(Instant::now()));
        WANTED.set(false);
        let permit = Permit { projection, number };
        PERMIT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(permit);
        true
    }

    fn fetch(
        env: &mut Env,
        number: jlong,
        result: jint,
        intent: &Intent,
    ) -> Told<Global<MediaProjection<'static>>> {
        let projection = manager(env)?.get_media_projection(env, result, intent)?;
        if projection.is_null() {
            return Err(Error::NullPtr("a permission to record the screen"));
        }
        // Android 14 records nothing for an app that doesn't listen for the end.
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let listener = ScreenListener::new(env, number, 0)?;
        projection.register_callback(env, &listener, &handler)?;
        env.new_global_ref(&projection)
    }

    /// Nobody wants it any more, or nobody has ever fetched it.
    pub fn give_back(_: &mut Env) {
        WAITS.set(None);
        let permit = PERMIT.lock().unwrap_or_else(PoisonError::into_inner).take();
        match permit {
            Some(permit) => stop(&permit.projection),
            // The engine has it, and stops by itself. Without either it only said that it would.
            None if !RUNS.load(Ordering::Acquire) => HELD.store(false, Ordering::Release),
            None => {}
        }
    }

    /// The engine records now, or a recording is just ending.
    static RUNS: AtomicBool = AtomicBool::new(false);

    /// `shares` says what the call says, or nothing without one. A permission that the engine
    /// never fetched goes back, or the phone would say for ever that it records.
    pub fn follow(env: &mut Env, shares: Option<bool>) {
        let Some(since) = WAITS.get() else { return };
        match shares {
            Some(true) => {
                WANTED.set(true);
                if RUNS.load(Ordering::Acquire) {
                    WAITS.set(None);
                }
            }
            // It hasn't heard of it yet, unless it wanted to and couldn't.
            Some(false) if !WANTED.get() && since.elapsed() < PATIENCE => {}
            _ => give_back(env),
        }
    }

    /// Android has ended this recording, or this app has.
    pub fn ended(number: jlong) {
        ENDED.fetch_max(number, Ordering::AcqRel);
    }

    /// A recording. It is over once this is gone.
    struct Running {
        orders: Option<Sender<()>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for Running {
        fn drop(&mut self) {
            // The thread ends when nobody can say anything to it any more.
            self.orders.take();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub struct Screens;

    impl ShareHost for Screens {
        fn permission(&self, _: bool) -> Permission {
            Permission::AskedEachTime
        }

        fn open_settings(&self) -> Result<(), ShareError> {
            Err(ShareError::Denied)
        }

        fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
            Ok(vec![])
        }

        fn start(
            &self,
            _: SourceId,
            profile: ShareProfile,
            sink: ShareSink,
        ) -> Result<Capture, ShareError> {
            let mut place = PERMIT.lock().unwrap_or_else(PoisonError::into_inner);
            // It was given back meanwhile.
            let permit = place.take().ok_or(ShareError::Cancelled)?;
            // Before anybody else can see that it is gone from there: the call can end right now,
            // and whoever gives it back then has to know that this has it.
            RUNS.store(true, Ordering::Release);
            drop(place);
            let (orders, heard) = channel();
            let projection = Arc::new(permit.projection);
            let own = Arc::clone(&projection);
            let thread = thread::Builder::new()
                .name("call screen".into())
                .spawn(move || {
                    let end = record(&own, permit.number, profile, sink, &heard);
                    RUNS.store(false, Ordering::Release);
                    stop(&own);
                    drop(end);
                });
            match thread {
                Ok(thread) => Ok(Box::new(Running {
                    orders: Some(orders),
                    thread: Some(thread),
                })),
                Err(error) => {
                    RUNS.store(false, Ordering::Release);
                    stop(&projection);
                    Err(ShareError::Failed(error.to_string()))
                }
            }
        }

        fn system_audio(&self) -> SystemAudio {
            SystemAudio::Unsupported
        }

        fn start_audio(&self, _: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
            Err(ShareError::Gone)
        }
    }

    /// Pictures of one size.
    struct Reader {
        reader: *mut AImageReader,
        size: (u32, u32),
        /// The last one, to send it again. It belongs to the reader.
        last: Option<Image>,
    }

    struct Image(*mut AImage);

    impl Drop for Image {
        fn drop(&mut self) {
            // SAFETY: an image that is ours, and it goes only once.
            unsafe { AImage_delete(self.0) };
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            // Before the reader, which has the memory.
            self.last = None;
            // SAFETY: the reader is ours, and nobody has anything of it any more.
            unsafe { AImageReader_delete(self.reader) };
        }
    }

    impl Reader {
        fn new(size: (u32, u32)) -> Option<Self> {
            let side = |length: u32| i32::try_from(length).unwrap_or(0);
            let format = AIMAGE_FORMATS::AIMAGE_FORMAT_RGBA_8888.0;
            let mut reader = null_mut();
            // SAFETY: a place to write to.
            let made = unsafe {
                AImageReader_new(
                    side(size.0),
                    side(size.1),
                    format.cast_signed(),
                    PICTURES,
                    &raw mut reader,
                )
            };
            let is_there = made == media_status_t::AMEDIA_OK && !reader.is_null();
            is_there.then_some(Self {
                reader,
                size,
                last: None,
            })
        }

        /// What Android draws into. It belongs to the reader.
        fn surface<'local>(&self, env: &Env<'local>) -> Option<Surface<'local>> {
            let mut window = null_mut();
            // SAFETY: the reader is there. The surface is a new reference of this thread, and
            // nobody else has it.
            unsafe {
                if AImageReader_getWindow(self.reader, &raw mut window) != media_status_t::AMEDIA_OK
                {
                    return None;
                }
                let surface = ANativeWindow_toSurface(env.get_raw().cast(), window);
                (!surface.is_null()).then(|| Surface::from_raw(env, surface.cast()))
            }
        }

        /// Whether there is a newer picture than the last one.
        fn fetch(&mut self) -> bool {
            let mut image = null_mut();
            // SAFETY: the reader is there. This skips those that nobody has fetched in time.
            let status = unsafe { AImageReader_acquireLatestImage(self.reader, &raw mut image) };
            if status != media_status_t::AMEDIA_OK || image.is_null() {
                return false;
            }
            self.last = Some(Image(image));
            true
        }

        fn show(&self, sink: &mut ShareSink) {
            let Some(image) = &self.last else { return };
            let (mut width, mut height, mut stride) = (0, 0, 0);
            let (mut data, mut length) = (null_mut(), 0);
            // SAFETY: an image that is there, and five places to write to.
            let is_there = unsafe {
                AImage_getWidth(image.0, &raw mut width) == media_status_t::AMEDIA_OK
                    && AImage_getHeight(image.0, &raw mut height) == media_status_t::AMEDIA_OK
                    && AImage_getPlaneRowStride(image.0, 0, &raw mut stride)
                        == media_status_t::AMEDIA_OK
                    && AImage_getPlaneData(image.0, 0, &raw mut data, &raw mut length)
                        == media_status_t::AMEDIA_OK
            };
            let number = |number: i32| u32::try_from(number).unwrap_or(0);
            let (width, height, stride) = (number(width), number(height), number(stride) as usize);
            let length = number(length) as usize;
            // The last row can be shorter than the others.
            let row = width as usize * 4;
            let is_whole = row > 0
                && height > 0
                && stride >= row
                && length >= stride * (height as usize - 1) + row;
            if !is_there || data.is_null() || !is_whole {
                return;
            }
            // SAFETY: as long as Android says, for as long as the image is there.
            let data = unsafe { slice::from_raw_parts(data.cast_const(), length) };
            sink(ShareEvent::Picture(Picture::Rgba {
                width,
                height,
                stride,
                data,
            }));
        }
    }

    fn failed(sink: &mut ShareSink, why: &str) {
        sink(ShareEvent::Ended(ShareError::Failed(why.into())));
    }

    /// Goes on until nobody can say anything through `orders` any more, or Android ends it. What it
    /// returns has to go after the recording has stopped.
    fn record(
        projection: &Global<MediaProjection<'static>>,
        number: jlong,
        profile: ShareProfile,
        mut sink: ShareSink,
        orders: &Receiver<()>,
    ) -> Option<Reader> {
        let most = (profile.width, profile.height);
        let size = || camera::screen_size().map(|size| fit(size, most));
        let made = size().and_then(Reader::new).and_then(|reader| {
            let display = create(projection, &reader)?;
            Some((reader, display))
        });
        let Some((mut reader, display)) = made else {
            failed(&mut sink, "Android made no screen for it");
            return None;
        };
        let pause = Duration::from_secs(1) / profile.frame_rate.max(1);
        let (mut sent, mut looked) = (Instant::now(), Instant::now());
        // Until nobody wants it any more.
        while let Err(RecvTimeoutError::Timeout) = orders.recv_timeout(pause) {
            if ENDED.load(Ordering::Acquire) >= number {
                sink(ShareEvent::Ended(ShareError::Gone));
                break;
            }
            if looked.elapsed() >= LOOK {
                looked = Instant::now();
                // Otherwise a phone that is held sideways would be a small strip in an upright
                // picture.
                if let Some(size) = size().filter(|size| *size != reader.size)
                    && let Some(new) = Reader::new(size)
                    && resize(&display, &new)
                {
                    reader = new;
                }
            }
            if reader.fetch() || sent.elapsed() >= STILL {
                sent = Instant::now();
                reader.show(&mut sink);
            }
        }
        let _ = with_env(|env| display.release(env));
        Some(reader)
    }

    fn create(
        projection: &Global<MediaProjection<'static>>,
        reader: &Reader,
    ) -> Option<Global<VirtualDisplay<'static>>> {
        let (width, height) = sides(reader.size);
        let made = with_env(|env| {
            let surface = reader.surface(env);
            let surface = surface.ok_or(Error::NullPtr("a surface for the screen"))?;
            let name = env.new_string("Aulora")?;
            let display = projection.create_virtual_display(
                env,
                &name,
                width,
                height,
                DENSITY,
                FLAG_AUTO_MIRROR,
                &surface,
                VirtualDisplayCallback::null(),
                Handler::null(),
            )?;
            if display.is_null() {
                return Err(Error::NullPtr("a display for the screen"));
            }
            env.new_global_ref(&display)
        });
        made.ok()
    }

    /// Nothing is laid out for it, because it only mirrors. Android wants a number all the same.
    const DENSITY: jint = 160;

    fn sides((width, height): (u32, u32)) -> (jint, jint) {
        let side = |length: u32| jint::try_from(length).unwrap_or(jint::MAX);
        (side(width), side(height))
    }

    /// Has the same recording go on in another size. Android asks again for another recording.
    fn resize(display: &Global<VirtualDisplay<'static>>, new: &Reader) -> bool {
        let (width, height) = sides(new.size);
        let done = with_env(|env| {
            let surface = new.surface(env);
            let surface = surface.ok_or(Error::NullPtr("a surface for the screen"))?;
            display.resize(env, width, height, DENSITY)?;
            display.set_surface(env, &surface)
        });
        done.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_as_large_as_it_may_be_however_the_phone_is_held() {
        let most = (1920, 1080);
        assert_eq!(fit((1080, 2400), most), (864, 1920));
        assert_eq!(fit((2400, 1080), most), (1920, 864));
        // Never larger than the screen, and always even.
        assert_eq!(fit((721, 1281), most), (720, 1280));
        // As it is, without any limit.
        assert_eq!(fit((1080, 2400), (0, 0)), (1080, 2400));
        assert_eq!(fit((1, 1), most), (2, 2));
    }
}
