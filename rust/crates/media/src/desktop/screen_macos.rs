//! ScreenCaptureKit, from 1.x's system-audio backend extended to pictures.

use std::{
    ptr,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent, SCStream,
    SCStreamConfiguration, SCStreamDelegate, SCStreamOutput, SCStreamOutputType, SCWindow,
};

use crate::{
    share::{
        Capture, MAX_WINDOWS, PREVIEW, Permission, ShareError, ShareEvent, ShareSink, ShareSource,
        SourceId, SourceKind, WindowInfo, preview, screen_name, window_name,
    },
    video::{BgraFrame, Picture, ShareProfile, even, fit_within},
};

pub(in crate::desktop) const SETUP: Duration = Duration::from_secs(4);
const PREVIEWS_WAIT: Duration = Duration::from_secs(3);
/// 'BGRA'
const BGRA: u32 = 0x4247_5241;
const SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

/// Whoever shares here has chosen it in our own picker.
pub(super) fn asks_while_starting() -> bool {
    false
}

pub(super) fn permission(ask: bool) -> Permission {
    if CGPreflightScreenCaptureAccess() || ask && CGRequestScreenCaptureAccess() {
        Permission::Granted
    } else {
        Permission::Denied {
            can_open_settings: true,
        }
    }
}

pub(super) fn open_settings() -> Result<(), ShareError> {
    std::process::Command::new("open")
        .arg(SETTINGS)
        .spawn()
        .map(|_| ())
        .map_err(|error| ShareError::Failed(error.to_string()))
}

fn describe(error: *mut NSError) -> ShareError {
    // SAFETY: ScreenCaptureKit passes null or an error that lives through the
    // callback.
    match unsafe { error.as_ref() } {
        None => ShareError::Failed("macOS gave no reason".into()),
        // -3801: the person said no.
        Some(error) if error.code() == -3801 => ShareError::Denied,
        Some(error) => ShareError::Failed(error.localizedDescription().to_string()),
    }
}

/// What can be shared now. It is only handed between threads, never changed.
struct Content(Retained<SCShareableContent>);
// SAFETY: an immutable snapshot that ScreenCaptureKit itself makes on another
// thread than the one that asked.
unsafe impl Send for Content {}

pub(in crate::desktop) fn content() -> Result<Retained<SCShareableContent>, ShareError> {
    let (tell, told) = mpsc::channel();
    let answer = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: the pointer is null or a live object, retained here.
            let content = unsafe { Retained::retain(content) };
            let _ = tell.send(content.map(Content).ok_or_else(|| describe(error)));
        },
    );
    // SAFETY: the block matches the signature that the method declares.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &answer,
        );
    }
    told.recv_timeout(SETUP)
        .map_err(|_| ShareError::Failed("macOS did not list the screens in time".into()))?
        .map(|content| content.0)
}

pub(in crate::desktop) fn display_filter(display: &SCDisplay) -> Retained<SCContentFilter> {
    // SAFETY: both arguments are live objects of the declared types.
    unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &NSArray::new(),
        )
    }
}

fn window_filter(window: &SCWindow) -> Retained<SCContentFilter> {
    // SAFETY: the argument is a live object of the declared type.
    unsafe { SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window) }
}

fn configuration(size: (u32, u32), frame_rate: u32) -> Retained<SCStreamConfiguration> {
    // SAFETY: plain property setters on a new object.
    unsafe {
        let configuration = SCStreamConfiguration::new();
        configuration.setWidth(size.0 as usize);
        configuration.setHeight(size.1 as usize);
        configuration.setPixelFormat(BGRA);
        configuration.setMinimumFrameInterval(CMTime::new(1, frame_rate as i32));
        configuration.setShowsCursor(true);
        configuration.setQueueDepth(3);
        configuration
    }
}

struct Found {
    source: ShareSource,
    filter: Retained<SCContentFilter>,
    size: (u32, u32),
}

fn window_size(window: &SCWindow) -> (u32, u32) {
    // SAFETY: a property getter.
    let frame = unsafe { window.frame() };
    (frame.size.width as u32, frame.size.height as u32)
}

pub(super) fn sources() -> Result<Vec<ShareSource>, ShareError> {
    if permission(false) != Permission::Granted {
        return Err(ShareError::Denied);
    }
    let content = content()?;
    let mut found = vec![];
    // SAFETY: property getters on a snapshot.
    let (displays, windows) = unsafe { (content.displays(), content.windows()) };
    for (index, display) in displays.iter().enumerate() {
        // SAFETY: property getters on a snapshot.
        let (id, width, height) =
            unsafe { (display.displayID(), display.width(), display.height()) };
        let size = (width as u32, height as u32);
        found.push(Found {
            source: ShareSource {
                id: SourceId::Screen(id.into()),
                kind: SourceKind::Screen,
                name: screen_name(index, "", size),
                preview: None,
            },
            filter: display_filter(&display),
            size,
        });
    }
    let screens = found.len();
    for window in windows.iter() {
        if found.len() - screens == MAX_WINDOWS {
            break;
        }
        // SAFETY: property getters on a snapshot.
        let (id, title, app, layer) = unsafe {
            (
                window.windowID(),
                window.title(),
                window.owningApplication(),
                window.windowLayer(),
            )
        };
        let title = title.map(|title| title.to_string()).unwrap_or_default();
        // SAFETY: property getters on a snapshot.
        let (app, process) = app.map_or_else(Default::default, |app| unsafe {
            (app.applicationName().to_string(), app.processID())
        });
        let size = window_size(&window);
        let name = window_name(&WindowInfo {
            title: &title,
            app: &app,
            width: size.0,
            height: size.1,
            minimized: false,
            ours: process == std::process::id() as i32,
        });
        // Other layers are menus, the dock and overlays.
        if let Some(name) = name.filter(|_| layer == 0) {
            found.push(Found {
                source: ShareSource {
                    id: SourceId::Window(id.into()),
                    kind: SourceKind::Window,
                    name,
                    preview: None,
                },
                filter: window_filter(&window),
                size,
            });
        }
    }
    add_previews(&mut found);
    Ok(found.into_iter().map(|found| found.source).collect())
}

/// Asks for all previews at once and keeps those that arrive in time. macOS 13
/// can't take single pictures, so there the picker shows names only.
fn add_previews(found: &mut [Found]) {
    if !objc2::available!(macos = 14.0) {
        return;
    }
    let (tell, told) = mpsc::channel::<(usize, Option<BgraFrame>)>();
    for (index, found) in found.iter().enumerate() {
        let tell = tell.clone();
        let answer = RcBlock::new(move |buffer: *mut CMSampleBuffer, _: *mut NSError| {
            // SAFETY: null or a buffer that lives through the callback.
            let picture = unsafe { buffer.as_ref() }.and_then(|buffer| {
                let mut small = None;
                with_pixels(buffer, |width, height, stride, data| {
                    small = preview(width, height, stride, data);
                });
                small
            });
            let _ = tell.send((index, picture));
        });
        let size = even(fit_within(found.size, PREVIEW));
        // SAFETY: the block matches the signature that the method declares.
        unsafe {
            SCScreenshotManager::captureSampleBufferWithFilter_configuration_completionHandler(
                &found.filter,
                &configuration(size, 1),
                Some(&answer),
            );
        }
    }
    drop(tell);
    let deadline = Instant::now() + PREVIEWS_WAIT;
    while let Ok((index, picture)) =
        told.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        found[index].source.preview = picture.map(Arc::new);
    }
}

/// Lends the pixels of a picture. Buffers without one, which only say that
/// nothing changed, are skipped.
fn with_pixels(buffer: &CMSampleBuffer, use_them: impl FnOnce(u32, u32, usize, &[u8])) {
    // SAFETY: the buffer is live, and the image is retained while it is used.
    let Some(image) = (unsafe { buffer.image_buffer() }) else {
        return;
    };
    // SAFETY: locking makes the base address valid until it is unlocked.
    if unsafe { CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return;
    }
    let base = CVPixelBufferGetBaseAddress(&image).cast::<u8>();
    let stride = CVPixelBufferGetBytesPerRow(&image);
    let (width, height) = (
        CVPixelBufferGetWidth(&image),
        CVPixelBufferGetHeight(&image),
    );
    if !base.is_null() && height > 0 {
        // SAFETY: a locked BGRA buffer has `height` rows of `stride` bytes.
        let data = unsafe { std::slice::from_raw_parts(base, stride * height) };
        use_them(width as u32, height as u32, stride, data);
    }
    // SAFETY: matches the lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) };
}

struct OutputIvars {
    sink: Arc<Mutex<Option<ShareSink>>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Drop` isn't
    // implemented.
    #[unsafe(super(NSObject))]
    #[name = "AuloraShareOutput"]
    #[ivars = OutputIvars]
    struct Output;

    // SAFETY: the protocol asks for nothing that NSObject doesn't have.
    unsafe impl NSObjectProtocol for Output {}

    // SAFETY: the method has the signature that the protocol declares.
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(
            &self,
            _stream: &SCStream,
            buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind != SCStreamOutputType::Screen {
                return;
            }
            with_pixels(buffer, |width, height, stride, data| {
                let mut sink = lock(&self.ivars().sink);
                if let Some(sink) = sink.as_mut() {
                    sink(ShareEvent::Picture(Picture::Bgra {
                        width,
                        height,
                        stride,
                        data,
                    }));
                }
            });
        }
    }

    // SAFETY: the method has the signature that the protocol declares.
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stream_did_stop(&self, _stream: &SCStream, error: &NSError) {
            // -3817: the person stopped it from the menu bar.
            let reason = if error.code() == -3817 {
                ShareError::Cancelled
            } else {
                ShareError::Gone
            };
            if let Some(mut sink) = lock(&self.ivars().sink).take() {
                sink(ShareEvent::Ended(reason));
            }
        }
    }
);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

struct Running {
    stream: Retained<SCStream>,
    output: Retained<Output>,
}
// SAFETY: SCStream may be used from any thread, and the output's only state is
// behind a mutex.
unsafe impl Send for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        // No picture and no "ended" after this.
        lock(&self.output.ivars().sink).take();
        // SAFETY: the stream is live. Nobody needs the answer.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

pub(super) fn start(
    source: SourceId,
    profile: ShareProfile,
    sink: ShareSink,
) -> Result<Capture, ShareError> {
    if permission(true) != Permission::Granted {
        return Err(ShareError::Denied);
    }
    let content = content()?;
    // SAFETY: property getters on a snapshot.
    let (displays, windows) = unsafe { (content.displays(), content.windows()) };
    let (filter, size) = match source {
        SourceId::Screen(id) => displays
            .iter()
            // SAFETY: a property getter.
            .find(|display| u64::from(unsafe { display.displayID() }) == id)
            .map(|display| {
                // SAFETY: property getters.
                let size = unsafe { (display.width() as u32, display.height() as u32) };
                (display_filter(&display), size)
            }),
        SourceId::Window(id) => windows
            .iter()
            // SAFETY: a property getter.
            .find(|window| u64::from(unsafe { window.windowID() }) == id)
            .map(|window| (window_filter(&window), window_size(&window))),
        SourceId::SystemPicker => None,
    }
    .ok_or(ShareError::Gone)?;
    // Sizes are in points. Twice that covers every display's pixels.
    let limit = (profile.width, profile.height);
    let size = even(fit_within((size.0 * 2, size.1 * 2), limit));
    let output = Output::alloc().set_ivars(OutputIvars {
        sink: Arc::new(Mutex::new(Some(sink))),
    });
    // SAFETY: NSObject's designated initialiser.
    let output: Retained<Output> = unsafe { msg_send![super(output), init] };
    // SAFETY: all arguments are live, and `Running` keeps the output, which the
    // stream doesn't retain.
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &configuration(size, profile.frame_rate),
            Some(ProtocolObject::from_ref(&*output)),
        )
    };
    let queue = DispatchQueue::new("dev.spwnd.aulora.share", None);
    // SAFETY: as above.
    unsafe {
        stream.addStreamOutput_type_sampleHandlerQueue_error(
            ProtocolObject::from_ref(&*output),
            SCStreamOutputType::Screen,
            Some(&queue),
        )
    }
    .map_err(|error| ShareError::Failed(error.localizedDescription().to_string()))?;
    let running = Running { stream, output };
    begin(&running.stream)?;
    Ok(Box::new(running))
}

/// Starts a stream and waits for macOS to agree.
pub(in crate::desktop) fn begin(stream: &SCStream) -> Result<(), ShareError> {
    let (tell, told) = mpsc::channel();
    let started = RcBlock::new(move |error: *mut NSError| {
        let _ = tell.send(if ptr::eq(error, ptr::null_mut()) {
            Ok(())
        } else {
            Err(describe(error))
        });
    });
    // SAFETY: the block matches the signature that the method declares.
    unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };
    told.recv_timeout(SETUP)
        .map_err(|_| ShareError::Failed("macOS did not start the capture in time".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the permission this must refuse, not show an empty picker. With
    /// it, there is at least one screen.
    #[test]
    fn listing_agrees_with_the_permission() {
        match (permission(false), sources()) {
            (Permission::Granted, sources) => assert!(!sources.unwrap().is_empty()),
            (_, sources) => assert_eq!(sources.unwrap_err(), ShareError::Denied),
        }
    }
}
