use std::{collections::HashSet, sync::Mutex};

use tokio::sync::mpsc::UnboundedSender;

use super::*;
use crate::{
    audio::Unprocessed,
    camera::NoEffects,
    control::CallStatus,
    quality::StreamStats,
    settings::BackgroundEffect,
    synthetic::{ColourCamera, ColourScreen, ToneAudio},
    video::{CameraEncoding, VideoSink},
};

const DECODES: [VideoCodec; 3] = [VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Av1];

/// A server with one call, "c1", between us and Ana.
#[derive(Default)]
struct Server {
    seat: Mutex<Generation>,
    refuse: Mutex<Option<Refusal>>,
    /// A join is never answered.
    silent: Mutex<bool>,
    log: Mutex<Vec<String>>,
    events: Mutex<Option<UnboundedSender<ServerEvent>>>,
}

impl Server {
    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }
    fn count(&self, line: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l == line)
            .count()
    }
    fn call(&self, version: u64) -> CallSnapshot {
        let row = |user: &str, generation, client: Option<&str>| Participant {
            user: user.into(),
            generation,
            client: client.map(Into::into),
            guest_name: None,
            joined_at: 0,
            media: MediaFlags::default(),
            decodes: Some(DECODES.to_vec()),
        };
        CallSnapshot {
            id: "c1".into(),
            channel: Some("general".into()),
            kind: CallKind::Voice,
            status: CallStatus::Active,
            version,
            room_generation: 1,
            started_at: 0,
            ringing: vec![],
            participants: vec![
                row("me", *self.seat.lock().unwrap(), Some("here")),
                row("ana", 1, None),
            ],
            alone_deadline: None,
            alone_timeout_seconds: None,
            ended_because: None,
            server_now: 1_000,
        }
    }
    fn grant(&self) -> Grant {
        Grant {
            url: "fake".into(),
            token: "t".into(),
            generation: *self.seat.lock().unwrap(),
            room_generation: 1,
            expires_at: u64::MAX,
            may_speak: true,
            may_use_camera: true,
            may_share: true,
        }
    }
    fn tell(&self, call: CallSnapshot) {
        let events = self.events.lock().unwrap();
        events
            .as_ref()
            .unwrap()
            .send(ServerEvent::Call(call))
            .unwrap();
    }
}

struct Control(Arc<Server>);

impl CallControl for Control {
    fn join(
        &self,
        _: JoinTarget,
        _: bool,
        decodes: Vec<VideoCodec>,
    ) -> BoxFuture<'static, Result<Joined, Refusal>> {
        let server = Arc::clone(&self.0);
        Box::pin(async move {
            assert_eq!(decodes, DECODES);
            server.note("join".into());
            if let Some(refusal) = server.refuse.lock().unwrap().clone() {
                return Err(refusal);
            }
            if *server.silent.lock().unwrap() {
                std::future::pending::<()>().await;
            }
            // Its own statement, or the lock is still held when `call` takes it.
            let generation = {
                let mut seat = server.seat.lock().unwrap();
                *seat += 1;
                *seat
            };
            Ok(Joined {
                call: server.call(1),
                generation,
                grant: server.grant(),
            })
        })
    }
    fn grant(&self, _: CallId, _: Generation) -> BoxFuture<'static, Result<Grant, Refusal>> {
        let server = Arc::clone(&self.0);
        Box::pin(async move {
            server.note("grant".into());
            match server.refuse.lock().unwrap().clone() {
                Some(refusal) => Err(refusal),
                None => Ok(server.grant()),
            }
        })
    }
    fn leave(&self, call: CallId, seat: Generation) -> BoxFuture<'static, ()> {
        let server = Arc::clone(&self.0);
        Box::pin(async move { server.note(format!("leave {call} {seat}")) })
    }
    fn end(&self, _: CallId) -> BoxFuture<'static, Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }
    fn decline(&self, _: CallId) -> BoxFuture<'static, Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }
    fn stay(&self, _: CallId, _: Generation) -> BoxFuture<'static, Result<(), Refusal>> {
        Box::pin(async { Ok(()) })
    }
    fn heartbeat(&self, _: CallId, _: Generation) -> BoxFuture<'static, Result<(), Refusal>> {
        self.0.note("heartbeat".into());
        Box::pin(async { Ok(()) })
    }
    fn media(&self, _: CallId, _: Generation, flags: MediaFlags) -> BoxFuture<'static, ()> {
        self.0.note(format!("media {flags:?}"));
        Box::pin(async {})
    }
    fn events(&self) -> mpsc::UnboundedReceiver<ServerEvent> {
        let (tell, events) = mpsc::unbounded_channel();
        *self.0.events.lock().unwrap() = Some(tell);
        events
    }
}

/// A room that records what is done to it.
#[derive(Default)]
struct Room {
    log: Mutex<Vec<String>>,
    media: Mutex<Option<Arc<dyn RemoteMedia>>>,
    events: Mutex<Option<UnboundedSender<LinkEvent>>>,
    refuse: Mutex<Option<TransportError>>,
    /// Connecting never ends, one way or the other.
    stall: Mutex<bool>,
    admitted: Mutex<HashSet<SeatIdentity>>,
    loss: Mutex<(u64, u64)>,
    pictures: Mutex<usize>,
    voice: Mutex<usize>,
}

impl Room {
    fn note(&self, line: impl Into<String>) {
        self.log.lock().unwrap().push(line.into());
    }
    fn count(&self, line: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l == line)
            .count()
    }
    fn event(&self, event: LinkEvent) {
        self.events
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(event)
            .unwrap();
    }
}

struct FakeTransport(Arc<Room>);
struct Joining(Arc<Room>);
struct Sink(Arc<Room>);

impl AudioSink for Sink {
    fn push(&self, frame: &[i16]) {
        if frame.iter().any(|sample| *sample != 0) {
            *self.0.voice.lock().unwrap() += 1;
        }
    }
}
impl VideoSink for Sink {
    fn push(&self, _: Picture<'_>) {
        *self.0.pictures.lock().unwrap() += 1;
    }
}

impl Transport for FakeTransport {
    fn decodes(&self) -> Vec<VideoCodec> {
        DECODES.to_vec()
    }
    fn connect(
        &self,
        _: Grant,
        media: Arc<dyn RemoteMedia>,
        events: UnboundedSender<LinkEvent>,
    ) -> BoxFuture<'static, Result<Arc<dyn Connection>, TransportError>> {
        let room = Arc::clone(&self.0);
        Box::pin(async move {
            room.note("connect");
            if let Some(error) = room.refuse.lock().unwrap().clone() {
                return Err(error);
            }
            if *room.stall.lock().unwrap() {
                std::future::pending::<()>().await;
            }
            *room.media.lock().unwrap() = Some(media);
            *room.events.lock().unwrap() = Some(events);
            Ok(Arc::new(Joining(room)) as Arc<dyn Connection>)
        })
    }
}

impl Joining {
    fn sink(&self, line: &str) -> Arc<Sink> {
        self.0.note(line);
        Arc::new(Sink(Arc::clone(&self.0)))
    }
}

impl Connection for Joining {
    fn publish_microphone(
        &self,
        muted: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        let sink = self.sink(if muted { "mic muted" } else { "mic" });
        Box::pin(async move { Ok(sink as Arc<dyn AudioSink>) })
    }
    fn publish_camera(
        &self,
        encoding: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        let sink = self.sink(&format!("camera {}", encoding.capture.bitrate));
        Box::pin(async move { Ok(sink as Arc<dyn VideoSink>) })
    }
    fn publish_share(
        &self,
        profile: ShareProfile,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        self.0.note(format!("codec {:?}", profile.codec));
        let sink = self.sink("share");
        Box::pin(async move { Ok(sink as Arc<dyn VideoSink>) })
    }
    fn publish_share_audio(&self) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        let sink = self.sink("share audio");
        Box::pin(async move { Ok(sink as Arc<dyn AudioSink>) })
    }
    fn unpublish(&self, source: Source) -> BoxFuture<'_, ()> {
        self.0.note(format!("unpublish {source:?}"));
        Box::pin(async {})
    }
    fn set_muted(&self, muted: bool) {
        self.0.note(format!("muted {muted}"));
    }
    fn set_deafened(&self, deafened: bool) {
        self.0.note(format!("deafened {deafened}"));
    }
    fn admit(&self, seats: HashSet<SeatIdentity>) {
        *self.0.admitted.lock().unwrap() = seats;
    }
    fn show(&self, _: &TrackKey, size: Option<(u32, u32)>) {
        self.0.note(format!("show {size:?}"));
    }
    fn stats(&self) -> BoxFuture<'_, LinkSample> {
        let (good, lost) = *self.0.loss.lock().unwrap();
        let mut log = self.0.log.lock().unwrap();
        log.push("stats".into());
        let samples = log.iter().filter(|line| *line == "stats").count() as u64;
        let sample = LinkSample {
            incoming: vec![StreamStats {
                id: "ana".into(),
                packets_received: good * samples,
                packets_lost: lost * samples,
            }],
            ..LinkSample::default()
        };
        Box::pin(async move { sample })
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.note("close");
        Box::pin(async {})
    }
}

struct Rig {
    engine: Engine,
    server: Arc<Server>,
    room: Arc<Room>,
    view: watch::Receiver<CallView>,
}

impl Rig {
    fn new(settings: Settings) -> Self {
        let server = Arc::new(Server::default());
        let room = Arc::new(Room::default());
        let hosts = Hosts {
            control: Arc::new(Control(Arc::clone(&server))),
            transport: Arc::new(FakeTransport(Arc::clone(&room))),
            audio: Arc::new(ToneAudio::new(440.0)),
            camera: Arc::new(ColourCamera::new([255, 0, 0])),
            share: Arc::new(ColourScreen {
                bgr: [255, 0, 0],
                hz: 880.0,
            }),
            effects: Arc::new(NoEffects),
            processor: Arc::new(|| Box::new(Unprocessed)),
        };
        let engine = Engine::start(hosts, "me".into(), "here".into(), settings, |_| {});
        let view = engine.view();
        Self {
            engine,
            server,
            room,
            view,
        }
    }

    async fn until(&mut self, what: &str, wanted: impl Fn(&CallView) -> bool) -> CallView {
        self.within(20, what, wanted).await
    }

    async fn within(
        &mut self,
        seconds: u64,
        what: &str,
        wanted: impl Fn(&CallView) -> bool,
    ) -> CallView {
        let wait = self.view.wait_for(|view| wanted(view));
        match tokio::time::timeout(Duration::from_secs(seconds), wait).await {
            Ok(view) => view.unwrap().clone(),
            Err(_) => panic!("{what} never happened: {:#?}", self.engine.view().borrow()),
        }
    }

    async fn seen(&self, what: &str, happened: impl Fn() -> bool) {
        for _ in 0..2_000 {
            if happened() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what} never happened: {:?}", self.room.log.lock().unwrap());
    }

    async fn join(&mut self) {
        self.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        self.until("joining", |view| view.phase == Phase::Live)
            .await;
    }
}

enum Clock {
    Real,
    /// Jumps ahead while everything waits.
    Paused,
}

/// Runs one test on a runtime and a thread of its own, for a minute at most. A
/// runtime can't be left while one of its threads is stuck, so a time limit
/// inside it would never be reported.
fn limited<T: Future<Output = ()>>(clock: Clock, test: impl FnOnce() -> T + Send + 'static) {
    let (tell, ended) = std::sync::mpsc::channel::<()>();
    let name = std::thread::current().name().unwrap_or("test").to_owned();
    let thread = std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            let _tell = tell;
            let runtime = match clock {
                Clock::Real => tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build(),
                Clock::Paused => tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .start_paused(true)
                    .build(),
            };
            runtime.unwrap().block_on(test());
        })
        .unwrap();
    // Nothing is sent. The channel closes when the thread is done.
    match ended.recv_timeout(Duration::from_secs(60)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("still running after a minute"),
        _ => {
            if let Err(panic) = thread.join() {
                std::panic::resume_unwind(panic);
            }
        }
    }
}

fn plain() -> Settings {
    let mut settings = Settings::default();
    settings.set_suppression(Suppression::Off);
    settings
}

fn ana() -> TrackKey {
    TrackKey {
        seat: SeatIdentity {
            user: "ana".into(),
            generation: 1,
        },
        source: Source::Camera,
    }
}

#[test]
fn a_call_from_joining_to_leaving() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.seen("speech", || *room.voice.lock().unwrap() > 0).await;
        assert_eq!(room.admitted.lock().unwrap().len(), 1);
        let view = rig.until("speaking", |view| {
            view.participants.iter().any(|p| p.is_self && p.speaking)
        });
        assert_eq!(view.await.participants.len(), 2);

        // Two panes, one engine: joining again does nothing.
        let other_pane = rig.engine.clone();
        other_pane.send(Command::Join(JoinTarget::Call("c1".into())));
        other_pane.send(Command::Leave);
        let view = rig.until("leaving", |view| view.phase == Phase::Idle).await;
        assert_eq!(view.notice, None);
        let server = Arc::clone(&rig.server);
        rig.seen("the seat freed", || server.count("leave c1 1") == 1)
            .await;
        assert_eq!(server.count("join"), 1);
        rig.seen("the room closed", || room.count("close") == 1)
            .await;
    });
}

#[test]
fn push_to_talk_and_mute_gate_what_is_sent() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(Settings {
            push_to_talk: true,
            ..plain()
        });
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.seen("publishing", || room.count("mic") == 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(*room.voice.lock().unwrap(), 0, "the key is up");
        rig.engine.send(Command::Talk(true));
        rig.until("transmitting", |view| view.transmitting).await;
        rig.seen("speech", || *room.voice.lock().unwrap() > 0).await;
        rig.engine.send(Command::Deafen(true));
        let view = rig.until("deafening", |view| view.media.deafened).await;
        assert!(view.media.muted && !view.transmitting);
        rig.engine.send(Command::Mute(false));
        let view = rig.until("unmuting", |view| view.transmitting).await;
        assert!(!view.media.deafened);
    });
}

#[test]
fn a_lost_room_comes_back_with_everything_that_was_on() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        rig.engine
            .send(Command::Show(TileKey::Remote(ana()), Some((640, 360))));
        let room = Arc::clone(&rig.room);
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        room.event(LinkEvent::Lost);
        rig.seen("publishing again", || {
            room.count("mic") == 2 && room.count("camera 1500000") == 2
        })
        .await;
        rig.until("coming back", |view| view.phase == Phase::Live)
            .await;
        assert_eq!(
            rig.server.count("grant"),
            1,
            "a new grant, not the old token"
        );
        assert_eq!(room.count("show Some((640, 360))"), 2);
    });
}

#[test]
fn removal_closes_the_devices_and_says_so() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        let room = Arc::clone(&rig.room);
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        room.event(LinkEvent::Removed);
        let view = rig.until("removal", |view| view.phase == Phase::Idle).await;
        assert_eq!(view.notice, Some(Notice::Removed));
        assert_eq!(view.media, MediaFlags::default());
        tokio::time::sleep(Duration::from_millis(200)).await;
        let sent = *room.pictures.lock().unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(*room.pictures.lock().unwrap(), sent, "the camera is off");
    });
}

#[test]
fn a_poor_link_gives_up_video_and_undo_restores_it() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        *rig.room.loss.lock().unwrap() = (80, 20);
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        let room = Arc::clone(&rig.room);
        rig.until("reducing", |view| view.reduction == Stage::Reduced)
            .await;
        rig.seen("a smaller camera", || room.count("camera 750000") == 1)
            .await;
        let view = rig
            .until("giving up", |view| view.reduction == Stage::AudioOnly)
            .await;
        assert!(!view.media.camera);
        assert_eq!(view.phase, Phase::Live, "voice goes on");
        rig.engine.send(Command::UndoReduction);
        let view = rig.until("undoing", |view| view.media.camera).await;
        assert_eq!(view.reduction, Stage::Full);
        rig.seen("the full camera", || room.count("camera 1500000") == 2)
            .await;
    });
}

#[test]
fn sharing_starts_stops_and_reports_what_went_wrong() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        let view = rig
            .until("sharing", |view| view.sharing_audio.is_some())
            .await;
        assert!(view.media.sharing);
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        rig.engine.send(Command::StopSharing);
        rig.engine.send(Command::Share(SourceId::Window(9)));
        let view = rig.until("failing", |view| !view.problems.is_empty()).await;
        assert_eq!(view.problems, [Problem::Share(ShareError::Gone)]);
        assert!(!view.media.sharing);
        let order: Vec<_> = room
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|line| *line == "share" || *line == "unpublish Share")
            .cloned()
            .collect();
        assert_eq!(order[..3], ["share", "unpublish Share", "share"]);
    });
}

#[test]
fn a_running_share_moves_to_vp8_for_someone_who_needs_it() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        let view = rig
            .until("sharing", |view| view.sharing_audio.is_some())
            .await;
        assert_eq!(view.sharing_codec, Some(VideoCodec::Vp9));

        // An old Safari joins, leaves, and nobody is interrupted again.
        let mut call = rig.server.call(2);
        let mut safari = call.participants[1].clone();
        safari.user = "sam".into();
        safari.decodes = Some(vec![VideoCodec::Vp8, VideoCodec::H264]);
        call.participants.push(safari);
        rig.server.tell(call);
        rig.until("moving", |view| view.sharing_codec == Some(VideoCodec::Vp8))
            .await;
        rig.server.tell(rig.server.call(3));
        rig.until("leaving", |view| view.participants.len() == 2)
            .await;
        rig.seen("the move", || room.count("codec Vp8") == 1).await;
        let before = *room.pictures.lock().unwrap();
        rig.seen("more pictures", || {
            *room.pictures.lock().unwrap() > before + 5
        })
        .await;
        assert_eq!(room.count("codec Vp9"), 1);
        assert_eq!(room.count("share audio"), 1, "the capture wasn't restarted");
        assert_eq!(room.count("unpublish Share"), 0);
    });
}

#[test]
fn a_background_that_cannot_run_keeps_the_camera_off() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(Settings {
            background_effect: BackgroundEffect::Blur,
            ..plain()
        });
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        let view = rig
            .until("the refusal", |view| !view.problems.is_empty())
            .await;
        assert_eq!(view.problems, [Problem::BackgroundUnavailable]);
        assert!(!view.media.camera);
        assert_eq!(*rig.room.pictures.lock().unwrap(), 0);
    });
}

#[test]
fn remote_pictures_reach_only_visible_tiles() {
    limited(Clock::Real, || async {
        struct Dot;
        impl DecodedPicture for Dot {
            fn size(&self) -> (u32, u32) {
                (1, 1)
            }
            fn write_bgra(&self, out: &mut [u8]) {
                out.fill(7);
            }
        }
        let mut rig = Rig::new(plain());
        rig.join().await;
        let media = rig.room.media.lock().unwrap().clone().unwrap();
        let tile = TileKey::Remote(ana());
        media.video(&ana(), &Dot);
        assert!(rig.engine.picture(&tile).is_none());
        rig.engine
            .send(Command::Show(tile.clone(), Some((320, 180))));
        let room = Arc::clone(&rig.room);
        rig.seen("showing", || room.count("show Some((320, 180))") == 1)
            .await;
        media.video(&ana(), &Dot);
        assert_eq!(rig.engine.picture(&tile).unwrap().data, [7; 4]);
        media.ended(&ana());
        assert!(rig.engine.picture(&tile).is_none());
    });
}

#[test]
fn a_takeover_elsewhere_ends_this_side() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let mut call = rig.server.call(2);
        call.participants[0].generation = 9;
        call.participants[0].client = Some("phone".into());
        rig.server.tell(call);
        let view = rig
            .until("the takeover", |view| view.notice.is_some())
            .await;
        assert_eq!(view.notice, Some(Notice::TakenOver));
        assert_eq!(view.other_device, Some("c1".into()));
        assert_eq!(rig.server.count("leave c1 1"), 0, "the seat isn't ours");
    });
}

#[test]
fn no_livekit_means_no_call_and_a_reason() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        *rig.server.refuse.lock().unwrap() = Some(Refusal::Unavailable);
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        let view = rig
            .until("the refusal", |view| view.refusal.is_some())
            .await;
        assert_eq!(view.refusal, Some(Refusal::Unavailable));
        assert_eq!(view.phase, Phase::Idle);
        assert_eq!(rig.room.count("connect"), 0);
    });
}

fn unreachable(view: &CallView) -> bool {
    matches!(
        view.problems[..],
        [Problem::Connection(TransportError::Unreachable(_))]
    )
}

// Waiting for a server that doesn't answer.

#[test]
fn an_attempt_that_never_ends_is_a_problem_and_is_tried_again() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        let room = Arc::clone(&rig.room);
        *room.stall.lock().unwrap() = true;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        let view = rig.within(25, "the problem", unreachable).await;
        assert_eq!(view.phase, Phase::Connecting, "it goes on trying");
        *room.stall.lock().unwrap() = false;
        let view = rig
            .within(60, "the retry", |view| view.phase == Phase::Live)
            .await;
        assert_eq!(view.problems, []);
        assert!(room.count("connect") >= 2);
        assert!(rig.server.count("grant") >= 1, "each retry has a new grant");
    });
}

#[test]
fn attempts_that_never_end_give_up_and_say_so() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.room.stall.lock().unwrap() = true;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        let view = rig
            .within(150, "giving up", |view| view.notice.is_some())
            .await;
        assert_eq!(view.notice, Some(Notice::ConnectionLost));
        assert_eq!(view.phase, Phase::Idle);
        assert_eq!(view.problems, [], "the notice says it all");
        assert!(rig.room.count("connect") >= 3);
        let server = Arc::clone(&rig.server);
        rig.seen("the seat freed", || server.count("leave c1 1") == 1)
            .await;
    });
}

#[test]
fn a_join_that_is_never_answered_ends_with_a_reason() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.server.silent.lock().unwrap() = true;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.until("asking", |view| view.phase == Phase::Joining)
            .await;
        let view = rig
            .within(25, "the reason", |view| view.refusal.is_some())
            .await;
        assert_eq!(view.refusal, Some(Refusal::Unreachable));
        assert_eq!(view.phase, Phase::Idle);
    });
}
