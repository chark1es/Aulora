//! A room and devices for tests, also those of the apps. Nothing here reaches a network, a
//! microphone or a screen.

use std::{
    collections::HashSet,
    io::{self, Write as _},
    process,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{RecvTimeoutError, Sender, channel},
    },
    thread,
    time::Duration,
};

use aulora_media::{
    audio::{AudioSink, Unprocessed, device::Broken},
    camera::NoEffects,
    control::{Grant, SeatIdentity, VideoCodec},
    engine::Hosts,
    quality::LinkSample,
    session::LinkEvent,
    synthetic::{ColourCamera, ColourScreen, ToneAudio},
    transport::{Connection, RemoteMedia, Source, TrackKey, Transport, TransportError},
    video::{CameraEncoding, Picture, ShareProfile, VideoSink},
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::MakeHosts;

/// Ends a test that is stuck, and says which one and what it waited for. Its thread never comes
/// back, so all tests of this program end with it. That is better than a run that waits until
/// its time is over and can't say why.
pub struct Limit {
    waits: Arc<Mutex<String>>,
    _ended: Sender<()>,
}

impl Limit {
    /// Keep it for as long as the test runs.
    #[must_use]
    pub fn new(time: Duration) -> Self {
        let name = thread::current().name().unwrap_or("a test").to_owned();
        let waits = Arc::new(Mutex::new("its start".to_owned()));
        let last = Arc::clone(&waits);
        let (ended, over) = channel::<()>();
        thread::spawn(move || {
            if over.recv_timeout(time) != Err(RecvTimeoutError::Timeout) {
                return;
            }
            let last = last.lock().unwrap_or_else(PoisonError::into_inner);
            // What `eprintln!` says here is only shown once the test is over.
            let _ = writeln!(
                io::stderr(),
                "\n{name} is stuck, after {time:?}. It waited for: {last}"
            );
            process::abort();
        });
        Self {
            waits,
            _ended: ended,
        }
    }

    pub fn waits_for(&self, what: &str) {
        what.clone_into(&mut self.waits.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// The grants that someone came into the room with, and what each connection was told about the
/// microphone: the token of its grant, and whether it is muted.
#[derive(Clone, Default)]
pub struct Room(
    pub Arc<Mutex<Vec<Grant>>>,
    pub Arc<Mutex<Vec<(String, bool)>>>,
);

struct Nothing;
impl AudioSink for Nothing {
    fn push(&self, _: &[i16]) {}
}
impl VideoSink for Nothing {
    fn push(&self, _: Picture<'_>) {}
}

impl Transport for Room {
    fn decodes(&self) -> Vec<VideoCodec> {
        vec![VideoCodec::Vp8, VideoCodec::Vp9]
    }
    fn connect(
        &self,
        grant: Grant,
        _: Arc<dyn RemoteMedia>,
        events: UnboundedSender<LinkEvent>,
    ) -> BoxFuture<'static, Result<Arc<dyn Connection>, TransportError>> {
        let seated = Seated {
            _events: events,
            token: grant.token.clone(),
            told: Arc::clone(&self.1),
        };
        self.0.lock().unwrap().push(grant);
        Box::pin(async move { Ok(Arc::new(seated) as Arc<dyn Connection>) })
    }
}

struct Seated {
    /// Keeps the way for events open, as a connection does.
    _events: UnboundedSender<LinkEvent>,
    token: String,
    told: Arc<Mutex<Vec<(String, bool)>>>,
}

impl Connection for Seated {
    fn publish_microphone(
        &self,
        _: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn AudioSink>) })
    }
    fn publish_camera(
        &self,
        _: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn VideoSink>) })
    }
    fn publish_share(
        &self,
        _: ShareProfile,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn VideoSink>) })
    }
    fn publish_share_audio(&self) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async { Ok(Arc::new(Nothing) as Arc<dyn AudioSink>) })
    }
    fn unpublish(&self, _: Source) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn set_muted(&self, muted: bool) {
        self.told.lock().unwrap().push((self.token.clone(), muted));
    }
    fn set_deafened(&self, _: bool) {}
    fn admit(&self, _: HashSet<SeatIdentity>) {}
    fn show(&self, _: &TrackKey, _: Option<(u32, u32)>) {}
    fn stats(&self) -> BoxFuture<'_, LinkSample> {
        Box::pin(async { LinkSample::default() })
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Devices and a room that need nothing of this computer.
pub fn hosts(room: Room) -> MakeHosts {
    Box::new(move |control| Hosts {
        control,
        transport: Arc::new(room.clone()),
        audio: Arc::new(ToneAudio::new(440.0)),
        camera: Arc::new(ColourCamera::new([255, 0, 0])),
        share: Arc::new(ColourScreen {
            bgr: [255, 0, 0],
            hz: 880.0,
            muted_system: Broken::default(),
        }),
        effects: Arc::new(NoEffects),
        processor: Arc::new(|| Box::new(Unprocessed)),
        transcriber: None,
    })
}

/// A call with these people in it. Mira's own row names the client that she is on.
#[must_use]
pub fn call(version: i64, people: &[(&str, i64)]) -> Value {
    let rows = people.iter().map(|(user, generation)| {
        let own = *user == "mira";
        json!({
            "user": user, "generation": generation, "identity": format!("x{user}{generation}"),
            "guest": null, "joinedAt": 0, "silenced": false,
            "media": {"muted": false, "deafened": false, "camera": false, "sharing": false},
            "client": own.then_some("this-app"),
            "rights": own.then(|| json!({"speak": true, "camera": true, "share": true})),
        })
    });
    json!({
        "id": "c1", "channel": "voice", "kind": "voice", "status": "active",
        "initiator": "theo", "version": version, "room": 1, "startedAt": 0, "ringing": [],
        "sharer": null, "participants": rows.collect::<Vec<_>>(), "aloneDeadline": null,
        "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null, "putOut": null,
        "codecs": ["vp8", "vp9", "h266"], "report": false, "serverNow": 1_000,
    })
}
