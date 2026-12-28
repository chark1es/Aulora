//! Real devices on macOS, Windows and Linux.

mod audio;
mod camera;
mod screen;
mod system_audio;
#[cfg(target_os = "linux")]
mod x11;

use std::sync::Arc;

pub use audio::SystemAudioDevices;
pub use camera::SystemCameras;
pub use screen::SystemScreens;

use crate::{
    control::CallControl, engine::Hosts, livekit::LiveKitTransport, livekit::WebRtcProcessor,
    pip::Surface, transcriber::Direct, video::covers::Covers,
};

/// Everything the engine needs on a desktop but the server's call control. For people's own
/// pictures behind them, give `effects` a [`Covers`] with the one that the app keeps.
pub fn hosts(control: Arc<dyn CallControl>) -> Hosts {
    Hosts {
        control,
        transport: Arc::new(LiveKitTransport::default()),
        audio: Arc::new(SystemAudioDevices),
        camera: Arc::new(SystemCameras),
        share: Arc::new(SystemScreens),
        effects: Arc::new(Covers::default()),
        processor: Arc::new(|| Box::new(WebRtcProcessor::default())),
        transcriber: Some(Arc::new(Direct)),
    }
}

/// Whether the call window can be a window of its own here.
pub fn call_window_surface() -> Surface {
    if cfg!(target_os = "linux") && is_wayland() {
        Surface::Dock
    } else {
        Surface::Window
    }
}

fn is_wayland() -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind.eq_ignore_ascii_case("wayland"))
        || set("WAYLAND_DISPLAY")
}
