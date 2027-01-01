use std::{collections::HashSet, sync::Mutex};

use futures_util::StreamExt;
use tokio::{io::DuplexStream, sync::mpsc::UnboundedSender};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use super::*;
use crate::{
    audio::{Unprocessed, device::Broken},
    camera::NoEffects,
    control::{AudioTicket, CallStatus, PutOutBecause},
    quality::StreamStats,
    session::TranscriptNotice,
    settings::BackgroundEffect,
    share::{Permission, ShareSink, ShareSource},
    synthetic::{ColourCamera, ColourScreen, ToneAudio},
    transcriber::stand_in,
    video::{
        CameraEncoding, VideoSink,
        blur::{MASK_SIZE, Segmenter},
    },
};

const DECODES: [VideoCodec; 3] = [VideoCodec::Vp8, VideoCodec::Vp9, VideoCodec::Av1];

/// As the server makes them: nobody can read an account out of it.
fn identity(user: &str, generation: Generation) -> SeatIdentity {
    SeatIdentity(format!("r{}{generation}", user.len()))
}

/// A server with one call, "c1", between us and Ana.
#[derive(Default)]
struct Server {
    seat: Mutex<Generation>,
    refuse: Mutex<Option<Refusal>>,
    /// A join is never answered.
    silent: Mutex<bool>,
    /// A join is answered after a second.
    slow: Mutex<bool>,
    transcript: Mutex<Option<TranscriptId>>,
    /// How often the call has moved to a new room.
    moves: Mutex<u64>,
    /// The call is one with pictures.
    video: Mutex<bool>,
    /// The server knows that our voice stays out.
    out: Mutex<bool>,
    /// How many choices about that still fail.
    lost: Mutex<u32>,
    /// How many reports about our media still fail.
    deaf: Mutex<u32>,
    /// The same for our shares.
    blind: Mutex<u32>,
    /// What it says to our shares, if it doesn't take them.
    rival: Mutex<Option<Result<bool, Refusal>>>,
    /// It takes the next one, or the next report about our media, and answers only after this.
    late: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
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
            identity: identity(user, generation),
            client: client.map(Into::into),
            guest: None,
            joined_at: 0,
            media: MediaFlags::default(),
            silenced: false,
            rights: None,
            share: None,
        };
        CallSnapshot {
            id: "c1".into(),
            channel: Some("general".into()),
            kind: match *self.video.lock().unwrap() {
                true => CallKind::Video,
                false => CallKind::Voice,
            },
            status: CallStatus::Active,
            version,
            room_generation: 1 + *self.moves.lock().unwrap(),
            started_at: 0,
            ringing: vec![],
            participants: vec![
                row("me", *self.seat.lock().unwrap(), Some("here")),
                row("ana", 1, None),
            ],
            sharer: None,
            alone_deadline: None,
            alone_timeout_seconds: None,
            ended_because: None,
            transcript: self.transcript.lock().unwrap().clone(),
            put_out: None,
            codecs: DECODES.to_vec(),
            report: false,
            server_now: 1_000,
        }
    }
    fn grant(&self) -> Grant {
        Grant {
            url: "fake".into(),
            token: "t".into(),
            generation: *self.seat.lock().unwrap(),
            room_generation: 1 + *self.moves.lock().unwrap(),
            expires_at: u64::MAX,
            rights: Rights::ALL,
            relays: vec![],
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
            if *server.slow.lock().unwrap() {
                tokio::time::sleep(Duration::from_secs(1)).await;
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
    fn connected(&self, _: CallId, _: Generation) -> BoxFuture<'static, Result<(), Refusal>> {
        self.0.note("connected".into());
        Box::pin(async { Ok(()) })
    }
    fn media(
        &self,
        _: CallId,
        _: Generation,
        news: MediaNews,
    ) -> BoxFuture<'static, Result<(), Refusal>> {
        let mut deaf = self.0.deaf.lock().unwrap();
        if *deaf > 0 {
            *deaf -= 1;
            return Box::pin(async { Err(Refusal::Unreachable) });
        }
        self.0.note(format!("muted {}", news.muted));
        let late = self.0.late.lock().unwrap().take();
        Box::pin(async move {
            if let Some(late) = late {
                let _ = late.await;
            }
            Ok(())
        })
    }
    fn share(
        &self,
        _: CallId,
        _: Generation,
        share: ShareId,
        on: bool,
    ) -> BoxFuture<'static, Result<bool, Refusal>> {
        let mut blind = self.0.blind.lock().unwrap();
        if *blind > 0 {
            *blind -= 1;
            return Box::pin(async { Err(Refusal::Unreachable) });
        }
        self.0.note(format!("{share} {on}"));
        let rival = self.0.rival.lock().unwrap().clone();
        let late = self.0.late.lock().unwrap().take();
        Box::pin(async move {
            if let Some(late) = late {
                let _ = late.await;
            }
            rival.unwrap_or(Ok(on))
        })
    }
    fn audio_ticket(
        &self,
        transcript: TranscriptId,
    ) -> BoxFuture<'static, Result<AudioTicket, Refusal>> {
        self.0.note(format!("ticket {transcript}"));
        let answer = match *self.0.out.lock().unwrap() {
            true => Err(Refusal::Forbidden),
            false => Ok(AudioTicket {
                url: stand_in::URL.into(),
                token: "ticket".into(),
            }),
        };
        Box::pin(async { answer })
    }
    fn opt_out(&self, _: TranscriptId, out: bool) -> BoxFuture<'static, Result<(), Refusal>> {
        let mut lost = self.0.lost.lock().unwrap();
        if *lost > 0 {
            *lost -= 1;
            return Box::pin(async { Err(Refusal::Unreachable) });
        }
        *self.0.out.lock().unwrap() = out;
        self.0.note(format!("out {out}"));
        Box::pin(async { Ok(()) })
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
    /// The system records by itself, as on a phone.
    records: Mutex<bool>,
    /// Publishing the camera takes until this is over.
    slow_camera: Mutex<bool>,
    /// How many times it still refuses the microphone.
    mute: Mutex<u32>,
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
    /// Whether the microphone's track was last told to stop, and how often it was
    /// published.
    fn microphone(&self) -> (Option<bool>, usize) {
        let log = self.log.lock().unwrap();
        let told = |line: &String| line.strip_prefix("muted ").map(|muted| muted == "true");
        let opened = log.iter().filter(|line| line.starts_with("mic")).count();
        (log.iter().rev().find_map(told), opened)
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
    fn records(&self) -> bool {
        *self.0.records.lock().unwrap()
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
        let mut refusals = self.0.mute.lock().unwrap();
        if *refusals > 0 {
            *refusals -= 1;
            return Box::pin(async { Err(TransportError::Unreachable("no".into())) });
        }
        let sink = self.sink(if muted { "mic muted" } else { "mic" });
        Box::pin(async move { Ok(sink as Arc<dyn AudioSink>) })
    }
    fn publish_camera(
        &self,
        encoding: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        let sink = self.sink(&format!("camera {}", encoding.capture.bitrate));
        let room = Arc::clone(&self.0);
        Box::pin(async move {
            while *room.slow_camera.lock().unwrap() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok(sink as Arc<dyn VideoSink>)
        })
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
    fn hush(&self, seats: HashSet<SeatIdentity>) {
        self.0.note(format!("hush {}", seats.len()));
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

/// Screens whose pictures come, and whose sound begins, when the test says so.
#[derive(Default)]
struct Screens {
    /// The system asks once a capture has begun, as on Wayland.
    asks: bool,
    /// Where each capture sends, in the order in which they began.
    captures: Mutex<Vec<ShareSink>>,
    running: Arc<Mutex<usize>>,
    /// The sound takes until this is over.
    slow_sound: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    sounds: Mutex<usize>,
}

struct Runs(Arc<Mutex<usize>>);

impl Drop for Runs {
    fn drop(&mut self) {
        *self.0.lock().unwrap() -= 1;
    }
}

impl Screens {
    fn asking() -> Arc<Self> {
        Arc::new(Self {
            asks: true,
            ..Self::default()
        })
    }
    fn begun(&self) -> usize {
        self.captures.lock().unwrap().len()
    }
    fn running(&self) -> usize {
        *self.running.lock().unwrap()
    }
    fn sounds(&self) -> usize {
        *self.sounds.lock().unwrap()
    }
    fn says(&self, capture: usize, event: ShareEvent<'_>) {
        let mut all = self.captures.lock().unwrap();
        (all[capture])(event);
    }
    fn picture(&self, capture: usize) {
        self.says(
            capture,
            ShareEvent::Picture(Picture::Bgra {
                width: 2,
                height: 2,
                stride: 8,
                data: &[200; 16],
            }),
        );
    }
}

impl ShareHost for Screens {
    fn permission(&self, _: bool) -> Permission {
        Permission::AskedEachTime
    }
    fn open_settings(&self) -> Result<(), ShareError> {
        Ok(())
    }
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![])
    }
    fn asks_while_starting(&self) -> bool {
        self.asks
    }
    fn start(&self, _: SourceId, _: ShareProfile, sink: ShareSink) -> Result<Capture, ShareError> {
        self.captures.lock().unwrap().push(sink);
        *self.running.lock().unwrap() += 1;
        Ok(Box::new(Runs(Arc::clone(&self.running))))
    }
    fn system_audio(&self) -> SystemAudio {
        SystemAudio::WithCall
    }
    fn start_audio(&self, _: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        *self.sounds.lock().unwrap() += 1;
        // Its own statement, or the lock is held while this waits.
        let slow = self.slow_sound.lock().unwrap().take();
        if let Some(slow) = slow {
            let _ = slow.recv();
        }
        Ok(SystemSound {
            kind: SystemAudio::WithCall,
            broken: Broken::default(),
            keep: Box::new(()),
        })
    }
}

struct Rig {
    engine: Engine,
    server: Arc<Server>,
    room: Arc<Room>,
    /// Set to pull the camera's plug, and to take the sound output away.
    unplugged: Broken,
    muted_system: Broken,
    /// Calls that reach the transcriber.
    dictations: mpsc::UnboundedReceiver<DuplexStream>,
    view: watch::Receiver<CallView>,
}

impl Rig {
    fn new(settings: Settings) -> Self {
        Self::with(settings, Arc::new(NoEffects))
    }

    fn with(settings: Settings, effects: Arc<dyn EffectProvider>) -> Self {
        Self::changed(settings, |hosts| Hosts { effects, ..hosts })
    }

    fn sharing(settings: Settings, screens: &Arc<Screens>) -> Self {
        let share = Arc::clone(screens) as Arc<dyn ShareHost>;
        Self::changed(settings, |hosts| Hosts { share, ..hosts })
    }

    fn changed(settings: Settings, change: impl FnOnce(Hosts) -> Hosts) -> Self {
        let server = Arc::new(Server::default());
        let room = Arc::new(Room::default());
        let camera = ColourCamera::new([255, 0, 0]);
        let unplugged = camera.unplugged.clone();
        let muted_system = Broken::default();
        let (dial, dictations) = stand_in::wire();
        let hosts = Hosts {
            control: Arc::new(Control(Arc::clone(&server))),
            transport: Arc::new(FakeTransport(Arc::clone(&room))),
            audio: Arc::new(ToneAudio::new(440.0)),
            camera: Arc::new(camera),
            share: Arc::new(ColourScreen {
                bgr: [255, 0, 0],
                hz: 880.0,
                muted_system: muted_system.clone(),
            }),
            effects: Arc::new(NoEffects),
            processor: Arc::new(|| Box::new(Unprocessed)),
            transcriber: Some(dial),
        };
        let engine = Engine::start(change(hosts), "me".into(), "here".into(), settings, |_| {});
        let view = engine.view();
        Self {
            engine,
            server,
            room,
            unplugged,
            muted_system,
            dictations,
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
        self.until("joining", |view| view.phase == Phase::Connected)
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
        seat: identity("ana", 1),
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
        assert!(room.admitted.lock().unwrap().contains(&identity("ana", 1)));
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
fn what_someone_chooses_while_joining_counts() {
    limited(Clock::Paused, || async {
        // The server hasn't answered the first command when the second one comes.
        let join = || Command::Join(JoinTarget::Call("c1".into()));
        let connected = |view: &CallView| view.phase == Phase::Connected;

        let mut rig = Rig::new(plain());
        rig.engine.send(join());
        rig.engine.send(Command::Mute(true));
        rig.engine.send(join());
        let view = rig.until("coming in muted", connected).await;
        assert!(view.media.muted && !view.transmitting);

        // It was for that call only.
        rig.engine.send(Command::Leave);
        rig.until("leaving", |view| view.phase == Phase::Idle).await;
        rig.engine.send(join());
        let view = rig.until("coming again", connected).await;
        assert!(!view.media.muted);

        let mut rig = Rig::new(Settings {
            join_muted: true,
            ..plain()
        });
        rig.engine.send(join());
        rig.engine.send(Command::Mute(false));
        let view = rig.until("coming in heard", connected).await;
        assert!(!view.media.muted);

        let mut rig = Rig::new(plain());
        rig.engine.send(join());
        rig.engine.send(Command::Deafen(true));
        let view = rig.until("coming in deafened", connected).await;
        assert!(view.media.muted && view.media.deafened);

        // Turning the sound on again doesn't turn the microphone on.
        let mut rig = Rig::new(Settings {
            join_muted: true,
            ..plain()
        });
        rig.engine.send(join());
        rig.engine.send(Command::Deafen(false));
        let view = rig.until("coming in muted", connected).await;
        assert!(view.media.muted && !view.media.deafened);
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
fn a_key_that_stays_down_is_not_down_in_the_next_call() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(Settings {
            push_to_talk: true,
            ..plain()
        });
        rig.join().await;
        rig.engine.send(Command::Talk(true));
        rig.until("transmitting", |view| view.transmitting).await;
        // Somebody takes the right to speak away, and gives it back.
        for (version, speak) in [(2, false), (3, true)] {
            let mut call = rig.server.call(version);
            call.participants[0].rights = Some(Rights {
                speak,
                ..Rights::ALL
            });
            rig.server.tell(call);
            rig.until("the right", |view| view.problems.is_empty() == speak)
                .await;
        }
        rig.engine.send(Command::Mute(false));
        let view = rig.until("unmuting", |view| !view.media.muted).await;
        assert!(!view.transmitting, "they press it again first");

        rig.engine.send(Command::Talk(true));
        rig.until("transmitting again", |view| view.transmitting)
            .await;
        rig.room.event(LinkEvent::Removed);
        rig.until("the end", |view| view.phase == Phase::Idle).await;
        rig.join().await;
        assert!(!rig.view.borrow().transmitting);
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
        rig.until("coming back", |view| view.phase == Phase::Connected)
            .await;
        assert_eq!(
            rig.server.count("grant"),
            2,
            "a new grant, not the old token"
        );
        assert_eq!(room.count("show Some((640, 360))"), 2);
    });
}

#[test]
fn a_call_that_moves_leaves_nothing_for_whoever_is_shut_out() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Camera(true));
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        rig.seen("everything arriving", || {
            *room.voice.lock().unwrap() > 0 && *room.pictures.lock().unwrap() > 0
        })
        .await;

        // The new room can't be reached yet, which is no reason to stay in the old one.
        *room.refuse.lock().unwrap() = Some(TransportError::Unreachable("not yet".into()));
        *rig.server.moves.lock().unwrap() = 1;
        rig.server.tell(rig.server.call(2));
        let view = rig
            .until("leaving the old room", |view| {
                view.phase == Phase::Restarting
            })
            .await;
        assert!(!view.media.sharing && view.media.camera && !view.media.muted);
        let why = Problem::Share(ShareError::Disconnected);
        assert!(view.problems.contains(&why), "{:?}", view.problems);
        assert_eq!(room.microphone().0, Some(true), "before it is closed");
        // What was on its way.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let sent = || (*room.voice.lock().unwrap(), *room.pictures.lock().unwrap());
        let before = sent();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(sent(), before, "somebody else is still in there");
        assert_eq!(room.count("close"), 1);

        *room.refuse.lock().unwrap() = None;
        rig.until("the new room", |view| view.phase == Phase::Connected)
            .await;
        rig.seen("what was on", || {
            room.count("mic") == 2 && room.count("camera 1500000") == 2
        })
        .await;
        rig.seen("sound and pictures", || {
            let now = sent();
            now.0 > before.0 && now.1 > before.1
        })
        .await;
        assert_eq!(room.count("share"), 1, "nobody asked for it again");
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
        assert_eq!(view.phase, Phase::Connected, "voice goes on");
        rig.engine.send(Command::UndoReduction);
        let view = rig.until("undoing", |view| view.media.camera).await;
        assert_eq!(view.reduction, Stage::Full);
        rig.seen("the full camera", || room.count("camera 1500000") == 2)
            .await;
    });
}

#[test]
fn a_workspace_can_keep_the_engine_from_reducing_video() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        *rig.room.loss.lock().unwrap() = (80, 20);
        rig.join().await;
        rig.engine.send(Command::ReduceVideo(false));
        rig.engine.send(Command::Camera(true));
        rig.until("a poor link", |view| view.quality == Some(Quality::Poor))
            .await;
        // Long enough for one step, which takes three samples.
        tokio::time::sleep(Duration::from_millis(3 * SAMPLE_MS + 1_000)).await;
        let view = rig.until("the camera", |view| view.media.camera).await;
        assert_eq!(view.reduction, Stage::Full);
        rig.engine.send(Command::ReduceVideo(true));
        rig.until("reducing", |view| view.reduction == Stage::Reduced)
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
            .until("sharing", |view| view.sharing_sound.is_some())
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

/// What the others would notice of a share of ours.
fn is_secret(rig: &Rig, screens: &Screens) -> bool {
    let (room, server) = (&rig.room, &rig.server);
    let claims = server.log.lock().unwrap();
    !rig.view.borrow().media.sharing
        && !claims.iter().any(|line| line.starts_with("share-"))
        && room.count("share") + room.count("share audio") == 0
        && *room.pictures.lock().unwrap() == 0
        && screens.sounds() == 0
}

#[test]
fn nobody_notices_a_share_before_the_system_has_its_answer() {
    limited(Clock::Real, || async {
        let screens = Screens::asking();
        let mut rig = Rig::sharing(plain(), &screens);
        rig.join().await;
        let server = Arc::clone(&rig.server);
        server.tell(shared(&server, 2, None, Some("ana")));
        rig.engine.send(Command::Share(SourceId::SystemPicker));
        rig.seen("the question", || screens.begun() == 1).await;
        // They look around for a while.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(is_secret(&rig, &screens), "Ana's share is cut off");

        // They have chosen.
        screens.picture(0);
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        rig.seen("the claim", || server.count("share-1 true") == 1)
            .await;
        let room = Arc::clone(&rig.room);
        rig.seen("pictures", || {
            screens.picture(0);
            *room.pictures.lock().unwrap() > 0
        })
        .await;
        assert_eq!((screens.begun(), screens.sounds()), (1, 1));
        rig.engine.send(Command::StopSharing);
        rig.seen("the end", || screens.running() == 0).await;
        rig.seen("its end at the server", || {
            server.count("share-1 false") == 1
        })
        .await;
    });
}

#[test]
fn whoever_closes_the_question_of_the_system_has_shared_nothing() {
    limited(Clock::Real, || async {
        let ways: [fn(&Rig, &Screens); 3] = [
            |_, screens| screens.says(0, ShareEvent::Ended(ShareError::Cancelled)),
            |rig, _| rig.engine.send(Command::StopSharing),
            |rig, _| rig.engine.send(Command::Leave),
        ];
        for goes in ways {
            let screens = Screens::asking();
            let mut rig = Rig::sharing(plain(), &screens);
            rig.join().await;
            rig.engine.send(Command::Share(SourceId::SystemPicker));
            rig.seen("the question", || screens.running() == 1).await;
            goes(&rig, &screens);
            rig.seen("its end", || screens.running() == 0).await;
            // A yes that comes too late.
            screens.picture(0);
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(is_secret(&rig, &screens));
            assert!(rig.view.borrow().problems.is_empty());
        }
    });
}

#[test]
fn a_share_through_the_system_goes_without_sound_if_they_say_so() {
    limited(Clock::Real, || async {
        let screens = Screens::asking();
        let mut rig = Rig::sharing(
            Settings {
                stream_audio: false,
                ..plain()
            },
            &screens,
        );
        rig.join().await;
        rig.engine.send(Command::Share(SourceId::SystemPicker));
        rig.seen("the question", || screens.begun() == 1).await;
        screens.picture(0);
        rig.until("sharing", |view| view.media.sharing).await;
        let room = Arc::clone(&rig.room);
        rig.seen("pictures", || {
            screens.picture(0);
            *room.pictures.lock().unwrap() > 0
        })
        .await;
        assert_eq!((room.count("share audio"), screens.sounds()), (0, 0));
    });
}

/// The wrong window, and its sound takes seconds to begin.
#[test]
fn a_share_that_was_stopped_shows_nothing_in_the_next_one() {
    limited(Clock::Real, || async {
        let screens = Arc::new(Screens::default());
        let (_begins, slow) = std::sync::mpsc::channel();
        *screens.slow_sound.lock().unwrap() = Some(slow);
        let mut rig = Rig::sharing(plain(), &screens);
        rig.join().await;
        let room = Arc::clone(&rig.room);
        let pictures = || *room.pictures.lock().unwrap();
        let show = Command::Show(TileKey::OwnShare, Some((320, 180)));
        rig.engine.send(show);
        let engine = rig.engine.clone();
        let own = || engine.picture(&TileKey::OwnShare);

        rig.engine.send(Command::Share(SourceId::Window(1)));
        rig.seen("its sound beginning", || screens.sounds() == 1)
            .await;
        screens.picture(0);
        assert_eq!(pictures(), 1);
        assert!(own().is_some());
        rig.engine.send(Command::StopSharing);
        // The sound still hasn't begun, and nobody waits for that.
        rig.seen("the end of the capture", || screens.running() == 0)
            .await;
        rig.engine.send(Command::Share(SourceId::Window(2)));
        rig.seen("the next one", || screens.begun() == 2).await;

        // What the system still had of the first window.
        screens.picture(0);
        assert_eq!(pictures(), 1, "the others see the wrong window");
        assert!(own().is_none(), "and so do they themselves");
        screens.says(0, ShareEvent::Ended(ShareError::Gone));
        screens.picture(1);
        assert_eq!(pictures(), 2);
        assert!(own().is_some());
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        assert!(rig.view.borrow().media.sharing);
    });
}

#[test]
fn what_was_asked_in_one_call_counts_in_no_other() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let only = |call: &str, command| Command::In(call.into(), Box::new(command));
        rig.engine.send(only("c0", Command::Camera(true)));
        rig.engine
            .send(only("c0", Command::Share(SourceId::Screen(1))));
        rig.engine.send(only("c1", Command::Mute(true)));
        let view = rig.until("muting", |view| view.media.muted).await;
        assert!(!view.media.camera && !view.media.sharing);
        assert_eq!(rig.room.count("share"), 0);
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
            .until("sharing", |view| view.sharing_sound.is_some())
            .await;
        assert_eq!(view.sharing_codec, Some(VideoCodec::Vp9));

        // An old Safari joins, leaves, and nobody is interrupted again.
        let mut call = rig.server.call(2);
        let mut safari = call.participants[1].clone();
        safari.user = "sam".into();
        safari.identity = SeatIdentity("another".into());
        call.codecs = vec![VideoCodec::Vp8];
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
fn whoever_hid_their_room_shows_it_only_after_a_yes() {
    limited(Clock::Real, || async {
        let left = Settings {
            join_with_camera: true,
            ..plain()
        };
        // Without an effect, the camera goes on by itself for whoever chose that, in every call.
        for video in [true, false] {
            let mut rig = Rig::new(left.clone());
            *rig.server.video.lock().unwrap() = video;
            rig.join().await;
            rig.until("the camera", |view| view.media.camera).await;
        }
        // Nobody else is seen, and least of all in a video call. Nor whoever said so just now.
        for (settings, says) in [(plain(), None), (left.clone(), Some(false))] {
            let mut rig = Rig::new(settings);
            *rig.server.video.lock().unwrap() = true;
            let target = JoinTarget::Call("c1".into());
            rig.engine.send(Command::Join(target));
            if let Some(on) = says {
                rig.engine.send(Command::Camera(on));
            }
            rig.until("joining", |view| view.phase == Phase::Connected)
                .await;
            rig.engine.send(Command::Mute(true));
            let view = rig.until("muting", |view| view.media.muted).await;
            assert!(!view.media.camera, "{says:?}");
            assert_eq!(*rig.room.pictures.lock().unwrap(), 0);
        }

        let hidden = Settings {
            background_effect: BackgroundEffect::Blur,
            ..left
        };
        let agreed = Settings {
            background_shown: true,
            ..hidden.clone()
        };
        for settings in [hidden, agreed.clone()] {
            let mut rig = Rig::new(settings);
            *rig.server.video.lock().unwrap() = true;
            rig.join().await;
            rig.engine.send(Command::Mute(true));
            let view = rig.until("muting", |view| view.media.muted).await;
            assert!(!view.media.camera, "not by itself, also after a yes");
            assert_eq!(view.problems, []);
        }

        let mut rig = Rig::new(plain());
        let room = Arc::clone(&rig.room);
        rig.join().await;
        rig.engine.send(Command::Settings(Box::new(agreed)));
        rig.engine.send(Command::Camera(true));
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        assert_eq!(rig.view.borrow().problems, []);
    });
}

/// Needs so long for each picture, and says that nobody is there.
struct Slow(Duration);

impl EffectProvider for Slow {
    fn segmenter(&self) -> Option<Box<dyn Segmenter>> {
        struct Waits(Duration);
        impl Segmenter for Waits {
            fn segment(&mut self, _: &[u8], _: Duration, mask: &mut [u8; MASK_SIZE]) -> bool {
                std::thread::sleep(self.0);
                mask.fill(0);
                true
            }
        }
        Some(Box::new(Waits(self.0)))
    }
    fn image(&self, _: &str) -> Option<I420Frame> {
        None
    }
}

#[test]
fn a_computer_that_cannot_keep_up_turns_the_camera_off() {
    limited(Clock::Real, || async {
        let blurred = Settings {
            background_effect: BackgroundEffect::Blur,
            // Not even for whoever once said that their room may be seen.
            background_shown: true,
            ..plain()
        };
        let mut rig = Rig::with(blurred, Arc::new(Slow(Duration::from_millis(250))));
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        rig.until("the camera", |view| view.media.camera).await;
        let view = rig
            .until("giving up", |view| !view.problems.is_empty())
            .await;
        assert_eq!(view.problems, [Problem::BackgroundTooSlow]);
        assert!(!view.media.camera);
        // Another try is allowed, and it has its cover too.
        rig.engine.send(Command::Camera(true));
        let view = rig.until("a new try", |view| view.media.camera).await;
        assert!(!view.problems.contains(&Problem::BackgroundUnavailable));
        rig.engine.send(Command::Camera(false));
        rig.until("the end", |view| !view.media.camera).await;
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
        assert_eq!(view.notice, Some(Notice::Displaced));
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
            .within(60, "the retry", |view| view.phase == Phase::Connected)
            .await;
        assert_eq!(view.problems, []);
        assert!(room.count("connect") >= 2);
        assert!(rig.server.count("grant") >= 2, "each retry has a new grant");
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
        assert_eq!(view.notice, Some(Notice::Lost));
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

#[test]
fn a_moderator_takes_the_microphone_and_gives_it_back() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.seen("speech", || *room.voice.lock().unwrap() > 0).await;
        let silenced = |server: &Server, version, silenced| {
            let mut call = server.call(version);
            call.participants[0].silenced = silenced;
            call.participants[0].rights = Some(Rights {
                speak: !silenced,
                ..Rights::ALL
            });
            call
        };
        rig.server.tell(silenced(&rig.server, 2, true));
        let refused = Problem::NotPermitted(Source::Microphone);
        let view = rig
            .until("silence", |view| view.problems.contains(&refused))
            .await;
        assert!(view.media.muted && !view.transmitting);
        rig.seen("it leaving the room", || {
            room.count("unpublish Microphone") == 1
        })
        .await;
        rig.engine.send(Command::Mute(false));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.view.borrow().media.muted, "nobody can undo it alone");

        rig.server.tell(silenced(&rig.server, 3, false));
        let view = rig.until("mercy", |view| view.problems.is_empty()).await;
        assert!(view.media.muted, "only its owner turns it on");
        rig.seen("sending again", || room.count("mic muted") == 1)
            .await;
        rig.engine.send(Command::Mute(false));
        rig.until("speaking up", |view| view.transmitting).await;
    });
}

/// The call as the server has it, once it knows our share with this name.
fn shared(server: &Server, version: u64, own: Option<&str>, sharer: Option<&str>) -> CallSnapshot {
    let mut call = server.call(version);
    call.participants[0].share = own.map(Into::into);
    call.sharer = sharer.map(Into::into);
    call
}

fn is_replaced(view: &CallView) -> bool {
    !view.media.sharing && view.problems == [Problem::Share(ShareError::Replaced)]
}

#[test]
fn the_newest_share_wins() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        // Ana shares when we start, which is no reason to stop.
        server.tell(shared(&server, 2, None, Some("ana")));
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        rig.seen("the claim", || server.count("share-1 true") == 1)
            .await;
        server.tell(shared(&server, 3, None, Some("ana")));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.view.borrow().media.sharing);
        server.tell(shared(&server, 4, Some("share-1"), Some("me")));
        server.tell(shared(&server, 5, Some("share-1"), Some("ana")));
        rig.until("losing it", is_replaced).await;
    });
}

#[test]
fn a_share_ends_even_if_nobody_saw_that_it_was_replaced() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        // The server has it, and we haven't heard so. Muting is about something else.
        rig.seen("the claim", || server.count("share-1 true") == 1)
            .await;
        rig.engine.send(Command::Mute(true));
        rig.seen("the news", || server.count("muted true") == 1)
            .await;
        // Ana began a moment later, and the state in between never came.
        server.tell(shared(&server, 2, Some("share-1"), Some("ana")));
        rig.until("the end", is_replaced).await;
        assert_eq!(server.count("share-1 true"), 1, "it took the screen back");

        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing again", |view| view.sharing_sound.is_some())
            .await;
        rig.seen("the second claim", || server.count("share-3 true") == 1)
            .await;
        // This is still about the first one.
        server.tell(shared(&server, 3, Some("share-1"), Some("ana")));
        rig.until("the late news", |view| {
            let call = view.call.as_ref();
            call.is_some_and(|call| call.version == 3)
        })
        .await;
        assert!(rig.view.borrow().media.sharing);
        // Ana has shared and stopped, and all that comes is that nobody shares.
        server.tell(shared(&server, 4, Some("share-3"), None));
        rig.until("the other end", is_replaced).await;
    });
}

#[test]
fn a_share_that_the_server_never_heard_of_hides_nothing_about_the_next() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        // The first one doesn't get through, and they stop and start again meanwhile.
        *server.blind.lock().unwrap() = 1;
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.seen("the outage", || *server.blind.lock().unwrap() == 0)
            .await;
        rig.engine.send(Command::StopSharing);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.seen("the second one", || server.count("share-3 true") == 1)
            .await;
        assert_eq!(server.count("share-1 true"), 0);
        // Somebody else replaces it at once.
        server.tell(shared(&server, 2, Some("share-3"), Some("ana")));
        rig.until("the end", is_replaced).await;
    });
}

#[test]
fn the_end_of_a_share_is_said_even_if_the_next_one_came_and_went_meanwhile() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        let (answer, late) = tokio::sync::oneshot::channel();
        *server.late.lock().unwrap() = Some(late);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.seen("the first one", || server.count("share-1 true") == 1)
            .await;
        // The server has it, and its answer is still on the way.
        rig.engine.send(Command::StopSharing);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.engine.send(Command::StopSharing);
        rig.engine.send(Command::Mute(true));
        rig.until("all of that", |view| view.media.muted).await;
        answer.send(()).unwrap();
        // Everybody would see the first one for as long as the call lasts.
        rig.seen("its end", || server.count("share-1 false") == 1)
            .await;
        assert_eq!(server.count("share-3 true"), 0);
        // The next one has an end of its own.
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.seen("another one", || server.count("share-5 true") == 1)
            .await;
        rig.engine.send(Command::StopSharing);
        rig.seen("the end of that", || server.count("share-5 false") == 1)
            .await;
    });
}

/// The server puts it off, or the connection is gone. The older one is still on its way then.
#[test]
fn a_report_waits_for_the_answer_to_the_one_before_however_long_that_takes() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        rig.engine.send(Command::Mute(true));
        rig.seen("the first one", || server.count("muted true") == 1)
            .await;
        let (answer, late) = tokio::sync::oneshot::channel();
        *server.late.lock().unwrap() = Some(late);
        rig.engine.send(Command::Mute(false));
        rig.seen("the late one", || server.late.lock().unwrap().is_none())
            .await;
        rig.engine.send(Command::Mute(true));
        rig.until("muting", |view| view.media.muted).await;
        tokio::time::sleep(3 * ATTEMPT).await;
        assert_eq!(server.count("muted true"), 1, "it can overtake the other");
        answer.send(()).unwrap();
        rig.seen("the last one", || server.count("muted true") == 2)
            .await;
    });
}

#[test]
fn a_share_that_the_server_does_not_take_stops_here_too() {
    limited(Clock::Real, || async {
        for (answer, problem) in [
            (Ok(false), Problem::Share(ShareError::Replaced)),
            (
                Err(Refusal::Forbidden),
                Problem::NotPermitted(Source::Share),
            ),
        ] {
            let mut rig = Rig::new(plain());
            rig.join().await;
            *rig.server.rival.lock().unwrap() = Some(answer);
            rig.engine.send(Command::Share(SourceId::Screen(1)));
            // Nobody has to tell us with a new state of the call.
            let view = rig.until("the end", |view| !view.problems.is_empty()).await;
            assert!(!view.media.sharing);
            assert_eq!(view.problems, [problem]);
        }
    });
}

#[test]
fn someone_can_see_themselves_before_the_call_and_nobody_else_does() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        let room = Arc::clone(&rig.room);
        let show = Command::Show(TileKey::OwnCamera, Some((320, 180)));
        rig.engine.send(show.clone());
        rig.engine.send(Command::TestCamera(true));
        let engine = rig.engine.clone();
        let sees = || engine.picture(&TileKey::OwnCamera).is_some();
        rig.seen("themselves", sees).await;
        rig.until("the cameras", |view| !view.cameras.is_empty())
            .await;
        // In a call by voice, it closes unless they say so.
        rig.join().await;
        rig.engine.send(show.clone());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!sees() && !rig.view.borrow().media.camera);
        assert_eq!(*room.pictures.lock().unwrap(), 0);
        rig.engine.send(Command::Leave);
        rig.until("leaving", |view| view.phase == Phase::Idle).await;

        rig.engine.send(show);
        rig.engine.send(Command::TestCamera(true));
        rig.seen("themselves again", sees).await;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.engine.send(Command::Camera(true));
        rig.until("the camera in the call", |view| view.media.camera)
            .await;
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        // The check was over with the call, and this ends nothing.
        rig.engine.send(Command::TestCamera(false));
        rig.engine.send(Command::Mute(true));
        let view = rig.until("muting", |view| view.media.muted).await;
        assert!(view.media.camera && view.problems.is_empty());
    });
}

#[test]
fn a_check_of_the_camera_ends_with_a_join_that_nothing_comes_of() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.engine.send(Command::TestCamera(true));
        rig.until("the check", |view| view.previews).await;
        *rig.server.refuse.lock().unwrap() = Some(Refusal::Unavailable);
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.engine.send(Command::Camera(true));
        let view = rig
            .until("the refusal", |view| view.refusal.is_some())
            .await;
        assert!(!view.previews && !view.media.camera);

        // Into a call it goes over, and others see it from then on.
        *rig.server.refuse.lock().unwrap() = None;
        rig.engine.send(Command::TestCamera(true));
        rig.until("another check", |view| view.previews).await;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.engine.send(Command::Camera(true));
        let view = rig.until("the call", |view| view.media.camera).await;
        assert!(!view.previews);
    });
}

#[test]
fn the_camera_does_not_wait_for_an_answer_about_the_other_device() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.seen("the engine listening", || {
            rig.server.events.lock().unwrap().is_some()
        })
        .await;
        let mut call = rig.server.call(1);
        call.participants[0].client = Some("phone".into());
        rig.server.tell(call);
        rig.until("the other device", |view| view.other_device.is_some())
            .await;
        rig.engine.send(Command::TestCamera(true));
        rig.until("the check", |view| view.previews).await;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.engine.send(Command::Camera(true));
        let view = rig
            .until("the question", |view| view.elsewhere.is_some())
            .await;
        assert!(!view.previews && !view.media.camera);
        // They can close the tab now, and nothing is left on. What they chose still counts.
        rig.engine.send(Command::TakeOver);
        let view = rig.until("the call", |view| view.media.camera).await;
        assert!(!view.previews && view.elsewhere.is_none());
    });
}

#[test]
fn an_unplugged_camera_is_off_and_says_why() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.engine.send(Command::Camera(true));
        let room = Arc::clone(&rig.room);
        rig.seen("pictures", || *room.pictures.lock().unwrap() > 0)
            .await;
        rig.unplugged.set();
        let view = rig.until("noticing", |view| !view.media.camera).await;
        assert_eq!(view.problems, [Problem::Camera(DeviceError::Missing)]);
        rig.seen("the picture leaving", || {
            room.count("unpublish Camera") == 1
        })
        .await;
    });
}

#[test]
fn a_share_goes_on_without_the_sound_that_is_gone() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        rig.muted_system.set();
        let view = rig
            .until("noticing", |view| view.sharing_sound.is_none())
            .await;
        assert!(view.media.sharing);
        assert!(matches!(view.problems[..], [Problem::ShareSound(_)]));
    });
}

#[test]
fn a_microphone_that_the_room_refuses_is_sent_again() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.room.mute.lock().unwrap() = 1;
        rig.join().await;
        let not_sent = Problem::NotSent(Source::Microphone);
        rig.until("the problem", |view| view.problems.contains(&not_sent))
            .await;
        // Closing the notice doesn't end the attempts.
        rig.engine.send(Command::Dismiss);
        let view = rig.until("the retry", |view| view.problems.is_empty());
        view.await;
        assert_eq!(rig.room.count("mic"), 1);
    });
}

#[test]
fn others_learn_the_newest_state_after_an_outage() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.server.deaf.lock().unwrap() = 2;
        rig.join().await;
        rig.engine.send(Command::Mute(true));
        rig.until("muting", |view| view.media.muted).await;
        let server = Arc::clone(&rig.server);
        rig.seen("the report", || server.count("muted true") == 1)
            .await;
        assert_eq!(server.count("muted false"), 0, "it is out of date");
    });
}

#[test]
fn quitting_while_joining_gives_the_seat_back() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.server.slow.lock().unwrap() = true;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c1".into())));
        rig.until("asking", |view| view.phase == Phase::Joining)
            .await;
        let Rig { engine, server, .. } = rig;
        drop(engine);
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(server.count("leave c1 1"), 1);
    });
}

#[test]
fn a_share_goes_no_lower_than_the_newcomer_needs() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(Settings {
            screen_codec: crate::settings::ShareCodec::Av1,
            ..plain()
        });
        rig.join().await;
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("AV1", |view| view.sharing_codec == Some(VideoCodec::Av1))
            .await;
        let mut call = rig.server.call(2);
        call.codecs = vec![VideoCodec::Vp8, VideoCodec::Vp9];
        rig.server.tell(call);
        rig.until("VP9", |view| view.sharing_codec == Some(VideoCodec::Vp9))
            .await;
    });
}

// Calls that are transcribed.

fn waits(view: &CallView) -> bool {
    let about = view.transcription.as_ref();
    about.is_some_and(|about| about.holds_sound) && !view.transmitting
}

fn notice(view: &CallView) -> Option<TranscriptNotice> {
    view.transcription.as_ref().map(|about| about.notice)
}

#[test]
fn nobody_is_heard_before_the_notice_has_stood() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Share(SourceId::Screen(1)));
        rig.until("sharing", |view| view.sharing_sound.is_some())
            .await;
        rig.seen("publishing", || room.count("mic") == 1).await;
        // Longer than the notice takes, but the app never said that it shows.
        tokio::time::sleep(Duration::from_millis(3_300)).await;
        let view = rig.view.borrow().clone();
        assert!(waits(&view), "and the view says why: {view:#?}");
        assert_eq!(notice(&view), Some(TranscriptNotice::Missing));
        assert_eq!(*room.voice.lock().unwrap(), 0);

        let shown = Instant::now();
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("the notice", |view| {
            notice(view) == Some(TranscriptNotice::Showing)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert_eq!(*room.voice.lock().unwrap(), 0, "it has to stand longer");
        let view = rig.until("being heard", |view| view.transmitting).await;
        assert!(shown.elapsed() >= Duration::from_secs(3));
        assert_eq!(notice(&view), Some(TranscriptNotice::Stood));
        rig.seen("sound", || *room.voice.lock().unwrap() > 0).await;

        // What is left without the microphone is the system's sound.
        rig.engine.send(Command::Mute(true));
        rig.until("muting", |view| !view.transmitting).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let before = *room.voice.lock().unwrap();
        rig.seen("the share", || *room.voice.lock().unwrap() > before + 5)
            .await;
    });
}

#[test]
fn joining_again_waits_for_the_notice_again() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        rig.join().await;
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("being heard", |view| view.transmitting).await;
        rig.engine.send(Command::Leave);
        let view = rig.until("leaving", |view| view.phase == Phase::Idle).await;
        assert_eq!(view.transcription, None);

        rig.join().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        let view = rig.view.borrow().clone();
        assert!(waits(&view), "{view:#?}");
        assert_eq!(notice(&view), Some(TranscriptNotice::Missing));
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("being heard again", |view| view.transmitting)
            .await;
    });
}

#[test]
fn a_transcript_that_starts_in_a_call_asks_for_the_notice_and_the_call_goes_on() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.until("being heard", |view| view.transmitting).await;
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        rig.server.tell(rig.server.call(2));
        let view = rig
            .until("the transcript", |view| view.transcription.is_some())
            .await;
        assert!(view.transmitting && !waits(&view));
        assert_eq!(notice(&view), Some(TranscriptNotice::Missing));
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("standing", |view| {
            notice(view) == Some(TranscriptNotice::Stood)
        })
        .await;
        *rig.server.transcript.lock().unwrap() = None;
        rig.server.tell(rig.server.call(3));
        rig.until("the end of it", |view| view.transcription.is_none())
            .await;
    });
}

#[test]
fn whoever_is_put_out_learns_why_and_who_to_ask() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        // The media server is often faster than the call's next snapshot.
        rig.room.event(LinkEvent::Removed);
        let view = rig.until("removal", |view| view.phase == Phase::Idle).await;
        assert_eq!((view.notice, view.put_out), (Some(Notice::Removed), None));
        let reason = PutOut {
            because: PutOutBecause::Meeting,
            ask: vec!["ana".into()],
        };
        let mut call = rig.server.call(2);
        call.participants.remove(0);
        call.put_out = Some(reason.clone());
        rig.server.tell(call);
        let view = rig.until("the reason", |view| view.put_out.is_some()).await;
        assert_eq!(view.put_out, Some(reason));
        assert_eq!(view.notice, Some(Notice::Removed));
        rig.engine.send(Command::Dismiss);
        rig.until("closing it", |view| view.put_out.is_none()).await;
    });
}

/// The next connection to the transcriber, ready for sound.
async fn dictation(rig: &mut Rig) -> WebSocketStream<DuplexStream> {
    let call = tokio::time::timeout(Duration::from_secs(20), rig.dictations.recv()).await;
    let pipe = call.expect("no call").unwrap();
    let (mut line, token) = stand_in::pick_up(pipe).await.unwrap();
    assert_eq!(token, "ticket");
    stand_in::welcome(&mut line).await;
    line
}

/// Whether a voice arrives within `time`. Silence doesn't count.
async fn voice(line: &mut WebSocketStream<DuplexStream>, time: Duration) -> bool {
    let search = async {
        while let Some(Ok(message)) = line.next().await {
            if let Message::Binary(sound) = message
                && sound.iter().any(|byte| *byte != 0)
            {
                return true;
            }
        }
        false
    };
    tokio::time::timeout(time, search).await.unwrap_or(false)
}

#[test]
fn the_transcriber_hears_us_after_the_notice_and_only_while_we_want_it() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        rig.join().await;
        let server = Arc::clone(&rig.server);
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        assert_eq!(server.count("ticket t1"), 0, "the notice is new");
        assert_eq!(rig.view.borrow().transcriber, TranscriberState::Off);

        let mut line = dictation(&mut rig).await;
        let long = Duration::from_secs(10);
        assert!(voice(&mut line, long).await);
        rig.until("the state", |view| {
            view.transcriber == TranscriberState::Ready
        })
        .await;

        rig.engine.send(Command::Mute(true));
        rig.until("muting", |view| view.media.muted).await;
        // What was on its way when the button was pressed.
        voice_ends(&mut line).await;
        assert!(!voice(&mut line, Duration::from_secs(1)).await);
        rig.engine.send(Command::Mute(false));
        assert!(voice(&mut line, long).await);

        rig.engine.send(Command::OptOut("t1".into(), true));
        let view = rig
            .until("staying out", |view| {
                view.transcriber == TranscriberState::KeptOut
            })
            .await;
        assert!(view.transmitting, "the call still hears us");
        let ended = async { while let Some(Ok(_)) = line.next().await {} };
        tokio::time::timeout(long, ended).await.expect("it goes on");
        rig.engine.send(Command::Mute(true));
        rig.engine.send(Command::Mute(false));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(server.count("ticket t1"), 1, "it called again");

        rig.engine.send(Command::OptOut("t1".into(), false));
        let mut line = dictation(&mut rig).await;
        assert!(voice(&mut line, long).await);
    });
}

#[test]
fn nothing_is_written_down_that_the_call_does_not_hear() {
    limited(Clock::Real, || async {
        let mut rig = Rig::new(plain());
        let room = Arc::clone(&rig.room);
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        // The room doesn't take the microphone at first.
        *room.mute.lock().unwrap() = u32::MAX;
        rig.join().await;
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("the notice", |view| {
            notice(view) == Some(TranscriptNotice::Stood) && view.transmitting
        })
        .await;
        let (short, long) = (Duration::from_secs(1), Duration::from_secs(10));
        tokio::time::sleep(short).await;
        assert_eq!(rig.server.count("ticket t1"), 0, "nobody hears them yet");
        *room.mute.lock().unwrap() = 0;
        let mut line = dictation(&mut rig).await;
        assert!(voice(&mut line, long).await);

        // LiveKit's SDK repairs it by itself.
        room.event(LinkEvent::Resuming);
        rig.until("repairing", |view| view.phase == Phase::Resuming)
            .await;
        voice_ends(&mut line).await;
        assert!(!voice(&mut line, short).await);
        room.event(LinkEvent::Resumed);
        assert!(voice(&mut line, long).await);

        *room.refuse.lock().unwrap() = Some(TransportError::Unreachable("no".into()));
        room.event(LinkEvent::Lost);
        rig.until("losing it", |view| view.phase == Phase::Restarting)
            .await;
        voice_ends(&mut line).await;
        assert!(!voice(&mut line, short).await);
        *room.refuse.lock().unwrap() = None;
        assert!(voice(&mut line, long).await);
    });
}

/// Reads until no voice came for 300 ms.
async fn voice_ends(line: &mut WebSocketStream<DuplexStream>) {
    for _ in 0..30 {
        if !voice(line, Duration::from_millis(300)).await {
            return;
        }
    }
    panic!("they are still heard");
}

#[test]
fn staying_out_counts_at_once_and_after_joining_again() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        let server = Arc::clone(&rig.server);
        *server.transcript.lock().unwrap() = Some("t1".into());
        *server.lost.lock().unwrap() = 2;
        rig.join().await;
        rig.engine.send(Command::OptOut("t1".into(), true));
        rig.until("staying out", |view| {
            view.transcriber == TranscriberState::KeptOut
        })
        .await;
        assert_eq!(server.count("out true"), 0, "before the server knows");
        rig.seen("the server knowing", || server.count("out true") == 1)
            .await;
        for _ in 0..2 {
            rig.engine.send(Command::NoticeShown("t1".into(), true));
            let view = rig
                .until("being heard in the call", |view| view.transmitting)
                .await;
            assert_eq!(view.transcriber, TranscriberState::KeptOut);
            tokio::time::sleep(Duration::from_secs(60)).await;
            rig.engine.send(Command::Leave);
            rig.until("leaving", |view| view.phase == Phase::Idle).await;
            rig.join().await;
        }
        assert_eq!(server.count("ticket t1"), 0);
    });
}

#[test]
fn a_choice_from_another_device_is_kept_until_it_is_taken_back() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        let server = Arc::clone(&rig.server);
        *server.transcript.lock().unwrap() = Some("t1".into());
        *server.out.lock().unwrap() = true;
        rig.join().await;
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.until("the server's answer", |view| {
            view.transcriber == TranscriberState::KeptOut
        })
        .await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(server.count("ticket t1"), 1);
        assert!(rig.dictations.try_recv().is_err());

        // The server has to agree first, and it can't be reached at once.
        *server.lost.lock().unwrap() = 1;
        rig.engine.send(Command::OptOut("t1".into(), false));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = rig.view.borrow().transcriber;
        assert_eq!(state, TranscriberState::KeptOut);
        let _line = dictation(&mut rig).await;
        assert_eq!(server.count("out false"), 1);
    });
}

// Phones, whose system records by itself.

#[test]
fn a_phone_opens_the_microphone_only_once_someone_can_be_heard() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(Settings {
            join_muted: true,
            ..plain()
        });
        *rig.room.records.lock().unwrap() = true;
        rig.join().await;
        let room = Arc::clone(&rig.room);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(room.microphone(), (Some(true), 0), "they only listen");
        rig.engine.send(Command::Mute(false));
        rig.seen("it open", || room.microphone() == (Some(false), 1))
            .await;
        rig.engine.send(Command::Mute(true));
        rig.seen("it stopped", || room.microphone() == (Some(true), 1))
            .await;
        rig.engine.send(Command::Mute(false));
        rig.seen("it going on", || room.microphone() == (Some(false), 1))
            .await;
    });
}

/// Publishing goes one after the other. They leave, or the call moves to another room, while the
/// microphone still waits for its turn.
#[test]
fn a_microphone_that_waits_never_opens_in_a_room_that_is_left() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(Settings {
            join_muted: true,
            ..plain()
        });
        *rig.room.records.lock().unwrap() = true;
        *rig.room.slow_camera.lock().unwrap() = true;
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Camera(true));
        rig.seen("the camera on its way", || {
            room.count("camera 1500000") == 1
        })
        .await;
        rig.engine.send(Command::Mute(false));
        rig.seen("their wish to be heard", || {
            room.microphone().0 == Some(false)
        })
        .await;
        rig.engine.send(Command::Leave);
        rig.seen("the room closed", || room.count("close") == 1)
            .await;
        *room.slow_camera.lock().unwrap() = false;
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(room.microphone(), (Some(true), 0));
    });
}

#[test]
fn a_phone_is_silent_until_the_notice_has_stood_and_the_key_is_down() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(Settings {
            push_to_talk: true,
            ..plain()
        });
        *rig.room.records.lock().unwrap() = true;
        *rig.server.transcript.lock().unwrap() = Some("t1".into());
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.engine.send(Command::Talk(true));
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(room.microphone(), (Some(true), 0), "nobody was told");
        rig.engine.send(Command::NoticeShown("t1".into(), true));
        rig.seen("it open", || room.microphone() == (Some(false), 1))
            .await;
        rig.engine.send(Command::Talk(false));
        rig.seen("the key up", || room.microphone() == (Some(true), 1))
            .await;
        // They chose nothing, so others see them as they were.
        assert!(!rig.view.borrow().media.muted);
    });
}

#[test]
fn a_phone_is_ready_for_the_first_press_of_the_key() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(Settings {
            push_to_talk: true,
            ..plain()
        });
        *rig.room.records.lock().unwrap() = true;
        rig.join().await;
        let room = Arc::clone(&rig.room);
        rig.seen("it open and silent", || {
            room.microphone() == (Some(true), 1)
        })
        .await;
        assert!(!rig.view.borrow().transmitting);
        assert_eq!(room.count("mic"), 0, "it began without silence");
        rig.engine.send(Command::Talk(true));
        rig.seen("their voice", || room.microphone() == (Some(false), 1))
            .await;
        rig.engine.send(Command::Talk(false));
        rig.seen("the key up", || room.microphone() == (Some(true), 1))
            .await;
    });
}

#[test]
fn a_phone_leaves_out_whom_one_person_does_not_want_to_hear() {
    for records in [true, false] {
        limited(Clock::Paused, move || async move {
            let mut rig = Rig::new(plain());
            *rig.room.records.lock().unwrap() = records;
            rig.join().await;
            let room = Arc::clone(&rig.room);
            let last = || {
                let log = room.log.lock().unwrap();
                let mut lines = log.iter().filter(|line| line.starts_with("hush"));
                lines.next_back().cloned()
            };
            rig.engine.send(Command::Volume("ana".into(), 0.));
            if !records {
                tokio::time::sleep(Duration::from_secs(1)).await;
                assert_eq!(last(), None, "the engine mixes the sound itself");
                return;
            }
            rig.seen("silence", || last().as_deref() == Some("hush 1"))
                .await;
            // Nothing between is possible there, so whoever is quieter elsewhere is heard.
            rig.engine.send(Command::Volume("ana".into(), 0.5));
            rig.seen("their voice", || last().as_deref() == Some("hush 0"))
                .await;
        });
    }
}

#[test]
fn what_someone_does_in_a_call_says_nothing_about_the_next_one() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(Settings {
            join_muted: true,
            ..plain()
        });
        rig.join().await;
        // The next one takes a second to answer.
        *rig.server.slow.lock().unwrap() = true;
        rig.engine
            .send(Command::Join(JoinTarget::Call("c2".into())));
        rig.engine.send(Command::Mute(false));
        rig.engine.send(Command::Camera(true));
        rig.until("both in the first", |view| {
            view.transmitting && view.media.camera
        })
        .await;
        rig.until("the next one", |view| {
            view.media.muted && !view.media.camera && view.phase == Phase::Connected
        })
        .await;
    });
}

#[test]
fn an_interruption_keeps_what_the_person_chose() {
    limited(Clock::Paused, || async {
        let mut rig = Rig::new(plain());
        rig.join().await;
        rig.until("being heard", |view| view.transmitting).await;
        let (room, server) = (Arc::clone(&rig.room), Arc::clone(&rig.server));
        rig.engine.send(Command::Interrupted(true));
        let view = rig.until("the interruption", |view| view.interrupted).await;
        assert!(!view.transmitting && !view.media.muted && !view.media.deafened);
        rig.seen("silence", || {
            room.microphone().0 == Some(true) && room.count("deafened true") == 1
        })
        .await;
        rig.seen("others knowing", || server.count("muted true") == 1)
            .await;

        // Muted during it, and still muted after it.
        rig.engine.send(Command::Mute(true));
        rig.engine.send(Command::Interrupted(false));
        let view = rig.until("the end", |view| !view.interrupted).await;
        assert!(view.media.muted && !view.transmitting);
        assert_eq!(room.microphone().0, Some(true));
        rig.engine.send(Command::Mute(false));
        rig.until("being heard again", |view| view.transmitting)
            .await;
        rig.seen("sound", || room.microphone().0 == Some(false))
            .await;
    });
}
