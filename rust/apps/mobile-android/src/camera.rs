//! The phone's two cameras, for a call. Android brings each picture on a thread of its own, and
//! the engine gets a copy of it right there. The main thread has no part in it.

use aulora_media::video::{I420Frame, Rotation};

/// One plane of a picture: its bytes, how many there are from one row to the next, and how many
/// from one point to the next. Android puts the two colors beside each other or one after the
/// other, as each phone likes it.
type Plane<'a> = (&'a [u8], usize, usize);

/// Android's cameras use all of a byte, as a JPEG does. Light goes from 16 to 235 in what the
/// engine gets, and color from 16 to 240. Without this, whatever is dark would be black for the
/// others, and whatever is light would be white.
const LIGHT: [u8; 256] = narrow(219, 16);
const COLOR: [u8; 256] = narrow(224, 16);

const fn narrow(width: usize, least: usize) -> [u8; 256] {
    let mut all = [0; 256];
    let mut at = 0;
    while at < all.len() {
        all[at] = (least + (at * width + 127) / 255) as u8;
        at += 1;
    }
    all
}

/// Copies a picture out of memory that is only there for a moment. False if there is too little
/// of it, and then the frame isn't a picture any more.
fn read(frame: &mut I420Frame, (width, height): (u32, u32), planes: [Plane<'_>; 3]) -> bool {
    let (wide, high) = (width as usize, height as usize);
    let half = (wide.div_ceil(2), high.div_ceil(2));
    if wide == 0 || high == 0 {
        return false;
    }
    frame.reset(width, height);
    let [y, u, v] = planes;
    copy(&mut frame.y, (wide, high), y, &LIGHT)
        && copy(&mut frame.u, half, u, &COLOR)
        && copy(&mut frame.v, half, v, &COLOR)
}

fn copy(
    to: &mut [u8],
    (width, height): (usize, usize),
    (from, row, step): Plane<'_>,
    range: &[u8; 256],
) -> bool {
    // The last row can be shorter than the others, and end with its last point.
    let needed = (width - 1) * step + 1;
    if step == 0 || row < needed || from.len() < row * (height - 1) + needed {
        return false;
    }
    for (to, from) in to.chunks_mut(width).zip(from.chunks(row)) {
        for (to, from) in to.iter_mut().zip(from.iter().step_by(step)) {
            *to = range[usize::from(*from)];
        }
    }
    true
}

/// How a picture has to be turned to stand upright. `sensor` says how the camera lies in the
/// phone, in degrees, and `quarters` how Android has turned what is on the screen. The two cameras
/// look in opposite directions, so the same turn of the phone is the other way round for them.
fn upright(sensor: i32, quarters: u8, is_back: bool) -> Rotation {
    let turned = i32::from(quarters) * 90;
    Rotation::from_degrees(if is_back {
        sensor - turned
    } else {
        sensor + turned
    })
}

/// The size of the camera that is nearest to what the engine wants. One in the same shape comes
/// first, because others would lose their edges in it, and then one that isn't too small.
fn nearest(sizes: impl Iterator<Item = (u32, u32)>, wanted: (u32, u32)) -> Option<(u32, u32)> {
    let points = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
    let is_alike = |(width, height): (u32, u32)| {
        u64::from(width) * u64::from(wanted.1) == u64::from(height) * u64::from(wanted.0)
    };
    let sizes = sizes.filter(|size| points(*size) > 0);
    sizes.min_by_key(|size| {
        let is_small = points(*size) < points(wanted);
        let differs = points(*size).abs_diff(points(wanted));
        (!is_alike(*size), is_small, differs)
    })
}

#[cfg(all(feature = "calls", target_os = "android"))]
pub use native::{Cameras, begin, screen_size, turn};

#[cfg(all(feature = "calls", target_os = "android"))]
mod native {
    use std::{
        collections::BTreeMap,
        ffi::{CStr, CString, c_int, c_void},
        mem,
        ptr::{null_mut, without_provenance_mut},
        slice,
        sync::{
            Arc, Mutex, MutexGuard, OnceLock, PoisonError,
            atomic::{AtomicU8, AtomicUsize, Ordering},
        },
    };

    use aulora_media::{
        audio::device::{Broken, Device, DeviceError},
        camera::{CameraHost, CameraSink, OpenCamera},
        video::{I420Frame, Layer},
    };
    use aulora_screens::camera::{BACK, FRONT};
    use jni::{Env, errors::Result as Told, refs::Global, sys::jint};
    use ndk_sys::*;

    use super::{Plane, nearest, read, upright};
    use crate::{
        android::{Context, Display, DisplayManager, Point},
        net::with_env,
    };

    // `ndk-sys` declares these functions, and leaves out where they are.
    #[link(name = "camera2ndk")]
    unsafe extern "C" {}
    #[link(name = "mediandk")]
    unsafe extern "C" {}

    /// One is being copied, one waits, and the camera writes the third.
    const PICTURES: i32 = 3;

    /// The phone's own display, which knows how it is held.
    static DISPLAY: OnceLock<Global<Display<'static>>> = OnceLock::new();
    /// How Android had turned what is on it at the last picture, in quarters.
    static HELD: AtomicU8 = AtomicU8::new(0);

    /// What the callbacks of an open camera need. They get a number and look here, so one that
    /// comes too late finds nothing, and never memory that is gone.
    static EYES: Mutex<BTreeMap<usize, Arc<Eye>>> = Mutex::new(BTreeMap::new());
    static LAST: AtomicUsize = AtomicUsize::new(0);

    struct Eye {
        /// Nothing any more once the camera is being closed.
        sink: Mutex<Option<(CameraSink, I420Frame)>>,
        broken: Broken,
        sensor: i32,
        is_back: bool,
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn eye(context: *mut c_void) -> Option<Arc<Eye>> {
        lock(&EYES).get(&context.addr()).cloned()
    }

    /// Finds the display, on the main thread and before the first call. `context` is the app's, so
    /// that this keeps no activity.
    pub fn begin(env: &mut Env, context: &Context) -> Told<()> {
        const DISPLAY_SERVICE: &str = "display";
        const DEFAULT_DISPLAY: jint = 0;
        let name = env.new_string(DISPLAY_SERVICE)?;
        let service = context.get_system_service(env, &name)?;
        let manager = env.cast_local::<DisplayManager>(service)?;
        let display = manager.get_display(env, DEFAULT_DISPLAY)?;
        // Once here, because a thread of Android's own may not look for classes and methods.
        display.get_rotation(env)?;
        let _ = DISPLAY.set(env.new_global_ref(&display)?);
        Ok(())
    }

    /// Asks with each picture. From one side straight to the other, Android turns what is on the
    /// screen and tells no activity, because nothing has another size then.
    fn hold() -> u8 {
        let told = DISPLAY
            .get()
            .and_then(|display| with_env(|env| display.get_rotation(env)).ok());
        // Without an answer it is held like before.
        if let Some(quarters) = told.and_then(|quarters| u8::try_from(quarters).ok()) {
            HELD.store(quarters, Ordering::Relaxed);
        }
        turn()
    }

    /// How many points the phone's display has, as it is held now.
    pub fn screen_size() -> Option<(u32, u32)> {
        let display = DISPLAY.get()?;
        let size = with_env(|env| {
            env.with_local_frame(4, |env| {
                let size = Point::new(env)?;
                display.get_real_size(env, &size)?;
                Ok::<_, jni::errors::Error>((size.x(env)?, size.y(env)?))
            })
        });
        let (width, height) = size.ok()?;
        Some((u32::try_from(width).ok()?, u32::try_from(height).ok()?))
    }

    /// For `adb shell dumpsys activity`.
    pub fn turn() -> u8 {
        HELD.load(Ordering::Relaxed)
    }

    /// What Android gives and wants back.
    macro_rules! owned {
        ($($name:ident($kind:ty) ends with $end:ident;)*) => {$(
            struct $name(*mut $kind);
            impl Drop for $name {
                fn drop(&mut self) {
                    // SAFETY: Android made it for us, and it goes only once.
                    unsafe { $end(self.0) };
                }
            }
        )*};
    }
    owned! {
        Manager(ACameraManager) ends with ACameraManager_delete;
        Ids(ACameraIdList) ends with ACameraManager_deleteCameraIdList;
        Facts(ACameraMetadata) ends with ACameraMetadata_free;
        Opened(ACameraDevice) ends with ACameraDevice_close;
        Session(ACameraCaptureSession) ends with ACameraCaptureSession_close;
        Request(ACaptureRequest) ends with ACaptureRequest_free;
        Target(ACameraOutputTarget) ends with ACameraOutputTarget_free;
        Output(ACaptureSessionOutput) ends with ACaptureSessionOutput_free;
        Outputs(ACaptureSessionOutputContainer) ends with ACaptureSessionOutputContainer_free;
        Reader(AImageReader) ends with AImageReader_delete;
        Image(AImage) ends with AImage_delete;
    }

    fn fine(status: camera_status_t) -> Result<(), DeviceError> {
        match status {
            camera_status_t::ACAMERA_OK => Ok(()),
            camera_status_t::ACAMERA_ERROR_PERMISSION_DENIED => Err(DeviceError::Denied),
            camera_status_t::ACAMERA_ERROR_CAMERA_IN_USE
            | camera_status_t::ACAMERA_ERROR_MAX_CAMERA_IN_USE => Err(DeviceError::Busy),
            other => Err(DeviceError::Failed(format!("camera status {}", other.0))),
        }
    }

    /// Has `make` write down what it made.
    fn made<T>(make: impl FnOnce(*mut *mut T) -> camera_status_t) -> Result<*mut T, DeviceError> {
        let mut made = null_mut();
        fine(make(&raw mut made))?;
        if made.is_null() {
            return Err(DeviceError::Failed("Android made nothing".into()));
        }
        Ok(made)
    }

    fn given(status: media_status_t) -> Result<(), DeviceError> {
        if status == media_status_t::AMEDIA_OK {
            return Ok(());
        }
        let why = format!("picture status {}", status.0);
        Err(DeviceError::Failed(why))
    }

    impl Facts {
        fn entry(&self, tag: acamera_metadata_tag) -> Option<ACameraMetadata_const_entry> {
            // SAFETY: numbers and a pointer, for which nothing is a value.
            let mut entry: ACameraMetadata_const_entry = unsafe { mem::zeroed() };
            // SAFETY: both are there for the whole call.
            let status = unsafe { ACameraMetadata_getConstEntry(self.0, tag.0, &raw mut entry) };
            (status == camera_status_t::ACAMERA_OK && entry.count > 0).then_some(entry)
        }

        /// Of a tag that has 32-bit numbers.
        fn numbers(&self, tag: acamera_metadata_tag) -> &[i32] {
            let Some(entry) = self.entry(tag) else {
                return &[];
            };
            // SAFETY: the NDK's headers give these tags this type, and the numbers live as long
            // as what they are about.
            unsafe { slice::from_raw_parts(entry.data.i32_, entry.count as usize) }
        }

        fn looks_back(&self) -> Option<bool> {
            let entry = self.entry(acamera_metadata_tag::ACAMERA_LENS_FACING)?;
            // SAFETY: as above, with one byte.
            let facing = u32::from(unsafe { *entry.data.u8_ });
            if facing == acamera_metadata_enum_acamera_lens_facing::ACAMERA_LENS_FACING_BACK.0 {
                Some(true)
            } else {
                let front = acamera_metadata_enum_acamera_lens_facing::ACAMERA_LENS_FACING_FRONT;
                (facing == front.0).then_some(false)
            }
        }

        /// In the format that every camera has.
        fn sizes(&self) -> impl Iterator<Item = (u32, u32)> {
            let tag = acamera_metadata_tag::ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS;
            let all = self.numbers(tag).as_chunks::<4>().0;
            all.iter().filter_map(|&[format, width, height, input]| {
                let is_ours = u32::try_from(format) == Ok(YUV) && input == 0;
                let size = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
                is_ours.then_some(size)
            })
        }
    }

    const YUV: u32 = AIMAGE_FORMATS::AIMAGE_FORMAT_YUV_420_888.0;

    /// Android's own name for the camera on this side, with what it knows about it.
    fn find(manager: &Manager, is_back: bool) -> Result<(CString, Facts), DeviceError> {
        // SAFETY: the manager lives as long as this call.
        let ids = Ids(made(|ids| unsafe {
            ACameraManager_getCameraIdList(manager.0, ids)
        })?);
        // SAFETY: what Android has just filled in, with as many names as it says.
        let names = unsafe {
            let list = &*ids.0;
            let count = usize::try_from(list.numCameras).unwrap_or(0);
            if count == 0 || list.cameraIds.is_null() {
                &[]
            } else {
                slice::from_raw_parts(list.cameraIds, count)
            }
        };
        for name in names {
            // SAFETY: a name that lives as long as the list.
            let facts = made(|facts| unsafe {
                ACameraManager_getCameraCharacteristics(manager.0, *name, facts)
            });
            // One that was pulled out meanwhile isn't the one.
            let Ok(facts) = facts.map(Facts) else {
                continue;
            };
            if facts.looks_back() == Some(is_back) {
                // SAFETY: as above.
                let name = unsafe { CStr::from_ptr(*name) }.to_owned();
                return Ok((name, facts));
            }
        }
        Err(DeviceError::Missing)
    }

    unsafe extern "C" fn came(context: *mut c_void, reader: *mut AImageReader) {
        let mut image = null_mut();
        // SAFETY: Android's own reader. This skips those that came meanwhile, so that others
        // don't see it later and later.
        let status = unsafe { AImageReader_acquireLatestImage(reader, &raw mut image) };
        if status != media_status_t::AMEDIA_OK || image.is_null() {
            return;
        }
        let image = Image(image);
        let Some(eye) = eye(context) else { return };
        let held = hold();
        let mut sink = lock(&eye.sink);
        let Some((sink, frame)) = &mut *sink else {
            return;
        };
        let (mut width, mut height) = (0, 0);
        // SAFETY: an image that is ours until the end, and two numbers.
        unsafe {
            AImage_getWidth(image.0, &raw mut width);
            AImage_getHeight(image.0, &raw mut height);
        }
        let size = (
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
        );
        if read(frame, size, [0, 1, 2].map(|at| plane(&image, at))) {
            frame.rotation = upright(eye.sensor, held, eye.is_back);
            sink(frame);
        }
    }

    /// Empty if Android doesn't give it.
    fn plane(image: &Image, at: c_int) -> Plane<'_> {
        let (mut data, mut length, mut row, mut step) = (null_mut(), 0, 0, 0);
        // SAFETY: an image that is there, and four places to write to.
        let is_there = unsafe {
            AImage_getPlaneData(image.0, at, &raw mut data, &raw mut length)
                == media_status_t::AMEDIA_OK
                && AImage_getPlaneRowStride(image.0, at, &raw mut row) == media_status_t::AMEDIA_OK
                && AImage_getPlanePixelStride(image.0, at, &raw mut step)
                    == media_status_t::AMEDIA_OK
        };
        let number = |number: i32| usize::try_from(number).unwrap_or(0);
        if !is_there || data.is_null() {
            return (&[], 0, 0);
        }
        // SAFETY: as long as Android says, for as long as the image is there.
        let bytes = unsafe { slice::from_raw_parts(data.cast_const(), number(length)) };
        (bytes, number(row), number(step))
    }

    /// Another app has taken the camera, or somebody has switched all cameras off.
    unsafe extern "C" fn lost(context: *mut c_void, _: *mut ACameraDevice) {
        if let Some(eye) = eye(context) {
            eye.broken.set();
        }
    }

    unsafe extern "C" fn failed(context: *mut c_void, _: *mut ACameraDevice, _: c_int) {
        if let Some(eye) = eye(context) {
            eye.broken.set();
        }
    }

    unsafe extern "C" fn nothing(_: *mut c_void, _: *mut ACameraCaptureSession) {}

    /// A camera that is on. It is off once this is gone.
    struct Running {
        // From here on in the order in which they have to go: the session before the camera, and
        // the camera before what it writes to.
        _session: Session,
        _request: Request,
        _target: Target,
        _outputs: Outputs,
        _output: Output,
        _device: Opened,
        _reader: Reader,
        _manager: Manager,
        // Last, because the callbacks look there until then.
        number: Number,
    }

    // SAFETY: the NDK's cameras belong to no thread, and only the engine has this one, from one
    // thread at a time.
    unsafe impl Send for Running {}

    impl Drop for Running {
        fn drop(&mut self) {
            // Before anything else, and it waits for a picture that is on its way. After that
            // nobody sees anything, however long Android takes to close the camera.
            let eye = lock(&EYES).get(&self.number.0).cloned();
            if let Some(eye) = eye {
                lock(&eye.sink).take();
            }
        }
    }

    /// Its place in [`EYES`].
    struct Number(usize);

    impl Drop for Number {
        fn drop(&mut self) {
            lock(&EYES).remove(&self.0);
        }
    }

    pub struct Cameras;

    impl CameraHost for Cameras {
        fn devices(&self) -> Vec<Device> {
            let device = |id: &str, name: &str| Device {
                id: id.into(),
                name: name.into(),
            };
            vec![device(FRONT, "Front camera"), device(BACK, "Back camera")]
        }

        fn open(
            &self,
            id: Option<&str>,
            size: Layer,
            sink: CameraSink,
        ) -> Result<OpenCamera, DeviceError> {
            let is_back = id == Some(BACK);
            // SAFETY: it needs nothing.
            let manager = Manager(unsafe { ACameraManager_create() });
            if manager.0.is_null() {
                mem::forget(manager);
                return Err(DeviceError::Missing);
            }
            let (name, facts) = find(&manager, is_back)?;
            let wanted = (size.width, size.height);
            let (width, height) = nearest(facts.sizes(), wanted).ok_or(DeviceError::Missing)?;
            let sensor = facts.numbers(acamera_metadata_tag::ACAMERA_SENSOR_ORIENTATION);
            let broken = Broken::default();
            let eye = Eye {
                sink: Mutex::new(Some((sink, I420Frame::default()))),
                broken: broken.clone(),
                sensor: sensor.first().copied().unwrap_or(0),
                is_back,
            };
            let number = Number(LAST.fetch_add(1, Ordering::Relaxed) + 1);
            lock(&EYES).insert(number.0, Arc::new(eye));
            let context: *mut c_void = without_provenance_mut(number.0);

            let side = |length: u32| i32::try_from(length).unwrap_or(0);
            let mut reader = null_mut();
            let mut window = null_mut();
            let mut listener = AImageReader_ImageListener {
                context,
                onImageAvailable: Some(came),
            };
            // SAFETY: places to write to, and a listener that Android copies. The window belongs
            // to the reader.
            let reader = unsafe {
                let made = AImageReader_new(
                    side(width),
                    side(height),
                    YUV.cast_signed(),
                    PICTURES,
                    &raw mut reader,
                );
                given(made)?;
                let reader = Reader(reader);
                given(AImageReader_setImageListener(reader.0, &raw mut listener))?;
                given(AImageReader_getWindow(reader.0, &raw mut window))?;
                reader
            };
            let mut heard = ACameraDevice_StateCallbacks {
                context,
                onDisconnected: Some(lost),
                onError: Some(failed),
            };
            // SAFETY: a name with its end, and callbacks that Android copies.
            let device = Opened(made(|device| unsafe {
                ACameraManager_openCamera(manager.0, name.as_ptr(), &raw mut heard, device)
            })?);
            // SAFETY: all of these get what was made right before, and keep it no longer than
            // `Running` does.
            unsafe {
                let output = Output(made(|output| ACaptureSessionOutput_create(window, output))?);
                let outputs = Outputs(made(|all| ACaptureSessionOutputContainer_create(all))?);
                fine(ACaptureSessionOutputContainer_add(outputs.0, output.0))?;
                let target = Target(made(|target| ACameraOutputTarget_create(window, target))?);
                let kind = ACameraDevice_request_template::TEMPLATE_RECORD;
                let request = Request(made(|request| {
                    ACameraDevice_createCaptureRequest(device.0, kind, request)
                })?);
                fine(ACaptureRequest_addTarget(request.0, target.0))?;
                let states = ACameraCaptureSession_stateCallbacks {
                    context,
                    onClosed: Some(nothing),
                    onReady: Some(nothing),
                    onActive: Some(nothing),
                };
                let session = Session(made(|session| {
                    ACameraDevice_createCaptureSession(
                        device.0,
                        outputs.0,
                        &raw const states,
                        session,
                    )
                })?);
                let mut each = request.0;
                fine(ACameraCaptureSession_setRepeatingRequest(
                    session.0,
                    null_mut(),
                    1,
                    &raw mut each,
                    null_mut(),
                ))?;
                let running = Running {
                    _session: session,
                    _request: request,
                    _target: target,
                    _outputs: outputs,
                    _output: output,
                    _device: device,
                    _reader: reader,
                    _manager: manager,
                    number,
                };
                Ok(OpenCamera {
                    broken,
                    keep: Box::new(running),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_copied_however_a_phone_puts_its_colors() {
        // Three wide and three high, with a byte of nothing after each row but the last.
        let luma = [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9];
        let holds = |frame: &I420Frame| {
            let light = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(|at: usize| LIGHT[at]);
            assert_eq!(frame.y, light);
            assert_eq!(frame.u, [10, 11, 12, 13].map(|at: usize| COLOR[at]));
            assert_eq!(frame.v, [20, 21, 22, 23].map(|at: usize| COLOR[at]));
        };
        let mut frame = I420Frame::default();
        // One color after the other.
        let (us, vs) = ([10, 11, 12, 13], [20, 21, 22, 23]);
        let planes = [(&luma[..], 4, 1), (&us[..], 2, 1), (&vs[..], 2, 1)];
        assert!(read(&mut frame, (3, 3), planes));
        holds(&frame);
        // In turns. Android gives the second one from its first point on, so it is shorter.
        let both = [10, 20, 11, 21, 12, 22, 13, 23];
        let planes = [(&luma[..], 4, 1), (&both[..7], 4, 2), (&both[1..], 4, 2)];
        assert!(read(&mut frame, (3, 3), planes));
        holds(&frame);
    }

    #[test]
    fn the_ends_of_light_and_color_stay_apart() {
        assert_eq!(
            [0, 1, 128, 254, 255].map(|at: usize| LIGHT[at]),
            [16, 17, 126, 234, 235]
        );
        // Without any color in it, a picture stays gray.
        assert_eq!([0, 128, 255].map(|at: usize| COLOR[at]), [16, 128, 240]);
    }

    #[test]
    fn half_a_picture_is_none() {
        let (luma, color) = ([0; 9], [0; 4]);
        let read = |size, luma: Plane<'_>, color: Plane<'_>| {
            read(&mut I420Frame::default(), size, [luma, color, color])
        };
        let whole = (&color[..], 2, 1);
        assert!(read((3, 3), (&luma, 3, 1), whole));
        assert!(!read((3, 3), (&luma[..8], 3, 1), whole));
        assert!(!read((3, 3), (&luma, 2, 1), whole));
        assert!(!read((3, 3), (&luma, 3, 1), (&color[..3], 2, 1)));
        // What a plane is that Android doesn't give.
        assert!(!read((3, 3), (&luma, 3, 1), (&[], 0, 0)));
        assert!(!read((0, 3), (&luma, 3, 1), whole));
    }

    #[test]
    fn a_picture_stands_upright_however_the_phone_is_held() {
        use Rotation::{Half, None, Quarter, ThreeQuarters};
        // As most phones have their cameras.
        let all = |sensor, is_back| [0, 1, 2, 3].map(|turned| upright(sensor, turned, is_back));
        assert_eq!(all(90, true), [Quarter, None, ThreeQuarters, Half]);
        assert_eq!(all(270, false), [ThreeQuarters, None, Quarter, Half]);
    }

    #[test]
    fn the_nearest_size_has_the_same_shape_if_there_is_one() {
        let sizes = [
            (1920, 1080),
            (1280, 960),
            (1280, 720),
            (640, 480),
            (640, 360),
        ];
        let nearest = |wanted| nearest(sizes.into_iter(), wanted);
        assert_eq!(nearest((1280, 720)), Some((1280, 720)));
        assert_eq!(nearest((960, 540)), Some((1280, 720)));
        // All of them are smaller.
        assert_eq!(nearest((3840, 2160)), Some((1920, 1080)));
        // Nothing like it.
        assert_eq!(nearest((1000, 1000)), Some((1280, 960)));
        assert_eq!(super::nearest([(0, 0)].into_iter(), (1, 1)), None);
    }
}
