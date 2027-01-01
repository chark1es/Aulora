//! Screens and windows. libwebrtc captures on Windows (Windows.Graphics.Capture
//! with DirectX as its fallback), on X11 and, through the desktop portal and
//! PipeWire, on Wayland. macOS has its own module for ScreenCaptureKit.

#[cfg(target_os = "macos")]
#[path = "screen_macos.rs"]
pub(super) mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(target_os = "macos"))]
#[path = "screen_webrtc.rs"]
mod platform;

use std::sync::Arc;

use super::system_audio;
use crate::{
    audio::AudioSink,
    share::{
        Capture, Permission, ShareError, ShareHost, ShareSink, ShareSource, SourceId, SystemAudio,
        SystemSound,
    },
    video::ShareProfile,
};

pub struct SystemScreens;

impl ShareHost for SystemScreens {
    fn permission(&self, ask: bool) -> Permission {
        platform::permission(ask)
    }

    fn open_settings(&self) -> Result<(), ShareError> {
        platform::open_settings()
    }

    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        platform::sources()
    }

    fn asks_while_starting(&self) -> bool {
        platform::asks_while_starting()
    }

    fn start(
        &self,
        source: SourceId,
        profile: ShareProfile,
        sink: ShareSink,
    ) -> Result<Capture, ShareError> {
        platform::start(source, profile, sink)
    }

    fn system_audio(&self) -> SystemAudio {
        system_audio::support()
    }

    fn start_audio(&self, sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        system_audio::start(sink)
    }
}
