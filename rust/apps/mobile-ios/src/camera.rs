//! The phone's two cameras, for a call. iOS brings each picture on a queue of its own, and the
//! engine gets a copy of it right there. The main thread only says how the phone is held.
use std::cell::{Cell, RefCell};
use std::ptr::{NonNull, from_ref};
use std::slice;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};

use aulora_media::audio::device::{Broken, Device, DeviceError};
use aulora_media::camera::{CameraHost, CameraSink, OpenCamera};
use aulora_media::video::{I420Frame, Layer};
use aulora_screens::camera::{BACK, FRONT, read_nv12, upright};
use aulora_ui_uikit::turn;
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureOutput,
    AVCaptureSession, AVCaptureSessionPreset, AVCaptureSessionPreset640x480,
    AVCaptureSessionPreset1280x720, AVCaptureSessionPreset1920x1080,
    AVCaptureSessionRuntimeErrorNotification, AVCaptureSessionWasInterruptedNotification,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{
    NSDictionary, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSString,
};
use objc2_ui_kit::{UIDevice, UIDeviceOrientation, UIDeviceOrientationDidChangeNotification};

/// How many quarters the phone is turned to the left, from standing upright. The main thread
/// writes it, and each picture takes it along.
static HELD: AtomicU8 = AtomicU8::new(0);

struct FrameIvars {
    is_back: bool,
    /// Only iOS's queue for the pictures uses it. The lock is never waited for.
    sink: Mutex<(CameraSink, I420Frame)>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[name = "AuloraFrames"]
    #[ivars = FrameIvars]
    struct Frames;

    unsafe impl NSObjectProtocol for Frames {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Frames {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn captured(&self, _: &AVCaptureOutput, sample: &CMSampleBuffer, _: &AVCaptureConnection) {
            // SAFETY: a valid sample for the whole call.
            let image = unsafe { sample.image_buffer() };
            if let Some(image) = image {
                self.pass_on(&image);
            }
        }
    }
);

impl Frames {
    fn new(is_back: bool, sink: CameraSink) -> Retained<Self> {
        let this = Self::alloc().set_ivars(FrameIvars {
            is_back,
            sink: Mutex::new((sink, I420Frame::default())),
        });
        // SAFETY: NSObject's plain initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn pass_on(&self, image: &CVPixelBuffer) {
        let own = self.ivars();
        let mut both = own.sink.lock().unwrap_or_else(PoisonError::into_inner);
        let (sink, frame) = &mut *both;
        let flags = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: a valid buffer, and the lock has its end below.
        if unsafe { CVPixelBufferLockBaseAddress(image, flags) } != 0 {
            return;
        }
        let size = (
            CVPixelBufferGetWidth(image) as u32,
            CVPixelBufferGetHeight(image) as u32,
        );
        let plane = |at: usize| {
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, at);
            let start = CVPixelBufferGetBaseAddressOfPlane(image, at).cast::<u8>();
            let long = stride * CVPixelBufferGetHeightOfPlane(image, at);
            // SAFETY: the buffer is locked until the planes are copied, and as long as iOS says.
            let bytes = (!start.is_null())
                .then(|| unsafe { slice::from_raw_parts(start.cast_const(), long) });
            (bytes.unwrap_or_default(), stride)
        };
        let is_read = read_nv12(frame, size, plane(0), plane(1));
        // SAFETY: the end of the lock above.
        unsafe { CVPixelBufferUnlockBaseAddress(image, flags) };
        if is_read {
            frame.rotation = upright(HELD.load(Ordering::Relaxed), own.is_back);
            sink(frame);
        }
    }
}

type Observer = Retained<ProtocolObject<dyn NSObjectProtocol>>;

/// A camera that is on. It is off once this is gone.
struct Running {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    observers: Vec<Observer>,
    /// iOS holds both weakly, or not at all.
    _frames: Retained<Frames>,
    _queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: Apple wants a session to be used away from the main thread, from one thread at a time,
// and only the engine has it. The notification center takes its observers from any thread.
unsafe impl Send for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for observer in &self.observers {
            let observer: &ProtocolObject<dyn NSObjectProtocol> = observer;
            let observer: &AnyObject = observer.as_ref();
            // SAFETY: an observer that the center gave us.
            unsafe { center.removeObserver(observer) };
        }
        // SAFETY: the session's and the output's own methods. The light beside the camera is off
        // when the first one returns.
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
    }
}

/// Says once that no more pictures come, such as when another app has taken the camera.
fn watch(name: &NSNotificationName, session: &AVCaptureSession, broken: &Broken) -> Observer {
    let broken = broken.clone();
    let heard = RcBlock::new(move |_: NonNull<NSNotification>| broken.set());
    // SAFETY: a block that may run on any thread, and this session only.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            Some(session),
            None,
            &heard,
        )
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
        if known() != Some(true) {
            return Err(DeviceError::Denied);
        }
        let is_back = id == Some(BACK);
        let position = if is_back {
            AVCaptureDevicePosition::Back
        } else {
            AVCaptureDevicePosition::Front
        };
        let frames = Frames::new(is_back, sink);
        let queue = DispatchQueue::new("dev.spwnd.aulora.camera", None);
        let broken = Broken::default();
        // SAFETY: constants on every iOS, and AVFoundation's own methods, in the order that
        // Apple describes. Nothing else has this session.
        unsafe {
            let device = AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
                AVCaptureDeviceTypeBuiltInWideAngleCamera,
                AVMediaTypeVideo,
                position,
            );
            let device = device.ok_or(DeviceError::Missing)?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device);
            let input = input.map_err(|_| DeviceError::Busy)?;
            let output = AVCaptureVideoDataOutput::new();
            let key: &NSString = &*from_ref(kCVPixelBufferPixelFormatTypeKey).cast();
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            let format: &AnyObject = &format;
            let wishes = NSDictionary::from_slices(&[key], &[format]);
            output.setVideoSettings(Some(&wishes));
            // A slow phone leaves some out. Otherwise others would see it later and later.
            output.setAlwaysDiscardsLateVideoFrames(true);
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*frames)),
                Some(&queue),
            );

            let session = AVCaptureSession::new();
            session.beginConfiguration();
            // The call has set the sound up, and no camera may change that.
            session.setAutomaticallyConfiguresApplicationAudioSession(false);
            let can = session.canAddInput(&input) && session.canAddOutput(&output);
            if can {
                session.addInput(&input);
                session.addOutput(&output);
                let preset = preset(size);
                if session.canSetSessionPreset(preset) {
                    session.setSessionPreset(preset);
                }
            }
            session.commitConfiguration();
            if !can {
                let why = "the camera refused what it was asked for";
                return Err(DeviceError::Failed(why.into()));
            }
            let ends = [
                AVCaptureSessionRuntimeErrorNotification,
                AVCaptureSessionWasInterruptedNotification,
            ];
            let observers = ends.map(|name| watch(name, &session, &broken)).into();
            session.startRunning();
            // From here on, whatever goes wrong turns it off again.
            let running = Running {
                session,
                output,
                observers,
                _frames: frames,
                _queue: queue,
            };
            if !running.session.isRunning() {
                return Err(DeviceError::Busy);
            }
            Ok(OpenCamera {
                broken,
                keep: Box::new(running),
            })
        }
    }
}

/// The nearest size that both cameras of every iPhone have.
fn preset(size: Layer) -> &'static AVCaptureSessionPreset {
    // SAFETY: constants on every iOS.
    unsafe {
        match size.height {
            1_080.. => AVCaptureSessionPreset1920x1080,
            720.. => AVCaptureSessionPreset1280x720,
            _ => AVCaptureSessionPreset640x480,
        }
    }
}

/// What iOS knows already. Nothing if nobody was asked yet.
fn known() -> Option<bool> {
    // SAFETY: a class method, and a constant on every iOS.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(AVMediaTypeVideo?) };
    (status != AVAuthorizationStatus::NotDetermined)
        .then_some(status == AVAuthorizationStatus::Authorized)
}

/// The answer that comes on another thread, and who hears it.
type Answer = (Receiver<bool>, fn(bool));

thread_local! {
    static ANSWER: RefCell<Option<Answer>> = const { RefCell::new(None) };
}

fn answered() {
    let found = ANSWER.with_borrow(|answer| {
        let (receiver, heard) = answer.as_ref()?;
        Some((receiver.try_iter().last()?, *heard))
    });
    if let Some((allowed, heard)) = found {
        heard(allowed);
    }
}

/// Asks for the camera, if nobody was asked yet. `heard` runs on the main thread, perhaps before
/// this returns.
pub fn ask(heard: fn(bool)) {
    if let Some(allowed) = known() {
        return heard(allowed);
    }
    let (sender, receiver) = channel();
    ANSWER.set(Some((receiver, heard)));
    let reply = RcBlock::new(move |allowed: Bool| {
        // Nobody listens any more if another question came after this one.
        let _ = sender.send(allowed.as_bool());
        turn::wake(answered);
    });
    // SAFETY: a class method that copies the block and calls it once, on any thread, and a
    // constant on every iOS.
    unsafe {
        if let Some(video) = AVMediaTypeVideo {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &reply);
        }
    }
}

thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
    static FOLLOWS: Cell<bool> = const { Cell::new(false) };
}

/// Remembers how the phone is held. Lying flat says nothing about that, so then it stays.
fn look() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let quarters = match UIDevice::currentDevice(mtm).orientation() {
        UIDeviceOrientation::Portrait => 0,
        UIDeviceOrientation::LandscapeLeft => 1,
        UIDeviceOrientation::PortraitUpsideDown => 2,
        UIDeviceOrientation::LandscapeRight => 3,
        _ => return,
    };
    HELD.store(quarters, Ordering::Relaxed);
}

/// Follows how the phone is held while the camera is on, and not longer, because that takes
/// some of the battery.
pub fn follow(is_on: bool, mtm: MainThreadMarker) {
    if FOLLOWS.replace(is_on) == is_on {
        return;
    }
    let device = UIDevice::currentDevice(mtm);
    if !is_on {
        device.endGeneratingDeviceOrientationNotifications();
        return;
    }
    if OBSERVER.with_borrow(Option::is_none) {
        let heard = RcBlock::new(|_: NonNull<NSNotification>| turn::wake(look));
        // SAFETY: a constant on every iOS, and a block that may run on any thread.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(UIDeviceOrientationDidChangeNotification),
                None,
                None,
                &heard,
            )
        };
        OBSERVER.set(Some(observer));
    }
    device.beginGeneratingDeviceOrientationNotifications();
    look();
}

/// For the engine.
pub fn cameras() -> Arc<dyn CameraHost> {
    Arc::new(Cameras)
}
