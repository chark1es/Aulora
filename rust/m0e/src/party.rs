//! One participant with synthetic or real devices.

use std::{sync::Arc, time::Duration};

use aulora_media::{
    audio::{Unprocessed, device::Broken},
    camera::{CameraHost, NoEffects},
    control::{CallControl, JoinTarget, SeatIdentity},
    engine::{CallView, Command, Engine, Hosts, Phase, TileKey},
    livekit::LiveKitTransport,
    settings::{Settings, Suppression},
    synthetic::{ColourScreen, ToneAudio},
    transport::{Source, TrackKey},
};
use tokio::time::timeout;

pub struct Party {
    pub engine: Engine,
    pub ears: Arc<ToneAudio>,
    pub name: String,
}

/// Steady tones are what noise suppression removes, so the processing is off.
/// It has tests of its own.
pub fn settings() -> Settings {
    let mut settings = Settings {
        echo_cancellation: false,
        auto_gain_control: false,
        noise_gate_threshold: 0.0,
        ..Settings::default()
    };
    settings.set_suppression(Suppression::Off);
    settings
}

impl Party {
    pub fn synthetic(
        name: &str,
        control: Arc<dyn CallControl>,
        client: &str,
        hz: f32,
        camera: Arc<dyn CameraHost>,
        relay: bool,
    ) -> Self {
        let ears = Arc::new(ToneAudio::new(hz));
        let hosts = Hosts {
            control,
            transport: Arc::new(LiveKitTransport {
                force_relay: relay,
                ..LiveKitTransport::default()
            }),
            audio: ears.clone(),
            camera,
            share: Arc::new(ColourScreen {
                bgr: [0, 200, 200],
                hz: 1_320.0,
                muted_system: Broken::default(),
            }),
            effects: Arc::new(NoEffects),
            processor: Arc::new(|| Box::new(Unprocessed)),
        };
        Self {
            engine: Engine::start(hosts, name.into(), client.into(), settings(), |_| {}),
            ears,
            name: name.to_owned(),
        }
    }

    pub fn join(&self, call: &str) {
        self.engine
            .send(Command::Join(JoinTarget::Call(call.into())));
    }

    pub async fn until(
        &self,
        what: &str,
        limit: Duration,
        wanted: impl Fn(&CallView) -> bool,
    ) -> Result<CallView, String> {
        let mut view = self.engine.view();
        let result = match timeout(limit, view.wait_for(|view| wanted(view))).await {
            Ok(Ok(view)) => Ok(view.clone()),
            _ => Err(()),
        };
        result.map_err(|()| {
            format!(
                "{}: no {what} within {limit:?}; last view: {:#?}",
                self.name,
                self.engine.view().borrow().clone()
            )
        })
    }

    pub async fn live(&self) -> Result<CallView, String> {
        self.until("live call", Duration::from_secs(60), |view| {
            view.phase == Phase::Connected
        })
        .await
    }

    /// Someone else's stream, by the newest roster.
    pub fn track(&self, user: &str, source: Source) -> Option<TrackKey> {
        let view = self.engine.view();
        let view = view.borrow();
        let row = view
            .participants
            .iter()
            .find(|participant| participant.row.user.0 == user)?;
        Some(TrackKey {
            seat: SeatIdentity {
                user: row.row.user.clone(),
                generation: row.row.generation,
            },
            source,
        })
    }

    /// Shows everyone's cameras, as a call grid would.
    pub fn show_cameras(&self, size: (u32, u32)) {
        let view = self.engine.view();
        let tiles: Vec<_> = view
            .borrow()
            .participants
            .iter()
            .filter(|participant| !participant.is_self)
            .map(|participant| participant.tile(Source::Camera))
            .collect();
        for tile in tiles {
            self.engine.send(Command::Show(tile, Some(size)));
        }
    }

    /// The colour in the middle of a picture, blue first.
    pub fn colour(&self, tile: &TileKey) -> Option<[u8; 3]> {
        let frame = self.engine.picture(tile)?;
        let row = frame.height as usize * 3 / 4;
        let at = (row * frame.width as usize + frame.width as usize / 2) * 4;
        frame.data.get(at..at + 3)?.try_into().ok()
    }
}

/// Tries `check` every 200 ms.
pub async fn eventually(
    what: &str,
    limit: Duration,
    mut check: impl FnMut() -> bool,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + limit;
    while !check() {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("no {what} within {limit:?}"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}
