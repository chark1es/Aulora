//! The pictures of others in a call, on their way from the engine to the screen.
//!
//! Writing to a window can wait for whoever shows it. So the engine's thread never does that,
//! and neither does the main thread: the engine only puts the newest picture into a [`Place`],
//! the main thread only says which window there is, and a thread of the place's own draws.
//! Nobody waits for that one, however long it takes. On the desktop the engine and the main
//! thread once waited for each other for good.

use std::{
    mem,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

use aulora_media::video::{Planes, Rotation};

/// A picture the right way up, in three planes without gaps. Both sides are even, which leaves
/// out one row or column at most.
#[derive(Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Frame {
    /// False if there isn't a whole picture.
    fn fill(&mut self, planes: &Planes<'_>) -> bool {
        let (width, height) = (planes.width as usize & !1, planes.height as usize & !1);
        if width == 0 || height == 0 {
            return false;
        }
        let half = (width / 2, height / 2);
        let [y, u, v] = planes.strides;
        let how = (planes.rotation, planes.mirror);
        (self.width, self.height) = if planes.rotation.is_sideways() {
            (height, width)
        } else {
            (width, height)
        };
        turn(planes.y, y, (width, height), how, &mut self.y)
            && turn(planes.u, u, half, how, &mut self.u)
            && turn(planes.v, v, half, how, &mut self.v)
    }

    /// Writes it in red, green, blue and a byte that nobody reads, where a row takes `stride`
    /// pixels. False, and nothing is written, if there isn't room for it.
    ///
    /// Android would take the planes as they are, but doesn't say where in a window they belong:
    /// some phones, and the emulator, name no length of a row for those.
    #[cfg(any(target_os = "android", test))]
    pub fn write_rgbx(&self, out: &mut [u8], stride: usize) -> bool {
        let (width, half) = (self.width, self.width / 2);
        if width == 0 || stride < width || out.len() < stride * self.height * PIXEL {
            return false;
        }
        let rows = out.chunks_exact_mut(stride * PIXEL).take(self.height);
        for (row, line) in rows.enumerate() {
            let y = self.y[row * width..][..width].as_chunks::<2>().0;
            let u = &self.u[row / 2 * half..][..half];
            let v = &self.v[row / 2 * half..][..half];
            // Two pixels beside each other have the same color, in their own light.
            let pairs = line[..width * PIXEL].as_chunks_mut::<{ 2 * PIXEL }>().0;
            for (((pair, y), u), v) in pairs.iter_mut().zip(y).zip(u).zip(v) {
                let (u, v) = (i32::from(*u) - 128, i32::from(*v) - 128);
                for (pixel, y) in pair.as_chunks_mut::<PIXEL>().0.iter_mut().zip(y) {
                    *pixel = rgbx(*y, u, v);
                }
            }
        }
        true
    }
}

/// The bytes of a pixel on a window.
#[cfg(any(target_os = "android", test))]
const PIXEL: usize = 4;

/// From BT.601 in the studio range, which the planes have.
#[cfg(any(target_os = "android", test))]
fn rgbx(y: u8, u: i32, v: i32) -> [u8; PIXEL] {
    let light = 298 * (i32::from(y) - 16) + 128;
    let color = |sum: i32| (sum >> 8).clamp(0, 255) as u8;
    [
        color(light + 409 * v),
        color(light - 100 * u - 208 * v),
        color(light + 516 * u),
        255,
    ]
}

/// Copies one plane the right way up. It is turned clockwise first, and then left and right
/// change places for a mirror.
fn turn(
    from: &[u8],
    stride: usize,
    (width, height): (usize, usize),
    (rotation, is_mirror): (Rotation, bool),
    to: &mut Vec<u8>,
) -> bool {
    if stride < width || from.len() < stride * (height - 1) + width {
        return false;
    }
    to.resize(width * height, 0);
    if rotation == Rotation::None && !is_mirror {
        for (to, from) in to.chunks_exact_mut(width).zip(from.chunks(stride)) {
            to.copy_from_slice(&from[..width]);
        }
        return true;
    }
    let (last_row, last) = (stride * (height - 1), width - 1);
    let down = stride.cast_signed();
    // Where the first pixel comes from, and how far from there the next one to the right and the
    // one below it are.
    let (first, right, below) = match rotation {
        Rotation::None => (0, 1, down),
        Rotation::Quarter => (last_row, -down, 1),
        Rotation::Half => (last_row + last, -1, -down),
        Rotation::ThreeQuarters => (last, down, -1),
    };
    let across = if rotation.is_sideways() {
        height
    } else {
        width
    };
    let first = first.cast_signed();
    let (first, right) = if is_mirror {
        (first + right * (across - 1).cast_signed(), -right)
    } else {
        (first, right)
    };
    for (row, to) in to.chunks_exact_mut(across).enumerate() {
        let start = first + below * row.cast_signed();
        for (at, pixel) in to.iter_mut().enumerate() {
            *pixel = from[(start + right * at.cast_signed()).cast_unsigned()];
        }
    }
    true
}

/// What a picture is drawn on.
pub trait Paper: Send + Sync + 'static {
    /// May take as long as it wants. A paper that is gone draws nothing.
    fn draw(&self, frame: &Frame);
}

struct Inside<P> {
    /// Hasn't been drawn yet. A newer one takes its place.
    newest: Option<Frame>,
    /// Memory for the next one.
    spare: Option<Frame>,
    /// With the number of the view that brought it.
    paper: Option<(i32, Arc<P>)>,
    /// Nothing has been drawn on it yet.
    is_empty: bool,
    is_over: bool,
}

struct Shared<P> {
    /// Only for as long as it takes to put something there or to take it.
    inside: Mutex<Inside<P>>,
    news: Condvar,
}

impl<P> Shared<P> {
    fn lock(&self) -> MutexGuard<'_, Inside<P>> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where the pictures of one tile go. It outlives the views, because Android makes new ones when
/// someone turns the phone. With it goes its thread.
pub struct Place<P: Paper> {
    shared: Arc<Shared<P>>,
}

impl<P: Paper> Place<P> {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            inside: Mutex::new(Inside {
                newest: None,
                spare: None,
                paper: None,
                is_empty: false,
                is_over: false,
            }),
            news: Condvar::new(),
        });
        let own = Arc::clone(&shared);
        let paint = move || paint(&own);
        // Without another thread there is no picture. The call goes on.
        let _ = thread::Builder::new()
            .name("call picture".into())
            .spawn(paint);
        Self { shared }
    }

    /// Takes the pictures, on whatever thread they come.
    pub fn sink(&self) -> impl FnMut(&Planes<'_>) + Send + use<P> {
        let shared = Arc::clone(&self.shared);
        move |planes| {
            let spare = shared.lock().spare.take();
            let mut frame = spare.unwrap_or_default();
            let is_whole = frame.fill(planes);
            let mut inside = shared.lock();
            inside.spare = if is_whole {
                inside.newest.replace(frame)
            } else {
                Some(frame)
            };
            drop(inside);
            shared.news.notify_all();
        }
    }

    /// The view with this number has a paper now. The last picture is drawn on it at once,
    /// because the next one of a shared screen can take long.
    pub fn give(&self, view: i32, paper: P) {
        let mut inside = self.shared.lock();
        let old = inside.paper.replace((view, Arc::new(paper)));
        inside.is_empty = true;
        drop(inside);
        drop(old);
        self.shared.news.notify_all();
    }

    /// The view with this number has none any more. Whatever is being drawn on it goes on.
    pub fn take_away(&self, view: i32) {
        let mut inside = self.shared.lock();
        // A new view can have one before the old view loses its own.
        let old = inside.paper.take_if(|(own, _)| *own == view);
        drop(inside);
        drop(old);
    }
}

impl<P: Paper> Drop for Place<P> {
    fn drop(&mut self) {
        self.shared.lock().is_over = true;
        self.shared.news.notify_all();
    }
}

fn paint<P: Paper>(shared: &Shared<P>) {
    let mut last: Option<Frame> = None;
    loop {
        let mut inside = shared.lock();
        let paper = loop {
            if inside.is_over {
                return;
            }
            let has_news = inside.newest.is_some() || mem::take(&mut inside.is_empty);
            if let Some((_, paper)) = &inside.paper
                && has_news
            {
                break Arc::clone(paper);
            }
            let waited = shared.news.wait(inside);
            inside = waited.unwrap_or_else(PoisonError::into_inner);
        };
        inside.is_empty = false;
        if let Some(newest) = inside.newest.take() {
            inside.spare = last.replace(newest).or(inside.spare.take());
        }
        drop(inside);
        if let Some(frame) = &last {
            paper.draw(frame);
        }
    }
}

#[cfg(target_os = "android")]
pub use window::Window;

/// Android's own part of a window, which any thread may write to.
#[cfg(target_os = "android")]
mod window {
    use std::{
        ffi::{c_int, c_void},
        ptr::{NonNull, null_mut},
        slice,
    };

    use jni::{Env, refs::Reference as _, sys::jobject};

    use super::{Frame, PIXEL, Paper};
    use crate::android::Surface;

    /// `WINDOW_FORMAT_RGBX_8888`, one of the few that Android promises for a window like this.
    const RGBX: i32 = 2;

    #[repr(C)]
    struct Buffer {
        width: i32,
        height: i32,
        stride: i32,
        format: i32,
        bits: *mut c_void,
        _reserved: [u32; 6],
    }

    // From `android/native_window.h` and `native_window_jni.h`.
    #[link(name = "android")]
    unsafe extern "C" {
        fn ANativeWindow_fromSurface(env: *mut jni::sys::JNIEnv, surface: jobject) -> *mut c_void;
        fn ANativeWindow_release(window: *mut c_void);
        fn ANativeWindow_setBuffersGeometry(
            window: *mut c_void,
            width: i32,
            height: i32,
            format: i32,
        ) -> i32;
        fn ANativeWindow_lock(
            window: *mut c_void,
            buffer: *mut Buffer,
            dirty: *mut c_void,
        ) -> c_int;
        fn ANativeWindow_unlockAndPost(window: *mut c_void) -> c_int;
    }

    pub struct Window(NonNull<c_void>);

    // SAFETY: Android counts who holds it, and its functions may be called from any thread. Only
    // the thread of its place draws.
    unsafe impl Send for Window {}
    // SAFETY: as above.
    unsafe impl Sync for Window {}

    impl Window {
        /// Nothing if the surface is gone already.
        pub fn of(env: &Env, surface: &Surface) -> Option<Self> {
            if surface.is_null() {
                return None;
            }
            // SAFETY: a surface that lives as long as this call. What comes back is ours.
            let window = unsafe { ANativeWindow_fromSurface(env.get_raw(), surface.as_raw()) };
            NonNull::new(window).map(Self)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: the end of what `of` took.
            unsafe { ANativeWindow_release(self.0.as_ptr()) };
        }
    }

    impl Paper for Window {
        fn draw(&self, frame: &Frame) {
            let window = self.0.as_ptr();
            let side = |length: usize| i32::try_from(length).unwrap_or(0);
            let (width, height) = (side(frame.width), side(frame.height));
            let mut buffer = Buffer {
                width: 0,
                height: 0,
                stride: 0,
                format: 0,
                bits: null_mut(),
                _reserved: [0; 6],
            };
            // SAFETY: the window is ours. If its view is gone, both of them say so. Android
            // stretches what has another size than the view.
            let is_locked = unsafe {
                ANativeWindow_setBuffersGeometry(window, width, height, RGBX) == 0
                    && ANativeWindow_lock(window, &raw mut buffer, null_mut()) == 0
            };
            if !is_locked {
                return;
            }
            // Of the window that was, for a moment after its size has changed.
            let is_right = (buffer.width, buffer.height) == (width, height)
                && buffer.format == RGBX
                && !buffer.bits.is_null();
            if is_right && let Ok(stride) = usize::try_from(buffer.stride) {
                let size = stride * frame.height * PIXEL;
                // SAFETY: a picture in this format has rows of `stride` pixels without anything
                // between them, and nobody else has it until the end of the lock.
                let out = unsafe { slice::from_raw_parts_mut(buffer.bits.cast::<u8>(), size) };
                frame.write_rgbx(out, stride);
            }
            // SAFETY: the end of the lock above.
            unsafe { ANativeWindow_unlockAndPost(window) };
        }
    }
}

/// So that everything else compiles, and is tested, without Android.
#[cfg(not(target_os = "android"))]
pub struct Window;

#[cfg(not(target_os = "android"))]
impl Window {
    pub fn of(_: &jni::Env, _: &crate::android::Surface) -> Option<Self> {
        None
    }
}

#[cfg(not(target_os = "android"))]
impl Paper for Window {
    fn draw(&self, _: &Frame) {}
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
        time::Duration,
    };

    use super::*;

    /// Longer than anything here takes. A test that waits for good fails with it.
    const LIMIT: Duration = Duration::from_secs(20);

    fn planes<'a>(y: &'a [u8], u: &'a [u8], v: &'a [u8], rotation: Rotation) -> Planes<'a> {
        Planes {
            width: 4,
            height: 2,
            y,
            u,
            v,
            // The first plane has a gap after each row.
            strides: [5, 2, 2],
            rotation,
            mirror: false,
        }
    }

    const Y: [u8; 10] = [1, 2, 3, 4, 0, 5, 6, 7, 8, 0];

    fn filled(rotation: Rotation, mirror: bool) -> Frame {
        let mut frame = Frame::default();
        let planes = Planes {
            mirror,
            ..planes(&Y, &[10, 11], &[20, 21], rotation)
        };
        assert!(frame.fill(&planes));
        frame
    }

    #[test]
    fn a_picture_stands_upright() {
        let shape = |frame: &Frame| (frame.width, frame.height, frame.y.clone());
        let turned = |rotation| shape(&filled(rotation, false));
        assert_eq!(turned(Rotation::None), (4, 2, vec![1, 2, 3, 4, 5, 6, 7, 8]));
        // Clockwise, so what was on the left is above now.
        let quarter = vec![5, 1, 6, 2, 7, 3, 8, 4];
        assert_eq!(turned(Rotation::Quarter), (2, 4, quarter));
        assert_eq!(turned(Rotation::Half), (4, 2, vec![8, 7, 6, 5, 4, 3, 2, 1]));
        let three = vec![4, 8, 3, 7, 2, 6, 1, 5];
        assert_eq!(turned(Rotation::ThreeQuarters), (2, 4, three));
        let mirrored = |rotation| shape(&filled(rotation, true)).2;
        assert_eq!(mirrored(Rotation::None), [4, 3, 2, 1, 8, 7, 6, 5]);
        assert_eq!(mirrored(Rotation::Quarter), [1, 5, 2, 6, 3, 7, 4, 8]);
    }

    #[test]
    fn half_a_picture_is_none() {
        let mut frame = Frame::default();
        let short = planes(&Y[..8], &[10, 11], &[20, 21], Rotation::None);
        assert!(!frame.fill(&short));
        let nothing = Planes { width: 1, ..short };
        assert!(!frame.fill(&nothing));
    }

    /// Green on the left and blue on the right, in light and color. A window that got nothing is
    /// a darker green on some phones, and black on others.
    #[test]
    fn a_window_gets_the_colors_of_the_picture() {
        let light = [117, 117, 41, 41, 0, 117, 117, 41, 41, 0];
        let mut frame = Frame::default();
        assert!(frame.fill(&planes(&light, &[70, 240], &[55, 110], Rotation::None)));
        let stride = 6;
        let mut out = vec![0xee; stride * 2 * PIXEL];
        assert!(frame.write_rgbx(&mut out, stride));
        let (green, blue) = ([1, 200, 1, 255], [0, 0, 255, 255]);
        let nothing = [0xee; PIXEL];
        let row = [green, green, blue, blue, nothing, nothing];
        assert_eq!(out.as_chunks::<PIXEL>().0, [row, row].concat());
        // There is no room, or Android doesn't say how long a row is.
        assert!(!frame.write_rgbx(&mut out[1..], stride));
        assert!(!frame.write_rgbx(&mut out, 3));
        assert!(!frame.write_rgbx(&mut out, 0));
    }

    /// Says what is drawn, and then waits like a window that nobody shows.
    struct Slow {
        drawn: Sender<u8>,
        go: Mutex<Receiver<()>>,
    }

    impl Paper for Slow {
        fn draw(&self, frame: &Frame) {
            let _ = self.drawn.send(frame.y[0]);
            // Without anyone to say so, it goes on.
            let _ = self.go.lock().unwrap().recv();
        }
    }

    fn slow() -> (Slow, Receiver<u8>, Sender<()>) {
        let (drawn, seen) = channel();
        let (go, waits) = channel();
        let waits = Mutex::new(waits);
        (Slow { drawn, go: waits }, seen, go)
    }

    fn picture(sink: &mut impl FnMut(&Planes<'_>), light: u8) {
        sink(&planes(&[light; 10], &[0; 2], &[0; 2], Rotation::None));
    }

    /// Fails instead of waiting for good.
    fn within_limit(work: impl FnOnce() + Send + 'static) {
        let (ended, over) = channel();
        let worker = thread::spawn(move || {
            work();
            let _ = ended.send(());
        });
        match over.recv_timeout(LIMIT) {
            Ok(()) => worker.join().unwrap(),
            Err(RecvTimeoutError::Disconnected) => worker.join().unwrap(),
            Err(RecvTimeoutError::Timeout) => panic!("somebody waits for a window"),
        }
    }

    /// The bad order: the window takes nothing while more pictures come and the main thread takes
    /// it away. If either waited for it, this would never end.
    #[test]
    fn nobody_waits_for_a_window_that_takes_nothing() {
        within_limit(|| {
            let place = Place::new();
            let mut sink = place.sink();
            let (paper, seen, go) = slow();
            place.give(1, paper);
            picture(&mut sink, 1);
            assert_eq!(seen.recv_timeout(LIMIT), Ok(1));
            // It is being drawn now, and stays there.
            for light in 2..100 {
                picture(&mut sink, light);
            }
            place.take_away(1);
            let (next, seen_next, go_next) = slow();
            place.give(2, next);
            assert!(seen_next.try_recv().is_err());
            // Only the newest one is drawn afterwards.
            drop(go);
            assert_eq!(seen_next.recv_timeout(LIMIT), Ok(99));
            drop(go_next);
            assert!(seen.try_recv().is_err());
            // And whoever closes the call doesn't wait either.
            drop(place);
        });
    }

    /// Someone turns the phone while a shared screen stands still.
    #[test]
    fn a_new_window_gets_the_last_picture_at_once() {
        within_limit(|| {
            let place = Place::new();
            let (paper, seen, go) = slow();
            drop(go);
            // It can come before there is a window.
            picture(&mut place.sink(), 7);
            place.give(1, paper);
            assert_eq!(seen.recv_timeout(LIMIT), Ok(7));
            let (next, seen, go) = slow();
            drop(go);
            place.give(2, next);
            // The old view goes after the new one has come.
            place.take_away(1);
            assert_eq!(seen.recv_timeout(LIMIT), Ok(7));
            picture(&mut place.sink(), 8);
            assert_eq!(seen.recv_timeout(LIMIT), Ok(8));
        });
    }

    #[test]
    fn its_thread_ends_with_the_place() {
        let place = Place::<Window>::new();
        let shared = Arc::downgrade(&place.shared);
        drop(place);
        within_limit(move || {
            while shared.strong_count() > 0 {
                thread::yield_now();
            }
        });
    }
}
