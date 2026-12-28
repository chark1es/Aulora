//! The camera: which one, and what happens to a picture on its way out.

use std::sync::{Arc, Mutex};

use crate::{
    audio::device::{Broken, Device, DeviceError},
    settings::{BackgroundEffect as Wanted, Settings},
    video::{
        BgraFrame, DecodedPicture, I420Frame, Layer, Picture, Planes, Rotation, VideoSink,
        blur::{Backdrop, BackgroundEffect, Segmenter},
        turn,
    },
};

/// Called from the capture thread. The picture may be changed in place. A camera that can be
/// held sideways says so in [`I420Frame::rotation`] and doesn't turn the picture itself.
pub type CameraSink = Box<dyn FnMut(&mut I420Frame) + Send>;

/// A running camera. Dropping `keep` stops it.
pub struct OpenCamera {
    /// Set once no more pictures come, for example because it was unplugged.
    pub broken: Broken,
    pub keep: Box<dyn Send>,
}

/// The system's cameras. Every method may block for a while.
pub trait CameraHost: Send + Sync + 'static {
    fn devices(&self) -> Vec<Device>;
    /// Opens the mode closest to `size`.
    fn open(
        &self,
        id: Option<&str>,
        size: Layer,
        sink: CameraSink,
    ) -> Result<OpenCamera, DeviceError>;
}

/// Supplies what background effects need, if this build has it.
pub trait EffectProvider: Send + Sync + 'static {
    fn segmenter(&self) -> Option<Box<dyn Segmenter>>;
    /// A built-in or personal background by its settings id.
    fn image(&self, id: &str) -> Option<I420Frame>;
}

/// For phones, which have no effects yet. Computers have [`crate::video::covers::Covers`].
pub struct NoEffects;

impl EffectProvider for NoEffects {
    fn segmenter(&self) -> Option<Box<dyn Segmenter>> {
        None
    }
    fn image(&self, _: &str) -> Option<I420Frame> {
        None
    }
}

/// The self-view. Mirrored here and never in what others get.
pub(crate) struct SelfView<'a> {
    pub frame: &'a I420Frame,
    pub mirror: bool,
}

impl DecodedPicture for SelfView<'_> {
    fn size(&self) -> (u32, u32) {
        let size = (self.frame.width, self.frame.height);
        self.frame.rotation.upright(size)
    }
    fn write_bgra(&self, out: &mut [u8]) {
        let mut frame = BgraFrame::default();
        let rotation = self.frame.rotation;
        if rotation == Rotation::None {
            self.frame.write_bgra(&mut frame, self.mirror);
            out.copy_from_slice(&frame.data);
            return;
        }
        self.frame.write_bgra(&mut frame, false);
        turn(&frame.data, (frame.width, frame.height), rotation, out);
        if self.mirror {
            let row = self.size().0 as usize * 4;
            for line in out.chunks_exact_mut(row.max(1)) {
                line.as_chunks_mut::<4>().0.reverse();
            }
        }
    }
    fn planes(&self, read: &mut dyn FnMut(Planes<'_>)) -> bool {
        let half = self.frame.chroma_width();
        read(Planes {
            width: self.frame.width,
            height: self.frame.height,
            y: &self.frame.y,
            u: &self.frame.u,
            v: &self.frame.v,
            strides: [self.frame.width as usize, half, half],
            rotation: self.frame.rotation,
            mirror: self.mirror,
        });
        true
    }
}

#[derive(Default)]
struct Path {
    sink: Option<Arc<dyn VideoSink>>,
    effect: Option<BackgroundEffect>,
    mirror: bool,
}

/// Changes to the effect, the mirror or the connection apply here, without
/// restarting the camera.
#[derive(Clone, Default)]
pub(crate) struct CameraPath(Arc<Mutex<Path>>);

impl CameraPath {
    fn path(&self) -> std::sync::MutexGuard<'_, Path> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn send_to(&self, sink: Option<Arc<dyn VideoSink>>) {
        self.path().sink = sink;
    }

    /// Returns false if an effect was asked for and can't run, unless the person has said
    /// that their background may be seen. `anew` is for a camera that isn't on yet: the
    /// last mask of an earlier one says nothing about where the person is now, and a
    /// computer that was too slow then gets another try.
    pub fn apply(&self, settings: &Settings, effects: &dyn EffectProvider, anew: bool) -> bool {
        let backdrop = match settings.background_effect {
            Wanted::None => None,
            Wanted::Blur => Some(Backdrop::Blur(settings.background_blur)),
            Wanted::Image => Some(
                effects
                    .image(&settings.background_image)
                    .map_or(Backdrop::Blur(settings.background_blur), Backdrop::Image),
            ),
        };
        let mut path = self.path();
        path.mirror = settings.mirror_camera;
        if anew {
            path.effect = None;
        }
        match (backdrop, &mut path.effect) {
            (None, effect) => {
                *effect = None;
                true
            }
            (Some(backdrop), Some(effect)) => {
                effect.set_backdrop(backdrop);
                true
            }
            (Some(backdrop), effect @ None) => {
                *effect = effects
                    .segmenter()
                    .map(|segmenter| BackgroundEffect::new(segmenter, backdrop));
                effect.is_some() || settings.background_shown
            }
        }
    }

    /// Carries one picture out, then hands it to `view` with the mirror flag. Returns
    /// whether this computer is too slow for the effect, so that the camera has to go off.
    /// Until it is, every picture still has its cover.
    pub fn picture(&self, frame: &mut I420Frame, view: impl FnOnce(&SelfView<'_>)) -> bool {
        let mut path = self.path();
        let mut too_slow = false;
        if let Some(effect) = &mut path.effect {
            effect.apply(frame);
            too_slow = effect.is_too_slow();
        }
        let sink = path.sink.clone();
        let mirror = path.mirror;
        drop(path);
        if let Some(sink) = sink {
            sink.push(Picture::I420(frame));
        }
        view(&SelfView { frame, mirror });
        too_slow
    }
}
