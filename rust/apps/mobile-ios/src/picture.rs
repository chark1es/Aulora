//! The picture of someone else in a call, on the screen.
//!
//! The engine brings each picture on a thread of its own, and [`Painter`] hands it to iOS right
//! there. Nothing of that waits for the main thread or gives it something to do, except when a
//! picture stands differently than the last one: see [`Turned`].
use std::cell::Cell;
use std::ptr::{NonNull, null, null_mut};
use std::slice;
use std::sync::Arc;

use aulora_media::video::{PlaneSink, Planes};
use aulora_screens::calling::{Act, Shown};
use aulora_screens::seeing::{Pose, Turned};
use aulora_screens::view::{Action, Typed};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::theme::{Role, color, label, string};
use aulora_ui_uikit::turn;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_av_foundation::{
    AVLayerVideoGravityResizeAspect, AVLayerVideoGravityResizeAspectFill,
    AVQueuedSampleBufferRendering, AVQueuedSampleBufferRenderingStatus, AVSampleBufferDisplayLayer,
    AVSampleBufferVideoRenderer,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
    CGAffineTransform, CGPoint, CGRect, CGSize,
};
use objc2_core_media::{
    CMClock, CMSampleBuffer, CMSampleTimingInfo, CMVideoFormatDescription,
    CMVideoFormatDescriptionCreateForImageBuffer, kCMSampleAttachmentKey_DisplayImmediately,
    kCMTimeInvalid,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferPool, CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, ns_string};
use objc2_quartz_core::CATransaction;
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIAccessibilityTraitButton, UIControl,
    UIControlEvents, UIFontTextStyleFootnote, UILabel, UIView,
};

use crate::app;

/// Buffers for pictures of one size, which iOS uses again and again.
struct Pool {
    size: (u32, u32),
    buffers: CFRetained<CVPixelBufferPool>,
    /// Of the first buffer. All of them are alike.
    format: Option<CFRetained<CMVideoFormatDescription>>,
}

impl Pool {
    fn new(size: (u32, u32)) -> Option<Self> {
        let number = |value: u32| CFNumber::new_i32(value.cast_signed());
        let format = number(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
        let (width, height) = (number(size.0), number(size.1));
        // The screen only takes those that it can share, and an empty list asks for that.
        let shared = CFDictionary::<CFString, CFType>::empty();
        // SAFETY: constants on every iOS.
        let keys = unsafe {
            [
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferWidthKey,
                kCVPixelBufferHeightKey,
                kCVPixelBufferIOSurfacePropertiesKey,
            ]
        };
        let values: [&CFType; 4] = [&format, &width, &height, &shared];
        let wishes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let mut buffers = null_mut();
        // SAFETY: the keys come with the values that they expect, and `buffers` outlives the
        // call.
        unsafe {
            CVPixelBufferPool::create(
                None,
                None,
                Some((*wishes).as_ref()),
                NonNull::from(&mut buffers),
            )
        };
        // SAFETY: what the call has made belongs to the caller. It stays null if it failed.
        let buffers = NonNull::new(buffers).map(|own| unsafe { CFRetained::from_raw(own) })?;
        Some(Self {
            size,
            buffers,
            format: None,
        })
    }

    /// Copies a picture into one of them.
    fn fill(&self, planes: &Planes<'_>) -> Option<CFRetained<CVPixelBuffer>> {
        let mut buffer = null_mut();
        // SAFETY: `buffer` outlives the call.
        unsafe {
            CVPixelBufferPool::create_pixel_buffer(None, &self.buffers, NonNull::from(&mut buffer))
        };
        // SAFETY: as in `new`.
        let buffer = NonNull::new(buffer).map(|own| unsafe { CFRetained::from_raw(own) })?;
        let flags = CVPixelBufferLockFlags(0);
        // SAFETY: a valid buffer, and each lock has its end below.
        if unsafe { CVPixelBufferLockBaseAddress(&buffer, flags) } != 0 {
            return None;
        }
        let is_there = {
            let plane = |at: usize| {
                let stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, at);
                let start = CVPixelBufferGetBaseAddressOfPlane(&buffer, at).cast::<u8>();
                (
                    start,
                    stride,
                    stride * CVPixelBufferGetHeightOfPlane(&buffer, at),
                )
            };
            let (luma, luma_stride, luma_size) = plane(0);
            let (chroma, chroma_stride, chroma_size) = plane(1);
            if luma.is_null() || chroma.is_null() {
                false
            } else {
                // SAFETY: the buffer is locked and new, so nobody else uses its two planes, which
                // are apart from each other and as long as iOS says.
                let (luma, chroma) = unsafe {
                    (
                        slice::from_raw_parts_mut(luma, luma_size),
                        slice::from_raw_parts_mut(chroma, chroma_size),
                    )
                };
                planes.write_nv12(luma, luma_stride, chroma, chroma_stride)
            }
        };
        // SAFETY: the end of the lock above.
        unsafe { CVPixelBufferUnlockBaseAddress(&buffer, flags) };
        is_there.then_some(buffer)
    }

    /// What iOS shows, as soon as it has it.
    fn sample(&mut self, planes: &Planes<'_>) -> Option<CFRetained<CMSampleBuffer>> {
        let buffer = self.fill(planes)?;
        if self.format.is_none() {
            let mut format = null();
            // SAFETY: a valid buffer, and `format` outlives the call.
            unsafe {
                CMVideoFormatDescriptionCreateForImageBuffer(
                    None,
                    &buffer,
                    NonNull::from(&mut format),
                )
            };
            // SAFETY: as in `new`.
            self.format = NonNull::new(format.cast_mut())
                .map(|own: NonNull<CMVideoFormatDescription>| unsafe { CFRetained::from_raw(own) });
        }
        let format = self.format.as_ref()?;
        // SAFETY: the clock that every iPhone has, and a constant.
        let mut timing = unsafe {
            CMSampleTimingInfo {
                duration: kCMTimeInvalid,
                presentationTimeStamp: CMClock::host_time_clock().time(),
                decodeTimeStamp: kCMTimeInvalid,
            }
        };
        let mut sample = null_mut();
        // SAFETY: a buffer with its own format, and both pointers outlive the call.
        unsafe {
            CMSampleBuffer::create_ready_with_image_buffer(
                None,
                &buffer,
                format,
                NonNull::from(&mut timing),
                NonNull::from(&mut sample),
            )
        };
        // SAFETY: as in `new`.
        let sample = NonNull::new(sample).map(|own| unsafe { CFRetained::from_raw(own) })?;
        // SAFETY: a list with one dictionary for the one picture, which lives as long as the
        // sample, and may be changed until somebody else has it.
        unsafe {
            let all = sample.sample_attachments_array(true)?;
            if all.count() > 0 {
                let own = all
                    .value_at_index(0)
                    .cast::<CFMutableDictionary<CFString, CFType>>();
                if let Some(own) = own.as_ref() {
                    let yes: &CFType = CFBoolean::new(true);
                    own.set(kCMSampleAttachmentKey_DisplayImmediately, yes);
                }
            }
        }
        Some(sample)
    }
}

/// Draws the pictures of one tile, on the engine's threads.
struct Painter {
    renderer: Retained<AVSampleBufferVideoRenderer>,
    pool: Option<Pool>,
    turned: Arc<Turned>,
}

// SAFETY: Apple made this renderer so that pictures can come from a thread in the background. The
// objects of `Pool` belong to nobody else, and CoreVideo's and CoreMedia's can go to another
// thread. The engine calls a sink from one thread at a time.
unsafe impl Send for Painter {}

impl Painter {
    fn draw(&mut self, planes: &Planes<'_>) {
        let size = (planes.width, planes.height);
        if self.pool.as_ref().is_none_or(|pool| pool.size != size) {
            self.pool = Pool::new(size);
        }
        let sample = self.pool.as_mut().and_then(|pool| pool.sample(planes));
        // Without any memory left, the last picture stays.
        let Some(sample) = sample else { return };
        // SAFETY: the renderer's own methods, which any thread may call.
        unsafe {
            // iOS takes the decoder away while another app is in front.
            if self.renderer.status() == AVQueuedSampleBufferRenderingStatus::Failed
                || self.renderer.requiresFlushToResumeDecoding()
            {
                self.renderer.flush();
            }
            self.renderer.enqueueSampleBuffer(&sample);
        }
        self.turned.came(Pose::of(planes));
    }
}

/// A place on the stage with somebody's picture and their name.
pub struct Picture {
    pub shown: Shown,
    pub frame: Retained<UIControl>,
    name: Retained<UILabel>,
    layer: Retained<AVSampleBufferDisplayLayer>,
    turned: Arc<Turned>,
    /// The small window has the picture, and its place in the call stays empty.
    is_away: Cell<bool>,
}

impl Picture {
    /// `turn` runs in the main thread once a picture stands differently.
    pub fn new(account: u64, shown: &Shown, turn: fn(), mtm: MainThreadMarker) -> Self {
        let frame = UIControl::new(mtm);
        frame.setBackgroundColor(Some(&color(|p| p.surface_3)));
        frame.setClipsToBounds(true);
        // SAFETY: the plain initializer, and constants on every iOS.
        let (layer, gravity) = unsafe {
            let gravity = if shown.is_whole() {
                AVLayerVideoGravityResizeAspect
            } else {
                AVLayerVideoGravityResizeAspectFill
            };
            (AVSampleBufferDisplayLayer::new(), gravity)
        };
        if let Some(gravity) = gravity {
            // SAFETY: one of the values that it expects.
            unsafe { layer.setVideoGravity(gravity) };
        }
        frame.layer().addSublayer(&layer);
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let name = label(ns_string!(""), small, 1, |p| p.text, mtm);
        name.setTranslatesAutoresizingMaskIntoConstraints(false);
        frame.addSubview(&name);
        let gap = f64::from(tokens::space(1));
        let limits = [
            name.leadingAnchor()
                .constraintEqualToAnchor_constant(&frame.leadingAnchor(), gap),
            name.trailingAnchor()
                .constraintLessThanOrEqualToAnchor_constant(&frame.trailingAnchor(), -gap),
            name.bottomAnchor()
                .constraintEqualToAnchor_constant(&frame.bottomAnchor(), -gap),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let pin = Action::Call(account, Act::Pin(shown.tile.clone()));
        let tap = move || app::act(&pin, &Typed::default());
        frame.addAction_forControlEvents(
            &action("", None, tap, mtm),
            UIControlEvents::TouchUpInside,
        );
        frame.setIsAccessibilityElement(true, mtm);
        // SAFETY: a constant on every iOS.
        frame.setAccessibilityTraits(unsafe { UIAccessibilityTraitButton }, mtm);
        let this = Self {
            shown: shown.clone(),
            frame,
            name,
            layer,
            turned: Arc::new(Turned::new(move || turn::wake(turn))),
            is_away: Cell::new(false),
        };
        this.dress();
        this
    }

    /// Who it is, and whether they speak. The place stays the same.
    pub fn show(&mut self, shown: &Shown) {
        if self.shown != *shown {
            self.shown = shown.clone();
            self.dress();
        }
    }

    fn dress(&self) {
        let mtm = self.frame.mtm();
        // The list of people says it in words too.
        let (ink, back): (Role, Role) = if self.shown.is_speaking {
            (|p| p.on_accent, |p| p.accent)
        } else {
            (|p| p.text, |p| p.surface_2)
        };
        self.name.setText(Some(&string(&self.shown.name)));
        // SAFETY: any color will do.
        unsafe { self.name.setTextColor(Some(&color(ink))) };
        self.name.setBackgroundColor(Some(&color(back)));
        let (words, tap) = self.shown.spoken();
        self.frame.setAccessibilityLabel(Some(&string(&words)), mtm);
        self.frame.setAccessibilityHint(Some(&string(tap)), mtm);
    }

    /// Draws every picture that the engine has from now on.
    pub fn sink(&self) -> PlaneSink {
        let mut painter = Painter {
            // SAFETY: the layer's own renderer.
            renderer: unsafe { self.layer.sampleBufferRenderer() },
            pool: None,
            turned: Arc::clone(&self.turned),
        };
        Box::new(move |planes| painter.draw(&planes))
    }

    /// Puts its place there. The picture goes with it, unless the small window has it.
    pub fn place(&self, area: CGRect) {
        self.frame.setFrame(area);
        if !self.is_away.get() {
            self.fit(area.size);
        }
    }

    /// Moves the picture into this view, or lets it follow that view's size. What draws it stays
    /// the same, so not one picture is lost.
    pub fn go(&self, into: &UIView) {
        if !self.is_away.replace(true) {
            into.layer().addSublayer(&self.layer);
        }
        self.fit(into.bounds().size);
    }

    /// Back into the call. [`Picture::place`] comes next.
    pub fn come_back(&self) {
        if self.is_away.replace(false) {
            // Below the name.
            self.frame.layer().insertSublayer_atIndex(&self.layer, 0);
        }
    }

    pub fn is_away(&self) -> bool {
        self.is_away.get()
    }

    /// In pixels, the way it stands. Nothing before the first one came.
    pub fn shape(&self) -> Option<(u32, u32)> {
        let pose = self.turned.take()?;
        Some(pose.rotation.upright(pose.size))
    }

    /// Fills this much, the right way up.
    fn fit(&self, CGSize { width, height }: CGSize) {
        // A picture that never came lies as if it were upright.
        let pose = self.turned.take();
        let is_sideways = pose.is_some_and(|pose| pose.rotation.is_sideways());
        let [a, b, c, d] = pose.map_or([1., 0., 0., 1.], Pose::matrix);
        let (wide, high) = if is_sideways {
            (height, width)
        } else {
            (width, height)
        };
        // Otherwise the layer would move there on its own, a moment later than its frame.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer
            .setBounds(CGRect::new(CGPoint::new(0., 0.), CGSize::new(wide, high)));
        self.layer
            .setPosition(CGPoint::new(width / 2., height / 2.));
        self.layer.setAffineTransform(CGAffineTransform {
            a,
            b,
            c,
            d,
            tx: 0.,
            ty: 0.,
        });
        CATransaction::commit();
    }

    pub fn close(&self) {
        self.frame.removeFromSuperview();
        // It may be in the small window, and not in the frame.
        self.layer.removeFromSuperlayer();
    }
}
