//! The one call engine of an account.
//!
//! [`Engine`] is a handle that every pane shares. Behind it one task owns the
//! session, the connection and the devices, so two panes can never open two
//! microphones. The window reads a [`CallView`] and pictures, and sends
//! [`Command`]s. It never touches media.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures_util::future::BoxFuture;
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

use crate::{
    audio::{
        AudioSink, FRAME, Mixer, Playback, Voice, VoiceEvent, VoiceOptions, VoiceProcessor,
        device::{AudioHost, Device, DeviceError, DeviceList},
        isolation::Disabled,
    },
    camera::{CameraHost, CameraPath, EffectProvider, OpenCamera, SelfView},
    control::{
        CallControl, CallId, CallKind, CallSnapshot, ChannelId, ClientId, Generation, Grant,
        JoinTarget, Joined, MediaFlags, MediaNews, Participant, PutOut, Refusal, Rights,
        SeatIdentity, ServerEvent, ShareId, TranscriptId, UserId, VideoCodec,
    },
    quality::{Governor, LinkMeter, LinkSample, Quality, SAMPLE_MS, Stage},
    session::{
        Effect, Elsewhere, Epoch, Link, LinkEvent, Notice, Session, TranscriptNotice, Transcription,
    },
    settings::{BackgroundEffect, Settings, Suppression},
    share::{Capture, ShareError, ShareEvent, ShareHost, SourceId, SystemAudio, SystemSound},
    transcriber::{Dial, Dictation, StoppedBecause, TranscriberState},
    transport::{Connection, RemoteMedia, Source, TrackKey, Transport, TransportError},
    video::{
        BgraFrame, DecodedPicture, I420Frame, Picture, PlaneSink, ShareProfile, Tiles, TilesStats,
        VideoSink, camera_encoding, share_codec, share_profile,
    },
};

/// How often levels, deadlines and retries are looked at.
const TICK: Duration = Duration::from_millis(100);

/// How long the server may take to seat us or to give a new grant, and how long
/// one attempt to connect may take, whatever the SDK waits for inside.
const ATTEMPT: Duration = Duration::from_secs(20);

/// How long to wait before telling the server about our media again.
const REPORT_AGAIN: Duration = Duration::from_secs(2);
/// The same for something that the media server didn't take, in milliseconds.
const SEND_AGAIN_MS: u64 = 3_000;

/// The system behind the engine.
#[derive(Clone)]
pub struct Hosts {
    pub control: Arc<dyn CallControl>,
    pub transport: Arc<dyn Transport>,
    pub audio: Arc<dyn AudioHost>,
    pub camera: Arc<dyn CameraHost>,
    pub share: Arc<dyn ShareHost>,
    pub effects: Arc<dyn EffectProvider>,
    /// Makes the echo canceller. A new one is made for each call.
    pub processor: Arc<dyn Fn() -> Box<dyn VoiceProcessor> + Send + Sync>,
    /// How to reach the transcriber, or `None` where we don't have the
    /// microphone's sound.
    pub transcriber: Option<Arc<dyn Dial>>,
}

/// A picture on screen: someone's camera or share, or our own.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TileKey {
    Remote(TrackKey),
    OwnCamera,
    OwnShare,
}

#[derive(Clone, Debug)]
pub enum Command {
    Join(JoinTarget),
    /// Yes to "switch to this device?".
    TakeOver,
    /// Closes whatever question or notice shows.
    Dismiss,
    Leave,
    EndForEveryone,
    Decline(CallId),
    Stay,
    /// The notice about this transcript is on screen (`true`), or was taken away.
    /// Send it when the notice is really drawn, because the time counts from here.
    NoticeShown(TranscriptId, bool),
    /// Keeps the person's voice out of this transcript from now on (`true`), or
    /// lets it in again.
    OptOut(TranscriptId, bool),
    /// Tries again after [`TranscriberState::Stopped`].
    TranscribeAgain,
    /// This, [`Self::Deafen`] and [`Self::Camera`] count from [`Self::Join`] on, also before
    /// the server has answered.
    Mute(bool),
    Deafen(bool),
    /// The push-to-talk key went down or up.
    Talk(bool),
    /// The system took the sound away, such as for a phone call, or gave it back.
    /// Nothing is sent or played meanwhile, and what the person chose stays.
    Interrupted(bool),
    Camera(bool),
    Share(SourceId),
    StopSharing,
    /// Goes back to full video and stops reducing it for the rest of the call.
    UndoReduction,
    /// Whether the engine may reduce the camera by itself, as the workspace has it. What it has
    /// reduced already stays until [`Self::UndoReduction`]. It may until this says otherwise.
    ReduceVideo(bool),
    /// How large a tile is drawn, or `None` when it isn't.
    Show(TileKey, Option<(u32, u32)>),
    /// 0 to 2, for one person. A phone plays the sound itself and can't make one person louder or
    /// quieter, so there they are heard at any number but 0.
    Volume(UserId, f32),
    Settings(Box<Settings>),
    /// Does this only while that call is the present one. For what the system has allowed after
    /// a question: another call can have begun before the answer.
    In(CallId, Box<Self>),
    /// Runs the microphone's meter outside a call, for the settings page.
    TestMicrophone(bool),
    /// Opens the camera outside a call, for whoever wants to see themselves first. Nobody else
    /// sees it. Its picture is [`TileKey::OwnCamera`].
    TestCamera(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Joining,
    Connecting,
    Connected,
    /// Interrupted for a moment. Everything that was on goes on.
    Resuming,
    /// The connection is gone and a new one is being made. A share has to be
    /// started again.
    Restarting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticipantView {
    pub row: Participant,
    pub is_self: bool,
    pub speaking: bool,
}

impl ParticipantView {
    pub fn tile(&self, source: Source) -> TileKey {
        match source {
            Source::Camera if self.is_self => TileKey::OwnCamera,
            Source::Share if self.is_self => TileKey::OwnShare,
            source => TileKey::Remote(TrackKey {
                seat: self.row.identity.clone(),
                source,
            }),
        }
    }
}

/// Something that didn't work, while the call goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Microphone(DeviceError),
    Speaker(DeviceError),
    Camera(DeviceError),
    Share(ShareError),
    /// The share goes on without sound.
    ShareSound(ShareError),
    /// The effect needs a model that this build doesn't have. The camera is off,
    /// because sending the room unblurred is worse. Say so and ask. After a yes, set
    /// [`Settings::background_shown`], and turn it on again.
    BackgroundUnavailable,
    /// This computer can't cover the background fast enough. The camera is off, and nobody
    /// has seen the room. Turning it on tries again.
    BackgroundTooSlow,
    /// The server doesn't let us send this, or no longer.
    NotPermitted(Source),
    /// The media server didn't take it, so others don't get it. The engine keeps
    /// trying while it is on.
    NotSent(Source),
    /// The last attempt to connect failed. The engine keeps trying until it is
    /// connected, which clears this, or gives up with [`Notice::Lost`].
    Connection(TransportError),
}

impl Problem {
    const CONNECTION: u8 = 5;

    /// Problems of the same kind replace each other.
    fn kind(&self) -> u8 {
        match self {
            Self::Microphone(_) => 0,
            Self::Speaker(_) => 1,
            Self::Camera(_) | Self::BackgroundUnavailable | Self::BackgroundTooSlow => 2,
            Self::Share(_) => 3,
            Self::ShareSound(_) => 4,
            Self::Connection(_) => Self::CONNECTION,
            Self::NotPermitted(source) => 6 + *source as u8,
            Self::NotSent(source) => 10 + *source as u8,
        }
    }
}

/// Everything the window shows about calls. It changes only when something in it
/// does. Levels move too often for that: see [`Engine::level`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallView {
    pub phase: Phase,
    pub call: Option<CallSnapshot>,
    /// Sharers first, then cameras, then by when they joined.
    pub participants: Vec<ParticipantView>,
    pub incoming: Vec<CallSnapshot>,
    pub elsewhere: Option<Elsewhere>,
    /// A call on another device, for "joined elsewhere" in the channel.
    pub other_device: Option<CallId>,
    pub notice: Option<Notice>,
    pub refusal: Option<Refusal>,
    /// Why somebody put us out or keeps us out, and who can let us in. It can
    /// come a moment after [`Notice::Removed`] or [`Refusal::Forbidden`].
    pub put_out: Option<PutOut>,
    /// Show the notice for as long as this is there, and answer
    /// [`TranscriptNotice::Missing`](crate::session::TranscriptNotice::Missing)
    /// with [`Command::NoticeShown`]. It also says whether our sound waits.
    pub transcription: Option<Transcription>,
    /// What becomes of our own voice meanwhile.
    pub transcriber: TranscriberState,
    pub media: MediaFlags,
    /// Our camera is open or opens, and nobody else sees it: see [`Command::TestCamera`].
    pub previews: bool,
    /// The microphone is really being sent now.
    pub transmitting: bool,
    /// See [`Command::Interrupted`]. Others see us as muted.
    pub interrupted: bool,
    pub sharing_sound: Option<SystemAudio>,
    /// What our share is sent in: something that everyone here can show.
    pub sharing_codec: Option<VideoCodec>,
    pub quality: Option<Quality>,
    pub reduction: Stage,
    /// Whole seconds until a solo call ends, in its last minute.
    pub alone_seconds: Option<u32>,
    pub suppression: Option<Suppression>,
    pub devices: DeviceList,
    pub cameras: Vec<Device>,
    pub problems: Vec<Problem>,
}

/// Shared by every pane. The call ends when the last clone is dropped.
#[derive(Clone)]
pub struct Engine {
    commands: mpsc::UnboundedSender<Command>,
    view: watch::Receiver<CallView>,
    shared: Arc<Shared>,
}

struct Shared {
    mixer: Arc<Mixer<TrackKey>>,
    tiles: Tiles<TileKey>,
    microphone: std::sync::Mutex<f32>,
    link: std::sync::Mutex<LinkSample>,
}

impl Engine {
    /// Starts the engine on the current Tokio runtime. `redraw` is told which
    /// tile has a new picture, from a media thread.
    pub fn start(
        hosts: Hosts,
        user: UserId,
        client: ClientId,
        settings: Settings,
        redraw: impl Fn(&TileKey) + Send + Sync + 'static,
    ) -> Self {
        let (commands, inbox) = mpsc::unbounded_channel();
        let (publish, view) = watch::channel(CallView::default());
        let shared = Arc::new(Shared {
            mixer: Arc::new(Mixer::default()),
            tiles: Tiles::new(redraw),
            microphone: std::sync::Mutex::new(0.0),
            link: std::sync::Mutex::default(),
        });
        let driver = Driver::new(hosts, user, client, settings, Arc::clone(&shared), publish);
        tokio::spawn(driver.run(inbox));
        Self {
            commands,
            view,
            shared,
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// The current view, and a way to wait for the next.
    pub fn view(&self) -> watch::Receiver<CallView> {
        self.view.clone()
    }

    /// The newest picture of a tile that [`Command::Show`] made visible.
    pub fn picture(&self, tile: &TileKey) -> Option<Arc<BgraFrame>> {
        self.shared.tiles.latest(tile)
    }

    /// Gives the pictures of a tile to an app that draws them itself, as phones do, or stops
    /// that. It still gets them only while [`Command::Show`] makes the tile visible. Set it
    /// again in each call, because a call takes its tiles with it.
    ///
    /// Our own shared screen has no planes, and stays in [`Self::picture`].
    pub fn draw(&self, tile: &TileKey, sink: Option<PlaneSink>) {
        self.shared.tiles.set_sink(tile, sink);
    }

    /// Someone's voice level, 0 to 1. Read it while drawing a meter.
    pub fn level(&self, seat: &SeatIdentity) -> f32 {
        self.shared.mixer.level(&TrackKey {
            seat: seat.clone(),
            source: Source::Microphone,
        })
    }

    pub fn microphone_level(&self) -> f32 {
        *lock(&self.shared.microphone)
    }

    /// The last measurement of the connection, for diagnostics. Its totals start
    /// over with each connection.
    pub fn link(&self) -> LinkSample {
        lock(&self.shared.link).clone()
    }

    pub fn picture_stats(&self) -> TilesStats {
        self.shared.tiles.stats()
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl RemoteMedia for Shared {
    fn audio(&self, track: &TrackKey, samples: &[i16]) {
        self.mixer.push(track, samples);
    }
    fn video(&self, track: &TrackKey, picture: &dyn DecodedPicture) {
        self.tiles.push(&TileKey::Remote(track.clone()), picture);
    }
    fn ended(&self, track: &TrackKey) {
        self.mixer.remove(track);
        self.tiles.blank(&TileKey::Remote(track.clone()));
    }
}

/// What a background job of the driver came back with.
enum Done {
    Claimed(Epoch, Result<Joined, Refusal>),
    Granted(Epoch, Result<Grant, Refusal>),
    Reported(Epoch, Result<(), Refusal>),
    Connected(Epoch, u64, Result<Arc<dyn Connection>, TransportError>),
    Link(Epoch, u64, LinkEvent),
    Microphone(u64, Result<Arc<dyn AudioSink>, TransportError>),
    CameraSink(u64, u64, Result<Arc<dyn VideoSink>, TransportError>),
    CameraOpen(u64, Result<OpenCamera, DeviceError>),
    /// This computer can't cover the background fast enough.
    CameraSlow(u64),
    Cameras(Vec<Device>),
    ShareSinks(u64, u64, Result<ShareSinks, TransportError>),
    /// The share goes out in another codec from now on.
    ShareMoved(u64, u64, Result<Arc<dyn VideoSink>, TransportError>),
    ShareOpen(u64, Result<Capture, ShareError>),
    /// Its first picture is there, so the person has chosen what others may see.
    ShareChosen(u64),
    ShareSound(u64, Result<SystemSound, ShareError>),
    ShareEnded(u64, ShareError),
    /// What the server has said to one of our shares: whether it runs.
    ShareTold(ShareId, Result<bool, Refusal>),
    Transcriber(u64, TranscriberState),
    /// The server has heard whether we are out, and whether it agrees.
    OptedOut(TranscriptId, bool, bool),
    Stats(u64, LinkSample),
}

type ShareSinks = (
    Arc<dyn VideoSink>,
    Option<Result<Arc<dyn AudioSink>, TransportError>>,
);

/// Where the capture of one share sends its pictures. It can change under a running capture,
/// because starting that again would make Wayland ask the person again.
///
/// Each share has its own. A capture that is still ending, or only just starting, can therefore
/// never send into the next one.
#[derive(Clone, Default)]
struct ShareSlot(Arc<std::sync::Mutex<Destination>>);

#[derive(Default)]
enum Destination {
    /// Nobody may see anything yet.
    #[default]
    Waits,
    Open(Arc<dyn VideoSink>),
    /// The share is over, which nothing takes back.
    Over,
}

impl ShareSlot {
    fn open(&self, sink: Arc<dyn VideoSink>) {
        let mut place = lock(&self.0);
        if !matches!(*place, Destination::Over) {
            *place = Destination::Open(sink);
        }
    }

    /// Once this returns, `show` of no picture runs any more.
    fn close(&self) {
        *lock(&self.0) = Destination::Over;
    }

    /// `show` is for our own preview, which all shares have in common.
    fn push(&self, picture: Picture<'_>, show: impl FnOnce()) {
        let sink = match &*lock(&self.0) {
            Destination::Open(sink) => Arc::clone(sink),
            Destination::Waits | Destination::Over => return,
        };
        sink.push(picture);
        let place = lock(&self.0);
        if matches!(*place, Destination::Open(_)) {
            show();
        }
    }
}

/// The system's sound, silent for as long as `hold` is set, and gone once `over` is: the capture
/// itself can take a while to end.
struct HeldSound {
    hold: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
    sink: Arc<dyn AudioSink>,
}

impl AudioSink for HeldSound {
    fn push(&self, frame: &[i16]) {
        const SILENCE: [i16; FRAME * 2] = [0; FRAME * 2];
        if self.over.load(Ordering::Relaxed) {
            return;
        }
        if self.hold.load(Ordering::Relaxed) {
            self.sink.push(&SILENCE[..frame.len().min(SILENCE.len())]);
        } else {
            self.sink.push(frame);
        }
    }
}

/// Our media as the server should know it, for the seat that it belongs to.
type Report = Option<(CallId, Generation, MediaNews)>;

/// Sends one report at a time, so that an old one can't arrive last. What
/// changed meanwhile is sent once, in its newest state.
///
/// Nothing here has a time limit. Whoever sends it goes on until there is an answer, and one that was
/// given up here could still arrive after the next one.
async fn report_media(control: Arc<dyn CallControl>, mut newest: watch::Receiver<Report>) {
    while newest.changed().await.is_ok() {
        loop {
            let report = newest.borrow_and_update().clone();
            let Some((call, seat, news)) = report else {
                break;
            };
            if control.media(call, seat, news).await != Err(Refusal::Unreachable) {
                break;
            }
            tokio::time::sleep(REPORT_AGAIN).await;
            if newest.has_changed().is_err() {
                return;
            }
        }
    }
}

/// Our newest share, and whether it goes on, for the seat that it belongs to.
type ShareNews = Option<(CallId, Generation, ShareId, bool)>;

/// The same for shares. Each has a name, so one that was left out here is missed by nobody, and
/// one that is said again takes the screen from nobody.
///
/// Only the last start that left here can run there. So a stop names that one, also when the start
/// of its own share was left out.
async fn report_share(
    control: Arc<dyn CallControl>,
    mut newest: watch::Receiver<ShareNews>,
    done: mpsc::UnboundedSender<Done>,
) {
    let mut begun: Option<(CallId, Generation, ShareId)> = None;
    while newest.changed().await.is_ok() {
        loop {
            let share = newest.borrow_and_update().clone();
            let Some((call, seat, mut name, on)) = share else {
                break;
            };
            if on {
                begun = Some((call.clone(), seat, name.clone()));
            } else if let Some((its_call, its_seat, first)) = &begun
                && (its_call, its_seat) == (&call, &seat)
            {
                name = first.clone();
            }
            let answer = control.share(call, seat, name.clone(), on).await;
            if answer != Err(Refusal::Unreachable) {
                if on {
                    let _ = done.send(Done::ShareTold(name, answer));
                }
                break;
            }
            tokio::time::sleep(REPORT_AGAIN).await;
            if newest.has_changed().is_err() {
                return;
            }
        }
    }
}

/// Whether the person's voice stays out of a transcript.
type Choice = Option<(TranscriptId, bool)>;

/// Tells the server the newest choice, until it has heard it.
async fn report_choice(
    control: Arc<dyn CallControl>,
    mut newest: watch::Receiver<Choice>,
    done: mpsc::UnboundedSender<Done>,
) {
    while newest.changed().await.is_ok() {
        loop {
            let Some((transcript, out)) = newest.borrow_and_update().clone() else {
                break;
            };
            let answer = control.opt_out(transcript.clone(), out).await;
            if answer != Err(Refusal::Unreachable) {
                let _ = done.send(Done::OptedOut(transcript, out, answer.is_ok()));
                break;
            }
            tokio::time::sleep(REPORT_AGAIN).await;
            if newest.has_changed().is_err() {
                return;
            }
        }
    }
}

/// Nobody waits for this any more, because the engine is gone.
async fn abandon(done: Done, control: Arc<dyn CallControl>) {
    match done {
        Done::Claimed(_, Ok(joined)) => control.leave(joined.call.id, joined.generation).await,
        Done::Connected(_, _, Ok(connection)) => {
            connection.close().await;
        }
        _ => {}
    }
}

/// How someone wants to come into a call.
#[derive(Default)]
struct Chosen {
    /// Nothing: as the settings say.
    muted: Option<bool>,
    deafened: bool,
    /// Nothing: as the settings say, and only in a call with pictures.
    camera: Option<bool>,
}

struct Driver {
    hosts: Hosts,
    user: UserId,
    session: Session,
    settings: Settings,
    shared: Arc<Shared>,
    publish: watch::Sender<CallView>,
    done: mpsc::UnboundedSender<Done>,
    finished: mpsc::UnboundedReceiver<Done>,
    voice_events: mpsc::UnboundedReceiver<VoiceEvent>,
    tell_voice: mpsc::UnboundedSender<VoiceEvent>,
    began: Instant,
    /// The server's clock minus ours, from its last snapshot.
    server_offset: Option<i64>,

    /// Counts connections, so that events of a replaced one are ignored.
    link: u64,
    connection: Option<Arc<dyn Connection>>,
    /// Publishes and unpublishes one after the other, in the order asked for.
    publisher: Option<mpsc::UnboundedSender<BoxFuture<'static, ()>>>,
    rights: Rights,
    /// When to try again to send what the media server didn't take.
    send_again_at: Option<u64>,
    voice: Option<Voice>,
    testing_microphone: bool,
    testing_camera: bool,
    /// They were on their way into a call when the view was made last.
    joins: bool,
    talking: bool,
    /// What they chose since they asked to join. The server's answer comes later, and
    /// their media only starts with it.
    chosen: Chosen,
    interrupted: bool,
    /// Where the system records by itself: the microphone was opened on this
    /// connection.
    opened: bool,
    /// The microphone is published on this connection, so the call can hear it.
    is_published: bool,
    /// None of our sound may leave yet. Each call has its own, so that a capture
    /// of the last one that is still closing stays silent.
    hold: Arc<AtomicBool>,
    /// The stream of our voice to the transcriber, for this transcript.
    dictation: Option<(TranscriptId, Dictation)>,
    /// Counts them, so that what an old one says is ignored.
    dictations: u64,
    dictated: TranscriberState,
    /// Transcripts that our voice stays out of, also after joining again.
    kept_out: BTreeSet<TranscriptId>,
    /// One that the person wants back into. It stays out until the server agrees.
    let_in: Option<TranscriptId>,
    choices: watch::Sender<Choice>,
    media: MediaFlags,
    reported: Option<MediaNews>,
    reports: watch::Sender<Report>,
    speaking: bool,

    /// Counts camera requests, so that one that was cancelled closes again.
    camera_request: u64,
    camera: Option<OpenCamera>,
    camera_path: CameraPath,
    share_request: u64,
    share_source: Option<SourceId>,
    /// The share that runs, as the server knows it.
    share_name: Option<ShareId>,
    shares: watch::Sender<ShareNews>,
    share_slot: ShareSlot,
    /// Nothing of the sound of this share may leave any more.
    share_over: Arc<AtomicBool>,
    share_codec: VideoCodec,
    /// The system still asks what to share. The server and the room hear nothing of it yet.
    share_asks: bool,
    share: Option<Capture>,
    /// Takes the system's sound once the pictures run.
    share_sink: Option<Result<Arc<dyn AudioSink>, TransportError>>,
    share_sound: Option<Result<SystemSound, ShareError>>,
    shown: BTreeMap<TrackKey, (u32, u32)>,
    volumes: BTreeMap<UserId, f32>,

    meter: LinkMeter,
    governor: Governor,
    may_reduce: bool,
    quality: Option<Quality>,
    next_sample: u64,
    suppression: Option<Suppression>,
    devices: DeviceList,
    cameras: Vec<Device>,
    problems: Vec<Problem>,
}

impl Driver {
    fn new(
        hosts: Hosts,
        user: UserId,
        client: ClientId,
        settings: Settings,
        shared: Arc<Shared>,
        publish: watch::Sender<CallView>,
    ) -> Self {
        let (done, finished) = mpsc::unbounded_channel();
        let (tell_voice, voice_events) = mpsc::unbounded_channel();
        Self {
            session: Session::new(user.clone(), client),
            hosts,
            user,
            settings,
            shared,
            publish,
            done,
            finished,
            voice_events,
            tell_voice,
            began: Instant::now(),
            server_offset: None,
            link: 0,
            connection: None,
            publisher: None,
            rights: Rights::ALL,
            send_again_at: None,
            voice: None,
            testing_microphone: false,
            testing_camera: false,
            joins: false,
            talking: false,
            chosen: Chosen::default(),
            interrupted: false,
            opened: false,
            is_published: false,
            hold: Arc::default(),
            dictation: None,
            dictations: 0,
            dictated: TranscriberState::Off,
            kept_out: BTreeSet::new(),
            let_in: None,
            choices: watch::Sender::new(None),
            media: MediaFlags::default(),
            reported: None,
            reports: watch::Sender::new(None),
            speaking: false,
            camera_request: 0,
            camera: None,
            camera_path: CameraPath::default(),
            share_request: 0,
            share_source: None,
            share_name: None,
            shares: watch::Sender::new(None),
            share_slot: ShareSlot::default(),
            share_over: Arc::default(),
            share_codec: VideoCodec::Vp8,
            share_asks: false,
            share: None,
            share_sink: None,
            share_sound: None,
            shown: BTreeMap::new(),
            volumes: BTreeMap::new(),
            meter: LinkMeter::default(),
            governor: Governor::default(),
            may_reduce: true,
            quality: None,
            next_sample: 0,
            suppression: None,
            devices: DeviceList::default(),
            cameras: Vec::new(),
            problems: Vec::new(),
        }
    }

    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Command>) {
        let mut server = self.hosts.control.events();
        let control = Arc::clone(&self.hosts.control);
        tokio::spawn(report_media(Arc::clone(&control), self.reports.subscribe()));
        tokio::spawn(report_share(
            Arc::clone(&control),
            self.shares.subscribe(),
            self.done.clone(),
        ));
        tokio::spawn(report_choice(
            control,
            self.choices.subscribe(),
            self.done.clone(),
        ));
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut listening = true;
        loop {
            tokio::select! {
                command = inbox.recv() => match command {
                    Some(command) => self.command(command),
                    None => break,
                },
                Some(done) = self.finished.recv() => self.done(done),
                Some(event) = self.voice_events.recv() => self.voice_event(event),
                event = server.recv(), if listening => match event {
                    Some(event) => self.server(event),
                    None => listening = false,
                },
                _ = tick.tick() => self.tick(),
            }
            self.follow_notice();
            self.follow_dictation();
            self.refresh();
        }
        // Every pane is gone. Free the seat before the account signs out.
        let effects = self.session.leave();
        self.carry_out(effects);
    }

    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn server_now(&self) -> Option<u64> {
        self.server_offset
            .map(|offset| self.now().saturating_add_signed(offset))
    }

    /// Runs `job` beside the driver and brings its result back.
    fn spawn<T: Send + 'static>(
        &self,
        job: BoxFuture<'static, T>,
        wrap: impl FnOnce(T) -> Done + Send + 'static,
    ) {
        let done = self.done.clone();
        let control = Arc::clone(&self.hosts.control);
        tokio::spawn(async move {
            if let Err(unheard) = done.send(wrap(job.await)) {
                abandon(unheard.0, control).await;
            }
        });
    }

    /// The same for a change to what is published. Turning something off and on
    /// again must not arrive the other way round.
    fn in_order<T: Send + 'static>(
        &self,
        job: BoxFuture<'static, T>,
        wrap: impl FnOnce(T) -> Option<Done> + Send + 'static,
    ) {
        let done = self.done.clone();
        if let Some(publisher) = &self.publisher {
            let _ = publisher.send(Box::pin(async move {
                if let Some(result) = wrap(job.await) {
                    let _ = done.send(result);
                }
            }));
        }
    }

    /// The same for something that blocks, like opening a device.
    fn block(&self, job: impl FnOnce() -> Done + Send + 'static) {
        let done = self.done.clone();
        tokio::task::spawn_blocking(move || {
            let _ = done.send(job());
        });
    }

    fn command(&mut self, command: Command) {
        let effects = match command {
            Command::In(call, command) => {
                if self.session.call().is_some_and(|own| own.id == call) {
                    self.command(*command);
                }
                return;
            }
            Command::Join(target) => {
                // A second pane can ask for the same call while the first still waits.
                if !self.session.joining() {
                    self.chosen = Chosen::default();
                }
                let effects = self.session.join(target);
                if self.session.elsewhere().is_some() && !self.session.joining() {
                    // Nothing comes of it before they have answered, and that can take as long
                    // as they like. The call opens the camera again.
                    self.test_camera(false);
                }
                effects
            }
            Command::TakeOver => self.session.take_over(),
            Command::Dismiss => {
                self.session.dismiss();
                // These two are still being worked on, and clear themselves.
                self.problems.retain(|problem| {
                    matches!(problem, Problem::Connection(_) | Problem::NotSent(_))
                });
                vec![]
            }
            Command::Leave => self.session.leave(),
            Command::EndForEveryone => self.session.end(),
            Command::Decline(call) => self.session.decline(&call),
            Command::Stay => self.session.stay(),
            Command::NoticeShown(transcript, shown) => {
                let now = self.now();
                self.session.notice_shown(&transcript, shown, now);
                vec![]
            }
            Command::OptOut(transcript, out) => {
                if out {
                    self.kept_out.insert(transcript.clone());
                    self.let_in = None;
                } else {
                    self.let_in = Some(transcript.clone());
                }
                self.choices.send_replace(Some((transcript, out)));
                vec![]
            }
            Command::TranscribeAgain => {
                if let Some((_, dictation)) = &self.dictation {
                    dictation.again();
                }
                vec![]
            }
            Command::Mute(false) if !self.rights.speak => {
                self.problem(Problem::NotPermitted(Source::Microphone));
                vec![]
            }
            Command::Mute(muted) => {
                // In a call it is about that one. Whoever unmutes themselves there while they
                // wait for another one has said nothing about the other.
                if muted || self.session.call().is_none() {
                    self.chosen.muted = Some(muted);
                }
                self.media.muted = muted;
                // Nobody expects to talk while hearing nothing.
                if !muted {
                    self.chosen.deafened = false;
                    if self.media.deafened {
                        self.set_deafened(false);
                    }
                }
                self.apply_microphone();
                vec![]
            }
            Command::Deafen(deafened) => {
                self.chosen.deafened = deafened;
                if deafened {
                    self.chosen.muted = Some(true);
                }
                self.set_deafened(deafened);
                self.media.muted |= deafened;
                self.apply_microphone();
                vec![]
            }
            Command::Talk(talking) => {
                self.talking = talking;
                self.apply_microphone();
                vec![]
            }
            Command::Interrupted(interrupted) => {
                self.interrupted = interrupted;
                self.apply_sound();
                self.apply_microphone();
                vec![]
            }
            Command::Camera(on) => {
                if !on || self.session.call().is_none() {
                    self.chosen.camera = Some(on);
                }
                if on {
                    self.governor.camera_restarted();
                }
                self.set_camera(on);
                vec![]
            }
            Command::Share(source) => {
                self.start_sharing(source);
                vec![]
            }
            Command::StopSharing => {
                self.stop_sharing();
                vec![]
            }
            Command::UndoReduction => {
                match self.governor.undo() {
                    Stage::Full => {}
                    Stage::Reduced => self.publish_camera(),
                    Stage::AudioOnly => self.set_camera(true),
                }
                vec![]
            }
            Command::ReduceVideo(may) => {
                self.may_reduce = may;
                vec![]
            }
            Command::Show(tile, size) => {
                self.shared.tiles.set_visible(&tile, size.is_some());
                if let TileKey::Remote(track) = tile {
                    match size {
                        Some(size) => self.shown.insert(track.clone(), size),
                        None => self.shown.remove(&track),
                    };
                    if let Some(connection) = &self.connection {
                        connection.show(&track, size);
                    }
                }
                vec![]
            }
            Command::Volume(user, volume) => {
                self.volumes.insert(user, volume.clamp(0.0, 2.0));
                self.apply_volumes();
                vec![]
            }
            Command::Settings(settings) => {
                self.apply_settings(*settings);
                vec![]
            }
            Command::TestMicrophone(on) => {
                self.testing_microphone = on;
                self.follow_voice();
                vec![]
            }
            Command::TestCamera(on) => {
                self.test_camera(on);
                vec![]
            }
        };
        self.carry_out(effects);
    }

    fn server(&mut self, event: ServerEvent) {
        if let ServerEvent::Call(call) = &event {
            self.note_clock(call);
        }
        let now = self.now();
        let effects = self.session.server(event, now);
        self.carry_out(effects);
        self.follow_server();
        self.follow_roster();
    }

    fn note_clock(&mut self, call: &CallSnapshot) {
        self.server_offset = Some(call.server_now as i64 - self.now() as i64);
    }

    fn done(&mut self, done: Done) {
        let now = self.now();
        let effects = match done {
            Done::Claimed(epoch, answer) => {
                if let Ok(joined) = &answer {
                    self.note_clock(&joined.call);
                }
                let effects = self.session.claimed(epoch, answer, now);
                self.follow_roster();
                effects
            }
            Done::Granted(epoch, answer) => {
                let is_down = |link: Link| !matches!(link, Link::Connected | Link::Resuming);
                if answer == Err(Refusal::Unreachable) && self.session.link().is_some_and(is_down) {
                    self.unconnected(TransportError::Unreachable("no new grant".into()));
                }
                let server_now = self.server_now();
                self.session.granted(epoch, answer, server_now, now)
            }
            Done::Reported(epoch, answer) => self.session.reported(epoch, answer, now),
            Done::Connected(epoch, link, answer) => {
                if link != self.link {
                    // Replaced or left while it was connecting.
                    if let Ok(connection) = answer {
                        close(connection);
                    }
                    return;
                }
                match answer {
                    Ok(connection) => {
                        if let Some(old) = self.connection.replace(connection) {
                            old.set_muted(true);
                            close(old);
                        }
                        let (publisher, mut jobs) =
                            mpsc::unbounded_channel::<BoxFuture<'static, ()>>();
                        self.publisher = Some(publisher);
                        tokio::spawn(async move {
                            while let Some(job) = jobs.recv().await {
                                // The connection is dropped, and nothing more may begin in that
                                // room: publishing alone opens the microphone of a phone.
                                if jobs.is_closed() {
                                    return;
                                }
                                job.await;
                            }
                        });
                        self.solve(Problem::CONNECTION);
                        self.connected();
                        self.session.link_event(epoch, LinkEvent::Connected, now)
                    }
                    Err(error) => {
                        let event = match error {
                            TransportError::Unauthorized => LinkEvent::Unauthorized,
                            TransportError::Unreachable(_) => LinkEvent::Lost,
                        };
                        self.unconnected(error);
                        self.session.link_event(epoch, event, now)
                    }
                }
            }
            Done::Link(epoch, link, event) => {
                if link != self.link {
                    return;
                }
                if matches!(event, LinkEvent::Lost | LinkEvent::Unauthorized) {
                    // What it published is gone with it. A new one starts over.
                    self.drop_connection();
                }
                self.session.link_event(epoch, event, now)
            }
            Done::Microphone(link, answer) => {
                match answer {
                    // The right to speak can be gone by now.
                    _ if link != self.link || !self.rights.speak => {}
                    Ok(sink) => {
                        self.is_published = true;
                        self.solve(Problem::NotSent(Source::Microphone).kind());
                        // It can have changed while this was on its way.
                        if let Some(connection) = &self.connection {
                            connection.set_muted(self.is_muted());
                        }
                        if let Some(voice) = &self.voice {
                            voice.send_to(Some(sink));
                        }
                    }
                    Err(error) => {
                        (self.opened, self.is_published) = (false, false);
                        self.not_sent(Source::Microphone, &error);
                    }
                }
                vec![]
            }
            Done::CameraSink(link, request, answer) => {
                if link == self.link && request == self.camera_request && self.media.camera {
                    match answer {
                        Ok(sink) => {
                            self.solve(Problem::NotSent(Source::Camera).kind());
                            self.camera_path.send_to(Some(sink));
                        }
                        Err(error) => {
                            self.camera_path.send_to(None);
                            self.not_sent(Source::Camera, &error);
                        }
                    }
                }
                vec![]
            }
            Done::CameraOpen(request, answer) => {
                // A cancelled one is dropped here, which closes the camera.
                if request == self.camera_request && self.uses_camera() {
                    match answer {
                        Ok(camera) => {
                            self.camera = Some(camera);
                            self.solve(2);
                        }
                        Err(error) => {
                            self.set_camera(false);
                            self.test_camera(false);
                            self.problem(Problem::Camera(error));
                        }
                    }
                }
                vec![]
            }
            Done::CameraSlow(request) => {
                if request == self.camera_request && self.uses_camera() {
                    self.set_camera(false);
                    self.test_camera(false);
                    self.problem(Problem::BackgroundTooSlow);
                }
                vec![]
            }
            Done::Cameras(cameras) => {
                self.cameras = cameras;
                vec![]
            }
            Done::ShareSinks(link, request, answer) => {
                if link == self.link && request == self.share_request && self.media.sharing {
                    match answer {
                        Ok(sinks) => self.send_share(sinks),
                        Err(error) => self.share_failed(ShareError::Failed(error.to_string())),
                    }
                }
                vec![]
            }
            Done::ShareMoved(link, request, answer) => {
                if link == self.link && request == self.share_request && self.media.sharing {
                    match answer {
                        Ok(sink) => self.share_slot.open(sink),
                        Err(error) => self.share_failed(ShareError::Failed(error.to_string())),
                    }
                }
                vec![]
            }
            Done::ShareOpen(request, answer) => {
                if request == self.share_request && self.has_share() {
                    match answer {
                        Ok(capture) => {
                            self.share = Some(capture);
                            self.start_share_sound();
                        }
                        Err(error) => self.share_failed(error),
                    }
                } else if let Ok(capture) = answer {
                    // Stopped while it was starting.
                    release(capture);
                }
                vec![]
            }
            Done::ShareChosen(request) => {
                if request == self.share_request && self.share_asks {
                    self.announce_share();
                }
                vec![]
            }
            Done::ShareSound(request, answer) => {
                if request == self.share_request && self.media.sharing {
                    if let Err(error) = &answer {
                        self.problem(Problem::ShareSound(error.clone()));
                    }
                    self.share_sound = Some(answer);
                } else if let Ok(sound) = answer {
                    release(sound.keep);
                }
                vec![]
            }
            Done::ShareTold(name, answer) => {
                if self.share_name.as_ref() == Some(&name) {
                    match answer {
                        Ok(true) => {}
                        Ok(false) => self.share_failed(ShareError::Replaced),
                        Err(Refusal::Forbidden) => {
                            self.stop_sharing();
                            self.problem(Problem::NotPermitted(Source::Share));
                        }
                        Err(why) => self.share_failed(ShareError::Failed(why.to_string())),
                    }
                }
                vec![]
            }
            Done::ShareEnded(request, error) => {
                if request == self.share_request && self.has_share() {
                    self.share_failed(error);
                }
                vec![]
            }
            Done::Transcriber(number, state) => {
                if number == self.dictations
                    && let Some((transcript, _)) = &self.dictation
                {
                    if state == TranscriberState::KeptOut {
                        // Chosen on another device, or before a restart.
                        self.kept_out.insert(transcript.clone());
                    }
                    self.dictated = state;
                }
                vec![]
            }
            Done::OptedOut(transcript, out, agreed) => {
                if !out
                    && self
                        .let_in
                        .take_if(|wanted| *wanted == transcript)
                        .is_some()
                    && agreed
                {
                    self.kept_out.remove(&transcript);
                }
                vec![]
            }
            Done::Stats(link, sample) => {
                if link == self.link {
                    self.judge(&sample);
                    *lock(&self.shared.link) = sample;
                }
                vec![]
            }
        };
        self.carry_out(effects);
    }

    fn tick(&mut self) {
        let now = self.now();
        let effects = self.session.tick(now);
        self.carry_out(effects);
        *lock(&self.shared.microphone) = self.voice.as_ref().map_or(0.0, Voice::level);
        self.watch_devices();
        self.send_again(now);
        if now >= self.next_sample
            && self.session.link() == Some(Link::Connected)
            && let Some(connection) = self.connection.clone()
        {
            self.next_sample = now + SAMPLE_MS;
            let link = self.link;
            self.spawn(
                Box::pin(async move { connection.stats().await }),
                move |sample| Done::Stats(link, sample),
            );
        }
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let control = &self.hosts.control;
            let decodes = self.hosts.transport.decodes();
            match effect {
                Effect::Claim {
                    epoch,
                    target,
                    takeover,
                } => {
                    let control = Arc::clone(control);
                    let mut answer = control.join(target, takeover, decodes);
                    let answer = async move {
                        match tokio::time::timeout(ATTEMPT, &mut answer).await {
                            Ok(answer) => answer,
                            Err(_) => {
                                // A seat that still arrives is for nobody.
                                tokio::spawn(async move {
                                    if let Ok(late) = answer.await {
                                        control.leave(late.call.id, late.generation).await;
                                    }
                                });
                                Err(Refusal::Unreachable)
                            }
                        }
                    };
                    self.spawn(Box::pin(answer), move |answer| Done::Claimed(epoch, answer));
                }
                Effect::FetchGrant { epoch, call, seat } => {
                    let answer = control.grant(call, seat);
                    let answer = async move {
                        tokio::time::timeout(ATTEMPT, answer)
                            .await
                            .unwrap_or(Err(Refusal::Unreachable))
                    };
                    self.spawn(Box::pin(answer), move |answer| Done::Granted(epoch, answer));
                }
                Effect::Report { epoch, call, seat } => {
                    self.spawn(control.connected(call, seat), move |answer| {
                        Done::Reported(epoch, answer)
                    });
                }
                Effect::Connect { epoch, grant } => self.connect(epoch, grant),
                Effect::Disconnect => self.drop_connection(),
                Effect::StartMedia => self.start_media(),
                Effect::StopMedia => self.stop_media(),
                Effect::Leave { call, seat } => {
                    tokio::spawn(control.leave(call, seat));
                }
                Effect::End { call, seat } => {
                    let control = Arc::clone(control);
                    tokio::spawn(async move {
                        // If it goes on for the others, we are out of it anyway.
                        if control.end(call.clone()).await.is_err() {
                            control.leave(call, seat).await;
                        }
                    });
                }
                Effect::Decline(call) => {
                    tokio::spawn(control.decline(call));
                }
                Effect::Stay { call, seat } => {
                    tokio::spawn(control.stay(call, seat));
                }
            }
        }
    }

    // The connection.

    fn connect(&mut self, epoch: Epoch, grant: Grant) {
        // Whatever else is on its way to a room no longer counts.
        self.link += 1;
        let link = self.link;
        self.apply_rights(grant.rights);
        let (events, mut inbox) = mpsc::unbounded_channel();
        let done = self.done.clone();
        tokio::spawn(async move {
            while let Some(event) = inbox.recv().await {
                if done.send(Done::Link(epoch, link, event)).is_err() {
                    return;
                }
            }
        });
        let media = Arc::clone(&self.shared) as Arc<dyn RemoteMedia>;
        let connecting = self.hosts.transport.connect(grant, media, events);
        let attempt = async move {
            tokio::time::timeout(ATTEMPT, connecting)
                .await
                .unwrap_or_else(|_| {
                    let reason = format!("no answer within {} seconds", ATTEMPT.as_secs());
                    Err(TransportError::Unreachable(reason))
                })
        };
        self.spawn(Box::pin(attempt), move |answer| {
            Done::Connected(epoch, link, answer)
        });
    }

    /// Shows that an attempt failed. The session decides what happens next.
    fn unconnected(&mut self, error: TransportError) {
        log::warn!("could not join the call: {error}");
        self.problem(Problem::Connection(error));
    }

    /// Nothing more goes into it from here on, and then it closes. That can take a while, and
    /// somebody can be in that room who was shut out of the call.
    fn drop_connection(&mut self) {
        self.link += 1;
        self.publisher = None;
        self.is_published = false;
        if let Some(voice) = &self.voice {
            voice.send_to(None);
        }
        self.camera_path.send_to(None);
        if let Some(connection) = self.connection.take() {
            // Where the system records by itself, this is what stops it.
            connection.set_muted(true);
            close(connection);
        }
        if self.has_share() {
            // The capture writes into the room that is gone, so it starts over.
            self.stop_sharing();
            if self.session.call().is_some() {
                self.problem(Problem::Share(ShareError::Disconnected));
            }
        }
        self.shared.mixer.clear();
        self.quality = None;
    }

    /// Publishes everything that is on. Also after a reconnect.
    fn connected(&mut self) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.meter = LinkMeter::default();
        self.next_sample = self.now() + SAMPLE_MS;
        self.follow_roster();
        connection.set_deafened(self.media.deafened || self.interrupted);
        connection.set_muted(self.is_muted());
        self.opened = false;
        for (track, size) in &self.shown {
            connection.show(track, Some(*size));
        }
        self.publish_microphone();
        if self.media.camera {
            self.publish_camera();
        }
    }

    /// Follows what the server decides about us during the call.
    fn follow_server(&mut self) {
        if let Some(rights) = self.session.own().and_then(|row| row.rights) {
            self.apply_rights(rights);
        }
        if !self.media.sharing {
            return;
        }
        let sharer = self.session.call().and_then(|call| call.sharer.as_ref());
        let is_ours = sharer == Some(&self.user);
        let known = self.session.own().and_then(|row| row.share.as_ref());
        // Only after the server knew about our share. Before that, this is the one that ours is
        // about to replace. The stream leaves out states in between, so we may never see
        // ourselves there, and whoever replaced us can have stopped again.
        if !is_ours && known.is_some() && known == self.share_name.as_ref() {
            self.share_failed(ShareError::Replaced);
        }
    }

    /// The media server applies these to a running connection by itself. This
    /// closes the devices, says why, and sends again once it may.
    fn apply_rights(&mut self, rights: Rights) {
        let old = std::mem::replace(&mut self.rights, rights);
        let refused = Problem::NotPermitted;
        if rights.speak && !old.speak {
            self.solve(refused(Source::Microphone).kind());
            self.publish_microphone();
        } else if !rights.speak && old.speak {
            self.media.muted = true;
            // A key that is still down doesn't count once they may speak again.
            self.talking = false;
            self.apply_microphone();
            if let Some(voice) = &self.voice {
                voice.send_to(None);
            }
            self.unpublish(Source::Microphone);
            (self.opened, self.is_published) = (false, false);
            self.solve(Problem::NotSent(Source::Microphone).kind());
            self.problem(refused(Source::Microphone));
        }
        if rights.camera && !old.camera {
            self.solve(refused(Source::Camera).kind());
        } else if !rights.camera && self.media.camera {
            self.set_camera(false);
            self.problem(refused(Source::Camera));
        }
        if rights.share && !old.share {
            self.solve(refused(Source::Share).kind());
        } else if !rights.share && self.has_share() {
            self.stop_sharing();
            self.problem(refused(Source::Share));
        }
    }

    fn publish_microphone(&mut self) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if !self.rights.speak {
            return;
        }
        if self.hosts.transport.records() {
            // The system asks the person when it opens, and shows that it is open. So
            // only once they want to be heard, and whoever only listens is never asked.
            // For push-to-talk it opens before the first press, and sends silence: that
            // press would lose its first words otherwise.
            if self.opened || !self.may_be_heard() {
                return;
            }
            self.opened = true;
        }
        let (link, muted) = (self.link, self.is_muted());
        self.in_order(
            Box::pin(async move { connection.publish_microphone(muted).await }),
            move |answer| Some(Done::Microphone(link, answer)),
        );
    }

    fn not_sent(&mut self, source: Source, error: &TransportError) {
        log::warn!("could not send the {source:?}: {error}");
        self.problem(Problem::NotSent(source));
        self.send_again_at = Some(self.now() + SEND_AGAIN_MS);
    }

    fn send_again(&mut self, now: u64) {
        if self.send_again_at.is_none_or(|at| now < at) {
            return;
        }
        self.send_again_at = None;
        // A new connection sends everything anyway.
        if self.session.link() != Some(Link::Connected) {
            return;
        }
        if self
            .problems
            .contains(&Problem::NotSent(Source::Microphone))
        {
            self.publish_microphone();
        }
        if self.problems.contains(&Problem::NotSent(Source::Camera)) {
            self.publish_camera();
        }
    }

    /// Notices a camera or a sound output that is gone. Microphones, speakers
    /// and shared pictures report it by themselves.
    fn watch_devices(&mut self) {
        if self.camera.as_ref().is_some_and(|open| open.broken.get()) {
            // Another camera could show what nobody meant to show.
            self.set_camera(false);
            self.test_camera(false);
            self.problem(Problem::Camera(DeviceError::Missing));
        }
        if let Some(Ok(sound)) = &self.share_sound
            && sound.broken.get()
        {
            let error = ShareError::Failed("the system's sound can't be recorded any more".into());
            self.share_sound = Some(Err(error.clone()));
            self.unpublish(Source::ShareSound);
            self.problem(Problem::ShareSound(error));
        }
    }

    fn follow_roster(&mut self) {
        if let Some(connection) = &self.connection {
            connection.admit(self.session.admitted().into_iter().collect());
        }
        self.apply_volumes();
        self.follow_viewers();
    }

    fn apply_volumes(&self) {
        for row in self.session.others() {
            if let Some(volume) = self.volumes.get(&row.user) {
                let track = TrackKey {
                    seat: row.identity.clone(),
                    source: Source::Microphone,
                };
                self.shared.mixer.set_line_volume(track, *volume);
            }
        }
        if self.hosts.transport.records()
            && let Some(connection) = &self.connection
        {
            let is_hushed = |user: &UserId| self.volumes.get(user) == Some(&0.0);
            let hushed = self.session.others().filter(|row| is_hushed(&row.user));
            connection.hush(hushed.map(|row| row.identity.clone()).collect());
        }
    }

    fn judge(&mut self, sample: &LinkSample) {
        self.quality = self.meter.measure(sample);
        let camera = self.media.camera && self.may_reduce;
        match self.governor.sample(self.quality, camera) {
            Some(Stage::Reduced) => self.publish_camera(),
            Some(Stage::AudioOnly) => self.set_camera(false),
            _ => {}
        }
    }

    // Sound.

    fn start_media(&mut self) {
        self.governor = Governor::default();
        self.problems.clear();
        self.reported = None;
        self.talking = false;
        self.hold = Arc::default();
        // The first grant says it for certain.
        let rights = self.session.own().and_then(|row| row.rights);
        self.rights = rights.unwrap_or(Rights::ALL);
        if !self.rights.speak {
            self.problem(Problem::NotPermitted(Source::Microphone));
        }
        let muted = self.chosen.muted.unwrap_or(self.settings.join_muted);
        self.media = MediaFlags {
            muted: muted || !self.rights.speak,
            deafened: self.chosen.deafened,
            ..MediaFlags::default()
        };
        self.apply_sound();
        self.shared.mixer.set_volume(self.settings.output_volume);
        self.follow_voice();
        self.apply_microphone();
        // Whoever hid their room must not show it because of a setting from before.
        let is_safe = || {
            self.settings.background_effect == BackgroundEffect::None
                || self.hosts.effects.segmenter().is_some()
        };
        let as_set = self.settings.join_with_camera && is_safe();
        if self.chosen.camera.unwrap_or(as_set) {
            self.set_camera(true);
        }
        if !self.media.camera {
            self.test_camera(false);
        }
    }

    fn stop_media(&mut self) {
        self.set_camera(false);
        self.stop_sharing();
        self.media = MediaFlags::default();
        self.talking = false;
        self.reports.send_replace(None);
        self.shares.send_replace(None);
        self.rights = Rights::ALL;
        self.send_again_at = None;
        self.governor = Governor::default();
        self.quality = None;
        self.speaking = false;
        self.shared.mixer.clear();
        self.shared.tiles.clear();
        self.shown.clear();
        self.follow_voice();
        self.problems
            .retain(|problem| !matches!(problem, Problem::Connection(_) | Problem::NotSent(_)));
    }

    /// Devices are open during a call and while the settings page tests them.
    fn follow_voice(&mut self) {
        let wanted = self.session.call().is_some() || self.testing_microphone;
        if !wanted {
            self.voice = None;
            self.speaking = false;
        } else if self.voice.is_none() {
            let started = Voice::start(VoiceOptions {
                host: Arc::clone(&self.hosts.audio),
                playback: Arc::clone(&self.shared.mixer) as Arc<dyn Playback>,
                processor: (self.hosts.processor)(),
                isolation: Box::new(Disabled),
                settings: self.settings.clone(),
                events: self.tell_voice.clone(),
            });
            match started {
                Ok(voice) => self.voice = Some(voice),
                Err(error) => {
                    self.problem(Problem::Microphone(DeviceError::Failed(error.to_string())))
                }
            }
        }
    }

    fn transmitting(&self) -> bool {
        self.may_be_heard() && (!self.settings.push_to_talk || self.talking)
    }

    /// The same, whether or not the key of push-to-talk is down.
    fn may_be_heard(&self) -> bool {
        self.session.call().is_some()
            && !self.session.holds_sound()
            && !self.interrupted
            && !self.media.muted
            && !self.media.deafened
    }

    /// Lets our sound go once the notice about a transcript has stood.
    fn follow_notice(&mut self) {
        if self.session.call().is_none() {
            return;
        }
        let held = self.session.holds_sound() || self.interrupted;
        if self.hold.swap(held, Ordering::Relaxed) != held {
            self.apply_microphone();
        }
    }

    /// Sends our voice to the transcriber once the notice has stood, unless the
    /// person keeps it out, and only while the call could hear it too.
    fn follow_dictation(&mut self) {
        let wanted = self
            .session
            .transcription()
            .filter(|about| {
                about.notice == TranscriptNotice::Stood && self.hosts.transcriber.is_some()
            })
            .map(|about| &about.transcript)
            .filter(|transcript| !self.kept_out.contains(transcript))
            .cloned();
        if self.dictation.as_ref().map(|(transcript, _)| transcript) != wanted.as_ref() {
            self.dictation = None;
            self.dictated = TranscriberState::Off;
            self.dictations += 1;
            if let Some(transcript) = wanted
                && let Some(dial) = &self.hosts.transcriber
            {
                let (control, about) = (Arc::clone(&self.hosts.control), transcript.clone());
                let (done, number) = (self.done.clone(), self.dictations);
                let dictation = Dictation::start(
                    Arc::clone(dial),
                    move || control.audio_ticket(about.clone()),
                    move |state| {
                        let _ = done.send(Done::Transcriber(number, state));
                    },
                );
                self.dictation = Some((transcript, dictation));
            }
            if let Some(voice) = &self.voice {
                voice.tap(self.dictation.as_ref().map(|(_, new)| new.sink()));
            }
        }
        if let Some((_, dictation)) = &self.dictation {
            dictation.set_open(self.transmitting() && self.is_heard());
        }
    }

    /// Whether the call gets what the microphone sends. While a connection is being repaired or
    /// made anew, somebody would be written down whom nobody hears.
    fn is_heard(&self) -> bool {
        self.is_published && self.session.link() == Some(Link::Connected)
    }

    fn transcriber(&self) -> TranscriberState {
        match self.session.transcription() {
            None => TranscriberState::Off,
            Some(about) if self.kept_out.contains(&about.transcript) => TranscriberState::KeptOut,
            Some(_) if self.hosts.transcriber.is_none() => {
                TranscriberState::Stopped(StoppedBecause::Unsupported)
            }
            Some(_) => self.dictated,
        }
    }

    fn apply_microphone(&mut self) {
        if let Some(voice) = &self.voice {
            voice.transmit(self.transmitting());
        }
        if let Some(connection) = &self.connection {
            connection.set_muted(self.is_muted());
        }
        if self.hosts.transport.records() {
            self.publish_microphone();
        }
    }

    /// Whether the track is stopped. Push-to-talk and the notice about a transcript
    /// send silence instead, which costs next to nothing and starts without a delay.
    /// That is no use where the system records by itself.
    fn is_muted(&self) -> bool {
        let silent = self.hosts.transport.records() && !self.transmitting();
        self.media.muted || self.interrupted || silent
    }

    fn set_deafened(&mut self, deafened: bool) {
        self.media.deafened = deafened;
        self.apply_sound();
    }

    fn apply_sound(&self) {
        let silent = self.media.deafened || self.interrupted;
        self.shared.mixer.set_deafened(silent);
        if let Some(connection) = &self.connection {
            connection.set_deafened(silent);
        }
    }

    fn voice_event(&mut self, event: VoiceEvent) {
        match event {
            VoiceEvent::Devices(list) => self.devices = list,
            VoiceEvent::Speaking(speaking) => self.speaking = speaking,
            VoiceEvent::Suppression(level) => self.suppression = Some(level),
            VoiceEvent::Input(Ok(())) => self.solve(0),
            VoiceEvent::Output(Ok(())) => self.solve(1),
            VoiceEvent::Input(Err(error)) => self.problem(Problem::Microphone(error)),
            VoiceEvent::Output(Err(error)) => self.problem(Problem::Speaker(error)),
        }
    }

    // The camera.

    fn set_camera(&mut self, on: bool) {
        if on == self.media.camera || on && self.session.call().is_none() {
            return;
        }
        if on && !self.rights.camera {
            self.problem(Problem::NotPermitted(Source::Camera));
            return;
        }
        if on && !self.covers_background() {
            self.problem(Problem::BackgroundUnavailable);
            return;
        }
        self.media.camera = on;
        if on {
            // Whoever looked at themselves before has it open already.
            if !std::mem::take(&mut self.testing_camera) {
                self.open_camera();
            }
            self.publish_camera();
        } else {
            self.close_camera();
            self.unpublish(Source::Camera);
            self.solve(Problem::NotSent(Source::Camera).kind());
        }
    }

    fn close_camera(&mut self) {
        self.camera_request += 1;
        self.camera = None;
        self.camera_path.send_to(None);
        self.shared.tiles.blank(&TileKey::OwnCamera);
    }

    /// Returns false if the person's background has to be covered and can't be.
    fn covers_background(&self) -> bool {
        let anew = !self.uses_camera();
        let effects = &*self.hosts.effects;
        self.camera_path.apply(&self.settings, effects, anew)
    }

    fn uses_camera(&self) -> bool {
        self.media.camera || self.testing_camera
    }

    /// In a call, the camera is what others see.
    fn test_camera(&mut self, on: bool) {
        if on == self.testing_camera || on && self.session.call().is_some() {
            return;
        }
        if on && !self.covers_background() {
            self.problem(Problem::BackgroundUnavailable);
            return;
        }
        self.testing_camera = on;
        if on {
            self.open_camera();
        } else {
            self.close_camera();
        }
    }

    fn open_camera(&mut self) {
        self.camera_request += 1;
        // Closed first: most cameras open only once.
        let old = self.camera.take();
        let request = self.camera_request;
        let host = Arc::clone(&self.hosts.camera);
        let id = self.settings.camera_device_id.clone();
        let size = camera_encoding(self.settings.video_resolution, Stage::Full).capture;
        let path = self.camera_path.clone();
        let shared = Arc::clone(&self.shared);
        let done = self.done.clone();
        self.block(move || {
            drop(old);
            let mut told = false;
            let sink = Box::new(move |frame: &mut I420Frame| {
                let show = |view: &SelfView<'_>| shared.tiles.push(&TileKey::OwnCamera, view);
                if path.picture(frame, show) && !std::mem::replace(&mut told, true) {
                    let _ = done.send(Done::CameraSlow(request));
                }
            });
            Done::CameraOpen(request, host.open(id.as_deref(), size, sink))
        });
        let host = Arc::clone(&self.hosts.camera);
        self.block(move || Done::Cameras(host.devices()));
    }

    fn publish_camera(&mut self) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if !self.media.camera {
            return;
        }
        let encoding = camera_encoding(self.settings.video_resolution, self.governor.stage());
        let (link, request) = (self.link, self.camera_request);
        self.in_order(
            Box::pin(async move { connection.publish_camera(encoding).await }),
            move |answer| Some(Done::CameraSink(link, request, answer)),
        );
    }

    fn unpublish(&self, source: Source) {
        if let Some(connection) = self.connection.clone() {
            self.in_order(
                Box::pin(async move { connection.unpublish(source).await }),
                |()| None,
            );
        }
    }

    // Sharing.

    fn start_sharing(&mut self, source: SourceId) {
        if self.connection.is_none() {
            return;
        }
        if !self.rights.share {
            self.problem(Problem::NotPermitted(Source::Share));
            return;
        }
        // A new one replaces our own, or a question that still stands there.
        self.stop_sharing();
        self.solve(3);
        self.solve(4);
        self.share_request += 1;
        self.share_slot = ShareSlot::default();
        self.share_over = Arc::default();
        self.share_source = Some(source);
        if self.is_asked_first() {
            // They can look around for as long as they like, and then choose nothing. Until they
            // have chosen, whoever shares now goes on, and nobody hears our sound.
            self.share_asks = true;
            self.capture_share();
        } else {
            self.announce_share();
        }
    }

    /// Whether the system lets the person choose once the capture has begun.
    fn is_asked_first(&self) -> bool {
        self.share_source == Some(SourceId::SystemPicker) && self.hosts.share.asks_while_starting()
    }

    /// Whether there is a share of ours, also one that nobody knows of yet.
    fn has_share(&self) -> bool {
        self.media.sharing || self.share_asks
    }

    /// From here on the server and the room know of our share.
    fn announce_share(&mut self) {
        let Some(connection) = self.connection.clone() else {
            self.share_failed(ShareError::Disconnected);
            return;
        };
        self.share_asks = false;
        self.share_name = Some(ShareId(format!("share-{}", self.share_request)));
        self.tell_share(true);
        self.media.sharing = true;
        self.share_codec = share_codec(self.settings.screen_codec, self.codecs());
        let (link, request) = (self.link, self.share_request);
        let profile = self.share_profile();
        let audio = self.settings.stream_audio
            && self.hosts.share.system_audio() != SystemAudio::Unsupported;
        self.in_order(
            Box::pin(async move {
                let picture = connection.publish_share(profile).await?;
                let sound = match audio {
                    true => Some(connection.publish_share_audio().await),
                    false => None,
                };
                Ok((picture, sound))
            }),
            move |sinks| Some(Done::ShareSinks(link, request, sinks)),
        );
    }

    fn tell_share(&self, on: bool) {
        if let (Some(name), Some((call, seat))) = (self.share_name.clone(), self.session.seat()) {
            self.shares.send_replace(Some((call, seat, name, on)));
        }
    }

    fn share_profile(&self) -> ShareProfile {
        share_profile(
            self.settings.stream_resolution,
            self.settings.stream_frame_rate,
            self.share_codec,
        )
    }

    /// What everyone in the call can show.
    fn codecs(&self) -> &[VideoCodec] {
        self.session.call().map_or(&[][..], |call| &call.codecs[..])
    }

    /// Moves a running share to another codec when someone comes who can't show
    /// it. It never moves back: each move interrupts the picture for a moment,
    /// and people come and go.
    fn follow_viewers(&mut self) {
        if !self.media.sharing
            || self.share_codec == VideoCodec::Vp8
            || self.codecs().contains(&self.share_codec)
        {
            return;
        }
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.share_codec = share_codec(self.settings.screen_codec, self.codecs());
        let (link, request) = (self.link, self.share_request);
        let profile = self.share_profile();
        self.in_order(
            Box::pin(async move { connection.publish_share(profile).await }),
            move |sink| Some(Done::ShareMoved(link, request, sink)),
        );
    }

    /// The room is ready to take the picture. The capture runs already if the system asked.
    fn send_share(&mut self, (picture, sound): ShareSinks) {
        self.share_slot.open(picture);
        self.share_sink = sound;
        if self.share.is_some() {
            self.start_share_sound();
        } else if !self.is_asked_first() {
            self.capture_share();
        }
    }

    fn capture_share(&mut self) {
        let Some(source) = self.share_source else {
            return;
        };
        let slot = self.share_slot.clone();
        let request = self.share_request;
        let profile = self.share_profile();
        let host = Arc::clone(&self.hosts.share);
        let shared = Arc::clone(&self.shared);
        let done = self.done.clone();
        self.block(move || {
            let mut told = false;
            let sink = Box::new(move |event: ShareEvent<'_>| match event {
                ShareEvent::Picture(frame) => {
                    if !std::mem::replace(&mut told, true) {
                        let _ = done.send(Done::ShareChosen(request));
                    }
                    slot.push(frame, || {
                        if !matches!(frame, Picture::I420(_)) {
                            shared.tiles.push(&TileKey::OwnShare, &OwnShare(frame));
                        }
                    });
                }
                ShareEvent::Ended(error) => {
                    let _ = done.send(Done::ShareEnded(request, error));
                }
            });
            Done::ShareOpen(request, host.start(source, profile, sink))
        });
    }

    /// Only after the pictures, and in a job of its own: it can take seconds, and a share that is
    /// stopped meanwhile closes its capture at once.
    fn start_share_sound(&mut self) {
        match self.share_sink.take() {
            None => {}
            Some(Err(error)) => {
                let error = ShareError::Failed(error.to_string());
                self.problem(Problem::ShareSound(error.clone()));
                self.share_sound = Some(Err(error));
            }
            Some(Ok(sink)) => {
                let request = self.share_request;
                let host = Arc::clone(&self.hosts.share);
                let (hold, over) = (Arc::clone(&self.hold), Arc::clone(&self.share_over));
                self.block(move || {
                    let sound = host.start_audio(Arc::new(HeldSound { hold, over, sink }));
                    Done::ShareSound(request, sound)
                });
            }
        }
    }

    fn stop_sharing(&mut self) {
        if !self.has_share() {
            return;
        }
        self.share_request += 1;
        self.share_slot.close();
        self.share_over.store(true, Ordering::Relaxed);
        self.share_sink = None;
        if let Some(capture) = self.share.take() {
            release(capture);
        }
        if let Some(Ok(sound)) = self.share_sound.take() {
            release(sound.keep);
        }
        if std::mem::take(&mut self.share_asks) {
            // Nobody has heard of it.
            return;
        }
        self.tell_share(false);
        self.share_name = None;
        self.media.sharing = false;
        self.shared.tiles.blank(&TileKey::OwnShare);
        self.unpublish(Source::Share);
        self.unpublish(Source::ShareSound);
    }

    fn share_failed(&mut self, error: ShareError) {
        self.stop_sharing();
        // Closing the picker is a choice, not a problem.
        if error != ShareError::Cancelled {
            self.problem(Problem::Share(error));
        }
    }

    // Settings, problems and the view.

    fn apply_settings(&mut self, settings: Settings) {
        let old = std::mem::replace(&mut self.settings, settings);
        self.shared.mixer.set_volume(self.settings.output_volume);
        if let Some(voice) = &self.voice {
            voice.apply(&self.settings);
        }
        if old.push_to_talk != self.settings.push_to_talk {
            self.talking = false;
        }
        self.apply_microphone();
        if !self.uses_camera() {
            return;
        }
        if !self.covers_background() {
            self.set_camera(false);
            self.test_camera(false);
            self.problem(Problem::BackgroundUnavailable);
            return;
        }
        let capture =
            |settings: &Settings| (settings.camera_device_id.clone(), settings.video_resolution);
        if capture(&old) != capture(&self.settings) {
            self.open_camera();
            self.publish_camera();
        }
    }

    fn problem(&mut self, problem: Problem) {
        self.solve(problem.kind());
        self.problems.push(problem);
    }

    fn solve(&mut self, kind: u8) {
        self.problems.retain(|problem| problem.kind() != kind);
    }

    /// Tells the server what changed, and the window.
    fn refresh(&mut self) {
        let joined = std::mem::replace(&mut self.joins, self.session.joining());
        if joined && !self.joins && self.session.call().is_none() {
            // The check was left open for the call that nothing came of.
            self.test_camera(false);
        }
        let told = MediaNews {
            muted: self.media.muted || self.interrupted,
            deafened: self.media.deafened,
            camera: self.media.camera,
        };
        if let Some((call, seat)) = self.session.seat()
            && self.reported != Some(told)
        {
            self.reported = Some(told);
            self.reports.send_replace(Some((call, seat, told)));
        }
        let view = self.view();
        self.publish.send_if_modified(|current| {
            let changed = *current != view;
            if changed {
                *current = view;
            }
            changed
        });
    }

    fn view(&self) -> CallView {
        let transmitting = self.transmitting();
        let speaking = self.shared.mixer.speaking();
        let call = self.session.call().cloned();
        let mut participants: Vec<_> = call
            .iter()
            .flat_map(|call| &call.participants)
            .map(|row| {
                let is_self = row.user == self.user;
                let mut row = row.clone();
                if is_self {
                    // Ours show at once, not when the server has them.
                    row.media = self.media;
                }
                let speaking = if is_self {
                    self.speaking
                } else {
                    speaking.iter().any(|track| {
                        track.source == Source::Microphone && track.seat == row.identity
                    })
                };
                ParticipantView {
                    row,
                    is_self,
                    speaking,
                }
            })
            .collect();
        participants.sort_by_key(|participant| {
            let media = participant.row.media;
            (!media.sharing, !media.camera, participant.row.joined_at)
        });
        CallView {
            phase: match self.session.link() {
                Some(Link::Connecting) => Phase::Connecting,
                Some(Link::Connected) => Phase::Connected,
                Some(Link::Resuming) => Phase::Resuming,
                Some(Link::Restarting) => Phase::Restarting,
                None if self.session.joining() => Phase::Joining,
                None => Phase::Idle,
            },
            call,
            participants,
            incoming: self.session.incoming().cloned().collect(),
            elsewhere: self.session.elsewhere().cloned(),
            other_device: self.session.on_another_device().map(|call| call.id.clone()),
            notice: self.session.notice(),
            refusal: self.session.refusal().cloned(),
            put_out: self.session.put_out().cloned(),
            transcription: self.session.transcription().cloned(),
            transcriber: self.transcriber(),
            media: self.media,
            previews: self.testing_camera,
            transmitting,
            interrupted: self.interrupted,
            sharing_sound: self
                .share_sound
                .as_ref()
                .and_then(|sound| sound.as_ref().ok())
                .map(|sound| sound.kind),
            sharing_codec: self.media.sharing.then_some(self.share_codec),
            quality: self.quality,
            reduction: self.governor.stage(),
            alone_seconds: self
                .session
                .alone_remaining(self.now())
                .map(|left| left.div_ceil(1_000) as u32),
            suppression: self.suppression,
            devices: self.devices.clone(),
            cameras: self.cameras.clone(),
            problems: self.problems.clone(),
        }
    }
}

/// Our own share, copied row by row for its small preview tile.
struct OwnShare<'a>(Picture<'a>);

impl DecodedPicture for OwnShare<'_> {
    fn size(&self) -> (u32, u32) {
        self.0.size()
    }
    fn write_bgra(&self, out: &mut [u8]) {
        let is_red_first = matches!(self.0, Picture::Rgba { .. });
        if let Picture::Bgra {
            stride,
            data,
            width,
            ..
        }
        | Picture::Rgba {
            stride,
            data,
            width,
            ..
        } = self.0
        {
            let row = width as usize * 4;
            for (to, from) in out
                .chunks_exact_mut(row.max(1))
                .zip(data.chunks(stride.max(1)))
            {
                to.copy_from_slice(&from[..row]);
                if is_red_first {
                    for pixel in to.as_chunks_mut::<4>().0 {
                        pixel.swap(0, 2);
                    }
                }
            }
        }
    }
}

/// Stopping can wait for a capture thread, which must not hold the driver up.
fn release(capture: Capture) {
    tokio::task::spawn_blocking(move || drop(capture));
}

fn close(connection: Arc<dyn Connection>) {
    tokio::spawn(async move { connection.close().await });
}

/// The channel's call, or a new one. In a conversation it rings the others.
pub fn channel_call(channel: ChannelId, kind: CallKind) -> JoinTarget {
    JoinTarget::Channel {
        channel,
        kind,
        ring: None,
    }
}

#[cfg(test)]
mod tests;
