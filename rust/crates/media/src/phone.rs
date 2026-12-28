//! Calls on iOS and Android (audit M06).
//!
//! libwebrtc opens the microphone and speaker itself, which gives the phone's
//! own echo cancellation, and the system routes them to the speaker, earpiece or
//! Bluetooth. The app sets the audio mode, keeps the call going in the background,
//! and passes on interruptions as [`crate::engine::Command::Interrupted`]. It asks
//! for the microphone before the first `Mute(false)`; the engine opens it only once
//! someone can be heard.
//!
//! The camera and the screen are the app's: it has [`Devices`] with what it built on
//! `AVCaptureSession`, Camera2 or `MediaProjection`. Without them, a call has none.

use std::sync::Arc;

use crate::{
    audio::{
        AudioSink, Unprocessed,
        device::{AudioHost, Device, DeviceError, DeviceList, InputSink, OpenStream, OutputSource},
    },
    camera::{CameraHost, CameraSink, NoEffects, OpenCamera},
    control::CallControl,
    engine::Hosts,
    livekit::LiveKitTransport,
    share::{
        Capture, Permission, ShareError, ShareHost, ShareSink, ShareSource, SourceId, SystemAudio,
        SystemSound,
    },
    video::{Layer, ShareProfile},
};

/// What the app opens itself.
#[derive(Clone, Default)]
pub struct Devices {
    /// One device for each side of the phone.
    pub camera: Option<Arc<dyn CameraHost>>,
    pub share: Option<Arc<dyn ShareHost>>,
}

/// Everything the engine needs on a phone but the server's call control, for a call by sound.
/// See [`hosts_with`].
pub fn hosts(control: Arc<dyn CallControl>) -> Hosts {
    hosts_with(control, Devices::default())
}

/// The same with a camera and a screen to share.
///
/// On Android, call `libwebrtc::android::initialize_android_context` first.
pub fn hosts_with(control: Arc<dyn CallControl>, devices: Devices) -> Hosts {
    Hosts {
        control,
        transport: Arc::new(LiveKitTransport {
            system_audio: true,
            ..LiveKitTransport::default()
        }),
        audio: Arc::new(Routed),
        camera: devices.camera.unwrap_or_else(|| Arc::new(Deferred)),
        share: devices.share.unwrap_or_else(|| Arc::new(Deferred)),
        effects: Arc::new(NoEffects),
        processor: Arc::new(|| Box::new(Unprocessed)),
        // libwebrtc has the microphone here and doesn't hand its sound out. Before that changes,
        // the phones need a way to opt out among the buttons of a call, and the page before a
        // call may no longer say that nothing is written down (`before.rs` in `screens`).
        transcriber: None,
    }
}

/// The system owns the devices, so there is nothing to choose or open.
struct Routed;

impl AudioHost for Routed {
    fn devices(&self) -> DeviceList {
        let system = |name: &str| Device {
            id: "system".into(),
            name: name.into(),
        };
        DeviceList {
            inputs: vec![system("Phone microphone")],
            outputs: vec![system("Phone audio")],
            default_input: Some("system".into()),
            default_output: Some("system".into()),
        }
    }
    fn open_input(&self, _: Option<&str>, _: InputSink) -> Result<OpenStream, DeviceError> {
        Ok(idle())
    }
    fn open_output(&self, _: Option<&str>, _: OutputSource) -> Result<OpenStream, DeviceError> {
        Ok(idle())
    }
}

fn idle() -> OpenStream {
    OpenStream {
        rate: crate::audio::RATE,
        broken: Default::default(),
        keep: Box::new(()),
    }
}

struct Deferred;

impl CameraHost for Deferred {
    fn devices(&self) -> Vec<Device> {
        vec![]
    }
    fn open(&self, _: Option<&str>, _: Layer, _: CameraSink) -> Result<OpenCamera, DeviceError> {
        Err(DeviceError::Missing)
    }
}

impl ShareHost for Deferred {
    fn permission(&self, _: bool) -> Permission {
        Permission::Denied {
            can_open_settings: false,
        }
    }
    fn open_settings(&self) -> Result<(), ShareError> {
        Err(ShareError::Denied)
    }
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![])
    }
    fn start(&self, _: SourceId, _: ShareProfile, _: ShareSink) -> Result<Capture, ShareError> {
        Err(ShareError::Gone)
    }
    fn system_audio(&self) -> SystemAudio {
        SystemAudio::Unsupported
    }
    fn start_audio(&self, _: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        Err(ShareError::Gone)
    }
}
