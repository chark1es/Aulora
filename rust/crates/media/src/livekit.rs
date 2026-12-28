//! The media room over the LiveKit Rust SDK and its libwebrtc.
//!
//! Subscription is by hand: a stream is received only when its seat is in the
//! roster, and a picture only once its tile has been shown. The SDK repairs
//! short interruptions itself. When it gives up, the session asks the server
//! for a new grant, so the token that LiveKit refreshed is never used to get
//! back in.

pub mod trust;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::{FutureExt, Stream, StreamExt, future::BoxFuture};
use libwebrtc::{
    audio_frame::AudioFrame,
    audio_source::{AudioSourceOptions, RtcAudioSource, native::NativeAudioSource},
    audio_stream::native::NativeAudioStream,
    data_channel::DataChannelInit,
    native::{apm::AudioProcessingModule, yuv_helper},
    peer_connection::OfferOptions,
    peer_connection_factory::{
        IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration,
    },
    stats::RtcStats,
    video_frame::{BoxVideoFrame, I420Buffer, VideoFormatType, VideoFrame, VideoRotation},
    video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource},
    video_stream::native::NativeVideoStream,
};
use livekit::{
    // The room's events use the protocol's reasons, not the prelude's.
    DisconnectReason,
    options::{
        AudioEncoding, FecProtection, TrackPublishOptions, VideoCodec, VideoEncoding, VideoPreset,
    },
    prelude::*,
    rtc_engine::EngineError,
};
use livekit_signaling::SignalError;
use tokio::{sync::mpsc::UnboundedSender, task::AbortHandle};

use crate::{
    audio::{AudioSink, Processing, RATE, VoiceProcessor},
    control::{self, Grant, SeatIdentity},
    quality::{EncodedLayer, LinkSample, StreamStats},
    session::LinkEvent,
    transport::{Connection, RemoteMedia, Source, TrackKey, Transport, TransportError},
    video::{
        CameraEncoding, DecodedPicture, I420Frame, Picture, Planes, Rotation, ShareProfile,
        VideoSink, even, fit_within, turn,
    },
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 1.x's voice bitrate for calls through LiveKit.
const VOICE_BITRATE: u64 = 32_000;
const SHARE_AUDIO_BITRATE: u64 = 128_000;

/// Hands on what a stream of the SDK brings. On a slow computer the next picture is there before
/// the last one is done, and then the stream never waits. So this lets the others on its thread
/// have their turn each time: among them is the engine, with a "mute" or "leave", and this task
/// itself can only be stopped then.
async fn carry<T>(mut frames: impl Stream<Item = T> + Unpin, mut to: impl FnMut(T)) {
    while let Some(frame) = frames.next().await {
        to(frame);
        tokio::task::yield_now().await;
    }
}

#[derive(Clone, Default)]
pub struct LiveKitTransport {
    /// Sends everything through TURN, for the operator's relay benchmark and
    /// connectivity test.
    pub force_relay: bool,
    /// Lets libwebrtc open the microphone and speakers itself, for phones.
    pub system_audio: bool,
}

impl Transport for LiveKitTransport {
    fn decodes(&self) -> Vec<control::VideoCodec> {
        use control::VideoCodec::{Av1, Vp8, Vp9};
        // LiveKit builds libwebrtc without VP9 for phones.
        if cfg!(any(target_os = "android", target_os = "ios")) {
            vec![Vp8, Av1]
        } else {
            vec![Vp8, Vp9, Av1]
        }
    }

    fn records(&self) -> bool {
        self.system_audio
    }

    fn connect(
        &self,
        grant: Grant,
        media: Arc<dyn RemoteMedia>,
        events: UnboundedSender<LinkEvent>,
    ) -> BoxFuture<'static, Result<Arc<dyn Connection>, TransportError>> {
        let this = self.clone();
        Box::pin(async move {
            let mut options = RoomOptions::default();
            options.auto_subscribe = false;
            options.adaptive_stream = true;
            options.dynacast = true;
            options.connect_timeout = CONNECT_TIMEOUT;
            // The session retries, with a new grant each time.
            options.join_retries = 0;
            if this.force_relay {
                options.rtc_config.ice_transport_type = IceTransportsType::Relay;
            }
            options.rtc_config.ice_servers = ice_servers(grant.relays);
            let device = match this.system_audio {
                true => Some(PlatformAudio::new().map_err(|error| {
                    TransportError::Unreachable(format!("the system's audio: {error}"))
                })?),
                false => None,
            };
            let (room, inbox) = Room::connect(&grant.url, &grant.token, options)
                .await
                .map_err(refused)?;
            let joined = Arc::new(Joined {
                room,
                media,
                device,
                state: Mutex::default(),
            });
            tokio::spawn(follow(Arc::downgrade(&joined), inbox, events));
            Ok(joined as Arc<dyn Connection>)
        })
    }
}

/// A STUN server that is nobody: this machine itself, at a port for throwing
/// things away.
const NOBODY: &str = "stun:127.0.0.1:9";

/// The relays from our own server, each once, and nothing else.
///
/// LiveKit's join answer names public STUN servers of other companies unless its
/// operator says otherwise, and the SDK asks them whenever its own list is empty.
/// Nobody needs them: LiveKit has an address that everyone can reach, or there is
/// a relay. So the list is never empty, and a call tells nobody else about itself.
fn ice_servers(relays: Vec<control::Relay>) -> Vec<IceServer> {
    let is_relay = |url: &String| {
        let url = url.to_ascii_lowercase();
        url.starts_with("turn:") || url.starts_with("turns:")
    };
    let mut found: Vec<control::Relay> = vec![];
    for mut relay in relays {
        relay.urls.retain(is_relay);
        if !relay.urls.is_empty() && !found.contains(&relay) {
            found.push(relay);
        }
    }
    if found.is_empty() {
        return vec![IceServer {
            urls: vec![NOBODY.into()],
            username: String::new(),
            password: String::new(),
        }];
    }
    let server = |relay: control::Relay| IceServer {
        urls: relay.urls,
        username: relay.username,
        password: relay.credential,
    };
    found.into_iter().map(server).collect()
}

/// Asks a relay for an address, as a call through it does first, and returns
/// that address. It takes a real allocation with the sign-in, not only an open
/// port. Nothing is sent through the relay, so a call can still fail behind it.
pub async fn check_relay(relay: control::Relay) -> Result<String, String> {
    let mut config = RtcConfiguration::default();
    config.ice_transport_type = IceTransportsType::Relay;
    config.ice_servers = ice_servers(vec![relay]);
    allocate(config).await
}

async fn allocate(config: RtcConfiguration) -> Result<String, String> {
    let words = |error: libwebrtc::RtcError| error.to_string();
    let connection = PeerConnectionFactory::default()
        .create_peer_connection(config)
        .map_err(words)?;
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let failed = tell.clone();
    connection.on_ice_candidate(Some(Box::new(move |found| {
        let _ = tell.send(Ok(found.candidate()));
    })));
    connection.on_ice_candidate_error(Some(Box::new(move |error| {
        let _ = failed.send(Err(format!("{} {}", error.error_code, error.error_text)));
    })));
    let _channel = connection
        .create_data_channel("check", DataChannelInit::default())
        .map_err(|error| error.to_string())?;
    let offer = connection
        .create_offer(OfferOptions::default())
        .await
        .map_err(words)?;
    connection
        .set_local_description(offer)
        .await
        .map_err(words)?;
    // One server can refuse while another still answers.
    let mut reason = "TURN didn't answer".to_owned();
    let found = tokio::time::timeout(CONNECT_TIMEOUT, async {
        while let Some(answer) = told.recv().await {
            match answer {
                Ok(address) => return Some(address),
                Err(error) => reason = format!("TURN refused: {error}"),
            }
        }
        None
    })
    .await;
    connection.close();
    found.ok().flatten().ok_or(reason)
}

/// Keeps the reason but never the text, which can hold the token's URL.
fn refused(error: RoomError) -> TransportError {
    match error {
        RoomError::Engine(EngineError::Signal(SignalError::Client(status, _)))
            if matches!(status.as_u16(), 401 | 403) =>
        {
            TransportError::Unauthorized
        }
        RoomError::Engine(EngineError::Signal(_)) => {
            TransportError::Unreachable("no signalling connection".into())
        }
        RoomError::Engine(_) | RoomError::Rtc(_) => {
            TransportError::Unreachable("no media connection".into())
        }
        _ => TransportError::Unreachable("the room refused the request".into()),
    }
}

fn lost(_: RoomError) -> TransportError {
    TransportError::Unreachable("the media server didn't accept the stream".into())
}

struct Remote {
    publication: RemoteTrackPublication,
    /// Moves decoded media out. `None` until the track arrives.
    pump: Option<AbortHandle>,
}

impl Drop for Remote {
    fn drop(&mut self) {
        if let Some(pump) = &self.pump {
            pump.abort();
        }
    }
}

#[derive(Default)]
struct State {
    admitted: HashSet<SeatIdentity>,
    shown: HashMap<TrackKey, (u32, u32)>,
    remote: HashMap<TrackKey, Remote>,
    local: HashMap<Source, LocalTrackPublication>,
    muted: bool,
    deafened: bool,
    /// Whom this person alone doesn't want to hear.
    hushed: HashSet<SeatIdentity>,
}

struct Joined {
    room: Room,
    media: Arc<dyn RemoteMedia>,
    device: Option<PlatformAudio>,
    state: Mutex<State>,
}

fn source_of(source: TrackSource) -> Option<Source> {
    match source {
        TrackSource::Microphone => Some(Source::Microphone),
        TrackSource::Camera => Some(Source::Camera),
        TrackSource::Screenshare => Some(Source::Share),
        TrackSource::ScreenshareAudio => Some(Source::ShareSound),
        TrackSource::Unknown => None,
    }
}

fn is_sound(source: Source) -> bool {
    matches!(source, Source::Microphone | Source::ShareSound)
}

fn key(participant: &RemoteParticipant, publication: &RemoteTrackPublication) -> Option<TrackKey> {
    Some(TrackKey {
        seat: participant.identity().as_str().into(),
        source: source_of(publication.source())?,
    })
}

impl State {
    /// What there is of this stream, unless another one has taken its place. Someone who changes
    /// their camera can have the new one here before the old one says goodbye, and that must not
    /// stop the new one.
    fn current(
        &mut self,
        key: &TrackKey,
        publication: &RemoteTrackPublication,
    ) -> Option<&mut Remote> {
        let remote = self.remote.get_mut(key)?;
        (remote.publication.sid() == publication.sid()).then_some(remote)
    }

    /// Brings one stream in line with the roster, the tiles and deafen.
    fn apply(&self, key: &TrackKey) {
        let Some(Remote { publication, .. }) = self.remote.get(key) else {
            return;
        };
        if !self.admitted.contains(&key.seat) {
            publication.set_subscribed(false);
            return;
        }
        if is_sound(key.source) {
            publication.set_subscribed(true);
            publication.set_enabled(!self.deafened && !self.hushed.contains(&key.seat));
            return;
        }
        match self.shown.get(key) {
            Some((width, height)) => {
                publication.set_subscribed(true);
                publication.set_enabled(true);
                publication.update_video_dimensions(TrackDimension(*width, *height));
            }
            // Paused, not dropped, so that it is back at once.
            None => publication.set_enabled(false),
        }
    }
}

impl Joined {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn found(&self, participant: &RemoteParticipant, publication: RemoteTrackPublication) {
        let Some(key) = key(participant, &publication) else {
            return;
        };
        let mut state = self.state();
        state.remote.insert(
            key.clone(),
            Remote {
                publication,
                pump: None,
            },
        );
        state.apply(&key);
    }

    fn subscribed(
        &self,
        participant: &RemoteParticipant,
        publication: RemoteTrackPublication,
        track: RemoteTrack,
    ) {
        let Some(key) = key(participant, &publication) else {
            return;
        };
        let mut state = self.state();
        if !state.admitted.contains(&key.seat) {
            publication.set_subscribed(false);
            return;
        }
        if state.remote.contains_key(&key) && state.current(&key, &publication).is_none() {
            // It comes late, and is on its way out.
            return;
        }
        let media = Arc::clone(&self.media);
        let track_key = key.clone();
        let pump = match track {
            RemoteTrack::Audio(track) => {
                let frames = NativeAudioStream::new(track.rtc_track(), RATE as i32, 2);
                tokio::spawn(carry(frames, move |frame| {
                    media.audio(&track_key, &frame.data);
                }))
            }
            RemoteTrack::Video(track) => {
                // Holds one frame: a newer one replaces it.
                let frames = NativeVideoStream::new(track.rtc_track());
                tokio::spawn(carry(frames, move |frame| {
                    media.video(&track_key, &Decoded(frame));
                }))
            }
        };
        state.remote.insert(
            key.clone(),
            Remote {
                publication,
                pump: Some(pump.abort_handle()),
            },
        );
        state.apply(&key);
    }

    fn unsubscribed(&self, participant: &RemoteParticipant, publication: &RemoteTrackPublication) {
        let Some(key) = key(participant, publication) else {
            return;
        };
        let mut state = self.state();
        let Some(remote) = state.current(&key, publication) else {
            return;
        };
        if let Some(pump) = remote.pump.take() {
            pump.abort();
        }
        drop(state);
        self.media.ended(&key);
    }

    fn unpublished(&self, participant: &RemoteParticipant, publication: &RemoteTrackPublication) {
        if let Some(key) = key(participant, publication) {
            let mut state = self.state();
            if state.current(&key, publication).is_some() {
                state.remote.remove(&key);
                drop(state);
                self.media.ended(&key);
            }
        }
    }

    async fn publish(
        &self,
        source: Source,
        track: LocalTrack,
        options: TrackPublishOptions,
    ) -> Result<(), TransportError> {
        self.unpublish(source).await;
        // Before anything is sent, or a first moment of a microphone that the system
        // records would get out.
        if source == Source::Microphone
            && self.state().muted
            && let LocalTrack::Audio(track) = &track
        {
            track.mute();
        }
        let publication = self
            .room
            .local_participant()
            .publish_track(track, options)
            .await
            .map_err(lost)?;
        let mut state = self.state();
        // It can have changed meanwhile.
        if source == Source::Microphone && state.muted != publication.is_muted() {
            if state.muted {
                publication.mute();
            } else {
                publication.unmute();
            }
        }
        state.local.insert(source, publication);
        Ok(())
    }

    async fn publish_sound(
        &self,
        source: Source,
        name: &str,
        channels: u32,
        options: TrackPublishOptions,
    ) -> Result<Arc<dyn AudioSink>, TransportError> {
        // No queue: frames are 10 ms already and arrive at a steady pace. The
        // processing is ours, so libwebrtc's own stays off.
        let native = NativeAudioSource::new(AudioSourceOptions::default(), RATE, channels, 0);
        let track =
            LocalAudioTrack::create_audio_track(name, RtcAudioSource::Native(native.clone()));
        self.publish(source, LocalTrack::Audio(track), options)
            .await?;
        Ok(Arc::new(SoundSink { native, channels }))
    }
}

/// Follows the room until it closes or nobody holds the connection.
async fn follow(
    joined: std::sync::Weak<Joined>,
    mut inbox: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
    events: UnboundedSender<LinkEvent>,
) {
    while let Some(event) = inbox.recv().await {
        let Some(joined) = joined.upgrade() else {
            return;
        };
        match event {
            RoomEvent::Connected {
                participants_with_tracks,
            } => {
                for (participant, publications) in participants_with_tracks {
                    for publication in publications {
                        joined.found(&participant, publication);
                    }
                }
            }
            RoomEvent::TrackPublished {
                publication,
                participant,
            } => joined.found(&participant, publication),
            RoomEvent::TrackSubscribed {
                track,
                publication,
                participant,
            } => joined.subscribed(&participant, publication, track),
            RoomEvent::TrackUnsubscribed {
                publication,
                participant,
                ..
            } => joined.unsubscribed(&participant, &publication),
            RoomEvent::TrackUnpublished {
                publication,
                participant,
            } => joined.unpublished(&participant, &publication),
            // A full reconnect inside the SDK publishes our tracks again under
            // new ids.
            RoomEvent::LocalTrackRepublished { publication, .. } => {
                if let Some(source) = source_of(publication.source()) {
                    joined.state().local.insert(source, publication);
                }
            }
            RoomEvent::Reconnecting => {
                let _ = events.send(LinkEvent::Resuming);
            }
            RoomEvent::Reconnected => {
                let _ = events.send(LinkEvent::Resumed);
            }
            RoomEvent::Disconnected { reason } => {
                let event = match reason {
                    DisconnectReason::ClientInitiated => return,
                    DisconnectReason::DuplicateIdentity => LinkEvent::Replaced,
                    DisconnectReason::ParticipantRemoved => LinkEvent::Removed,
                    // The server knows whether there is a room to go back to.
                    _ => LinkEvent::Lost,
                };
                let _ = events.send(event);
                return;
            }
            _ => {}
        }
    }
}

impl Connection for Joined {
    fn publish_microphone(
        &self,
        muted: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async move {
            // Never the other way: it can have been muted since this was asked for. The
            // engine says the newest state once this is done.
            if muted {
                self.state().muted = true;
            }
            let options = TrackPublishOptions {
                source: TrackSource::Microphone,
                audio_encoding: Some(AudioEncoding {
                    max_bitrate: VOICE_BITRATE,
                }),
                ..TrackPublishOptions::default()
            };
            let Some(device) = &self.device else {
                return self
                    .publish_sound(Source::Microphone, "microphone", 1, options)
                    .await;
            };
            let track = LocalAudioTrack::create_audio_track("microphone", device.rtc_source());
            self.publish(Source::Microphone, LocalTrack::Audio(track), options)
                .await?;
            Ok(Arc::new(SystemMicrophone) as Arc<dyn AudioSink>)
        })
    }

    fn publish_camera(
        &self,
        encoding: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async move {
            let capture = encoding.capture;
            let native = NativeVideoSource::new(
                VideoResolution {
                    width: capture.width,
                    height: capture.height,
                },
                false,
            );
            let track = LocalVideoTrack::create_video_track(
                "camera",
                RtcVideoSource::Native(native.clone()),
            );
            let options = TrackPublishOptions {
                source: TrackSource::Camera,
                video_codec: VideoCodec::VP8,
                video_encoding: Some(VideoEncoding {
                    max_bitrate: capture.bitrate,
                    max_framerate: capture.frame_rate.into(),
                }),
                simulcast: true,
                simulcast_layers: Some(
                    encoding
                        .lower
                        .iter()
                        .map(|layer| {
                            VideoPreset::new(
                                layer.width,
                                layer.height,
                                layer.bitrate,
                                layer.frame_rate.into(),
                            )
                        })
                        .collect(),
                ),
                // It can't protect simulcast, and the SDK warns about it for
                // every camera. Lost packets are sent again instead.
                fec: FecProtection::DISABLED,
                ..TrackPublishOptions::default()
            };
            self.publish(Source::Camera, LocalTrack::Video(track), options)
                .await?;
            let limit = (capture.width, capture.height);
            Ok(PictureSink::new(native, limit, capture.frame_rate) as Arc<dyn VideoSink>)
        })
    }

    fn publish_share(
        &self,
        profile: ShareProfile,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>> {
        Box::pin(async move {
            let native = NativeVideoSource::new(
                VideoResolution {
                    width: profile.width,
                    height: profile.height,
                },
                true,
            );
            let track = LocalVideoTrack::create_video_track(
                "share",
                RtcVideoSource::Native(native.clone()),
            );
            let options = TrackPublishOptions {
                source: TrackSource::Screenshare,
                // The SDK picks VP8 if this machine can't encode it.
                video_codec: match profile.codec {
                    control::VideoCodec::Vp8 => VideoCodec::VP8,
                    control::VideoCodec::Vp9 => VideoCodec::VP9,
                    control::VideoCodec::Av1 => VideoCodec::AV1,
                },
                video_encoding: Some(VideoEncoding {
                    max_bitrate: profile.bitrate,
                    max_framerate: profile.frame_rate.into(),
                }),
                simulcast: false,
                ..TrackPublishOptions::default()
            };
            self.publish(Source::Share, LocalTrack::Video(track), options)
                .await?;
            let limit = (profile.width, profile.height);
            Ok(PictureSink::new(native, limit, profile.frame_rate) as Arc<dyn VideoSink>)
        })
    }

    fn publish_share_audio(&self) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>> {
        Box::pin(async move {
            let options = TrackPublishOptions {
                source: TrackSource::ScreenshareAudio,
                audio_encoding: Some(AudioEncoding {
                    max_bitrate: SHARE_AUDIO_BITRATE,
                }),
                // Music has no pauses to skip.
                dtx: false,
                red: false,
                ..TrackPublishOptions::default()
            };
            self.publish_sound(Source::ShareSound, "share-audio", 2, options)
                .await
        })
    }

    fn unpublish(&self, source: Source) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let publication = self.state().local.remove(&source);
            if let Some(publication) = publication {
                let sid = publication.sid();
                // It fails only when the room is gone, and the track with it.
                let _ = self.room.local_participant().unpublish_track(&sid).await;
            }
        })
    }

    fn set_muted(&self, muted: bool) {
        let mut state = self.state();
        state.muted = muted;
        if let Some(publication) = state.local.get(&Source::Microphone)
            && publication.is_muted() != muted
        {
            if muted {
                publication.mute();
            } else {
                publication.unmute();
            }
        }
    }

    fn set_deafened(&self, deafened: bool) {
        let mut state = self.state();
        state.deafened = deafened;
        for key in state.remote.keys().filter(|key| is_sound(key.source)) {
            state.apply(key);
        }
    }

    fn admit(&self, seats: HashSet<SeatIdentity>) {
        let mut state = self.state();
        if state.admitted == seats {
            return;
        }
        state.admitted = seats;
        for key in state.remote.keys() {
            state.apply(key);
        }
    }

    fn hush(&self, seats: HashSet<SeatIdentity>) {
        let mut state = self.state();
        if state.hushed == seats {
            return;
        }
        state.hushed = seats;
        for key in state.remote.keys().filter(|key| is_sound(key.source)) {
            state.apply(key);
        }
    }

    fn show(&self, track: &TrackKey, size: Option<(u32, u32)>) {
        let mut state = self.state();
        let before = match size {
            Some(size) => state.shown.insert(track.clone(), size),
            None => state.shown.remove(track),
        };
        if before != size {
            state.apply(track);
        }
    }

    fn stats(&self) -> BoxFuture<'_, LinkSample> {
        Box::pin(async move {
            let Ok(stats) = self.room.get_stats().await else {
                return LinkSample::default();
            };
            summarise(stats.publisher_stats.iter().chain(&stats.subscriber_stats))
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // Media stops before the goodbye, which can take a while.
            self.state().remote.clear();
            let _ = self.room.close().await;
        })
    }
}

fn summarise<'a>(stats: impl Iterator<Item = &'a RtcStats>) -> LinkSample {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let mut sample = LinkSample {
        at_ms: now.map_or(0, |since| since.as_millis() as u64),
        ..LinkSample::default()
    };
    for entry in stats {
        match entry {
            RtcStats::InboundRtp(stream) => {
                sample.incoming.push(StreamStats {
                    id: stream.rtc.id.clone(),
                    packets_received: stream.received.packets_received,
                    packets_lost: stream.received.packets_lost.max(0) as u64,
                });
            }
            RtcStats::RemoteInboundRtp(stream) => {
                let loss = stream.remote_inbound.fraction_lost;
                sample.outgoing_loss = Some(sample.outgoing_loss.unwrap_or(0.0).max(loss));
                let trip = stream.remote_inbound.round_trip_time * 1_000.0;
                if trip > 0.0 {
                    sample.round_trip_ms = Some(sample.round_trip_ms.unwrap_or(0.0).max(trip));
                }
            }
            RtcStats::OutboundRtp(stream) if stream.stream.kind == "video" => {
                let repeated = stream.outbound.retransmitted_bytes_sent;
                sample.video.push(EncodedLayer {
                    width: stream.outbound.frame_width,
                    height: stream.outbound.frame_height,
                    bytes: stream.sent.bytes_sent.saturating_sub(repeated),
                });
            }
            // Everything on the wire, with headers, repairs and signalling.
            RtcStats::Transport(transport) => {
                sample.bytes_sent += transport.transport.bytes_sent;
                sample.bytes_received += transport.transport.bytes_received;
            }
            _ => {}
        }
    }
    sample
}

struct SoundSink {
    native: NativeAudioSource,
    channels: u32,
}

impl AudioSink for SoundSink {
    fn push(&self, frame: &[i16]) {
        let frame = AudioFrame {
            data: frame.into(),
            sample_rate: RATE,
            num_channels: self.channels,
            samples_per_channel: frame.len() as u32 / self.channels,
        };
        // Without a queue this finishes at once, so it can run on any thread.
        let _ = self.native.capture_frame(&frame).now_or_never();
    }
}

/// The system captures by itself; what the engine would send is dropped.
struct SystemMicrophone;

impl AudioSink for SystemMicrophone {
    fn push(&self, _: &[i16]) {}
}

struct PictureSink {
    native: NativeVideoSource,
    limit: (u32, u32),
    period: Duration,
    next: Mutex<Option<Instant>>,
}

impl PictureSink {
    fn new(native: NativeVideoSource, limit: (u32, u32), frame_rate: u32) -> Arc<Self> {
        Arc::new(Self {
            native,
            limit,
            period: Duration::from_secs(1) / frame_rate.max(1),
            next: Mutex::new(None),
        })
    }

    /// Lets through as many frames as the encoding asks for. A camera keeps its
    /// own pace when a poor link lowers ours.
    fn due(&self) -> bool {
        let now = Instant::now();
        let mut next = self.next.lock().unwrap_or_else(|error| error.into_inner());
        match *next {
            // Capture is never perfectly even, so a little early is on time.
            Some(at) if now + self.period / 4 < at => false,
            Some(at) if now < at + self.period => {
                *next = Some(at + self.period);
                true
            }
            _ => {
                *next = Some(now + self.period);
                true
            }
        }
    }
}

impl VideoSink for PictureSink {
    fn push(&self, picture: Picture<'_>) {
        if !self.due() {
            return;
        }
        let Some(mut buffer) = to_buffer(picture) else {
            return;
        };
        let size = picture.size();
        let target = even(fit_within(size, self.limit));
        if target != even(size) {
            buffer = buffer.scale(target.0 as i32, target.1 as i32);
        }
        self.native.capture_frame(&VideoFrame {
            // Others turn it, or libwebrtc does it before it encodes for those who can't.
            rotation: match picture.rotation() {
                Rotation::None => VideoRotation::VideoRotation0,
                Rotation::Quarter => VideoRotation::VideoRotation90,
                Rotation::Half => VideoRotation::VideoRotation180,
                Rotation::ThreeQuarters => VideoRotation::VideoRotation270,
            },
            timestamp_us: 0,
            frame_metadata: None,
            buffer,
        });
    }
}

/// One copy into libwebrtc's memory. An odd last row or column is cut off.
fn to_buffer(picture: Picture<'_>) -> Option<I420Buffer> {
    let size = picture.size();
    if size.0 < 2 || size.1 < 2 {
        return None;
    }
    let (width, height) = even(size);
    let mut buffer = I420Buffer::new(width, height);
    let strides = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    match picture {
        Picture::I420(frame) => {
            let I420Frame { width: from, .. } = frame;
            let half = frame.chroma_width();
            for (to, stride, data, row, length) in [
                (y, strides.0, &frame.y, *from as usize, width as usize),
                (u, strides.1, &frame.u, half, width as usize / 2),
                (v, strides.2, &frame.v, half, width as usize / 2),
            ] {
                for (to, data) in to.chunks_mut(stride as usize).zip(data.chunks_exact(row)) {
                    to[..length].copy_from_slice(&data[..length]);
                }
            }
        }
        Picture::Bgra { stride, data, .. } | Picture::Rgba { stride, data, .. } => {
            if stride < width as usize * 4 || data.len() < stride * height as usize {
                return None;
            }
            // libyuv calls blue-first pixels ARGB, reading them as one number.
            let convert = match picture {
                Picture::Rgba { .. } => yuv_helper::abgr_to_i420,
                _ => yuv_helper::argb_to_i420,
            };
            convert(
                data,
                stride as u32,
                y,
                strides.0,
                u,
                strides.1,
                v,
                strides.2,
                width as i32,
                height as i32,
            );
        }
    }
    Some(buffer)
}

struct Decoded(BoxVideoFrame);

impl Decoded {
    fn rotation(&self) -> Rotation {
        match self.0.rotation {
            VideoRotation::VideoRotation0 => Rotation::None,
            VideoRotation::VideoRotation90 => Rotation::Quarter,
            VideoRotation::VideoRotation180 => Rotation::Half,
            VideoRotation::VideoRotation270 => Rotation::ThreeQuarters,
        }
    }
}

impl DecodedPicture for Decoded {
    fn size(&self) -> (u32, u32) {
        let size = (self.0.buffer.width(), self.0.buffer.height());
        self.rotation().upright(size)
    }

    fn write_bgra(&self, out: &mut [u8]) {
        let (width, height) = (self.0.buffer.width(), self.0.buffer.height());
        let write = |out: &mut [u8]| {
            self.0.buffer.to_argb(
                VideoFormatType::ARGB,
                out,
                width * 4,
                width as i32,
                height as i32,
            );
        };
        if self.0.rotation == VideoRotation::VideoRotation0 {
            write(out);
            return;
        }
        // Phones send what the sensor sees and say how they were held.
        let mut flat = vec![0; out.len()];
        write(&mut flat);
        turn(&flat, (width, height), self.rotation(), out);
    }

    fn planes(&self, read: &mut dyn FnMut(Planes<'_>)) -> bool {
        // What phones decode comes like this. Anything else is converted as before.
        let Some(buffer) = self.0.buffer.as_i420() else {
            return false;
        };
        let ((y, u, v), strides) = (buffer.data(), buffer.strides());
        read(Planes {
            width: self.0.buffer.width(),
            height: self.0.buffer.height(),
            y,
            u,
            v,
            strides: [strides.0, strides.1, strides.2].map(|stride| stride as usize),
            rotation: self.rotation(),
            mirror: false,
        });
        true
    }
}

/// libwebrtc's echo canceller, automatic gain, high-pass filter and noise
/// suppressor. None of them uses a model.
#[derive(Default)]
pub struct WebRtcProcessor(Option<AudioProcessingModule>);

impl VoiceProcessor for WebRtcProcessor {
    fn configure(&mut self, processing: Processing) {
        let Processing {
            echo_cancellation,
            auto_gain,
            noise_suppression,
        } = processing;
        self.0 = (echo_cancellation || auto_gain || noise_suppression).then(|| {
            AudioProcessingModule::new(echo_cancellation, auto_gain, true, noise_suppression)
        });
    }

    fn capture(&mut self, frame: &mut [i16]) {
        if let Some(module) = &mut self.0 {
            // The canceller finds the real delay itself.
            let _ = module.set_stream_delay_ms(0);
            let _ = module.process_stream(frame, RATE as i32, 1);
        }
    }

    fn playback(&mut self, frame: &mut [i16]) {
        if let Some(module) = &mut self.0 {
            let _ = module.process_reverse_stream(frame, RATE as i32, 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FRAME;

    #[tokio::test]
    async fn pictures_that_never_stop_coming_leave_the_others_their_turn() {
        let mut shown = 0;
        let pump = tokio::spawn(carry(futures_util::stream::repeat(()), move |()| {
            shown += 1;
            assert!(shown < 10_000, "nobody else gets a turn");
        }));
        tokio::task::yield_now().await;
        pump.abort();
        assert!(pump.await.unwrap_err().is_cancelled());
    }

    #[test]
    fn the_build_says_what_it_can_show() {
        let decodes = LiveKitTransport::default().decodes();
        assert!(decodes.contains(&control::VideoCodec::Vp8));
    }

    #[test]
    fn only_our_own_relays_are_asked_and_each_once() {
        let relay = |urls: &[&str]| control::Relay {
            urls: urls.iter().map(ToString::to_string).collect(),
            username: "u".into(),
            credential: "p".into(),
        };
        let urls = |relays| -> Vec<Vec<String>> {
            let servers = ice_servers(relays).into_iter();
            servers.map(|server| server.urls).collect()
        };
        let given = vec![
            relay(&["stun:stun.example.test:19302"]),
            relay(&["turn:relay.test?transport=udp", "stun:relay.test"]),
            relay(&["turn:relay.test?transport=udp"]),
            relay(&["turns:relay.test:5349"]),
        ];
        assert_eq!(
            urls(given),
            [["turn:relay.test?transport=udp"], ["turns:relay.test:5349"]]
        );
        // An empty list would let the SDK take LiveKit's.
        for none in [vec![], vec![relay(&["stun:stun.example.test"])]] {
            assert_eq!(urls(none), [[NOBODY]]);
        }
    }

    /// The SDK passes the list on to libwebrtc, which refuses what it can't read.
    #[tokio::test]
    async fn libwebrtc_takes_a_list_without_a_relay() {
        let mut config = RtcConfiguration::default();
        config.ice_servers = ice_servers(vec![]);
        let made = PeerConnectionFactory::default().create_peer_connection(config);
        made.expect("a connection").close();
    }

    fn picture(width: u32, height: u32) -> (usize, Vec<u8>) {
        let stride = width as usize * 4 + 32;
        let mut data = vec![0; stride * height as usize];
        for row in data.chunks_exact_mut(stride) {
            for (index, pixel) in row[..width as usize * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let left = index < width as usize / 2;
                pixel.copy_from_slice(if left {
                    &[0, 0, 255, 0]
                } else {
                    &[255, 0, 0, 0]
                });
            }
        }
        (stride, data)
    }

    fn near(pixel: &[u8], expected: [u8; 4]) {
        for (a, b) in pixel.iter().zip(expected) {
            assert!(a.abs_diff(b) <= 4, "{pixel:?} is not {expected:?}");
        }
    }

    fn decoded(rotation: VideoRotation) -> Decoded {
        let (stride, data) = picture(65, 33);
        let buffer = to_buffer(Picture::Bgra {
            width: 65,
            height: 33,
            stride,
            data: &data,
        })
        .unwrap();
        Decoded(VideoFrame {
            rotation,
            timestamp_us: 0,
            frame_metadata: None,
            buffer: Box::new(buffer),
        })
    }

    #[test]
    fn a_share_keeps_its_colours_and_loses_only_an_odd_edge() {
        let frame = decoded(VideoRotation::VideoRotation0);
        assert_eq!(frame.size(), (64, 32));
        let mut out = vec![0; 64 * 32 * 4];
        frame.write_bgra(&mut out);
        near(&out[..4], [0, 0, 255, 255]);
        near(&out[63 * 4..64 * 4], [255, 0, 0, 255]);
    }

    #[test]
    fn a_phone_held_sideways_shows_upright() {
        // Turned a quarter clockwise, the left side is on top.
        for (rotation, top) in [
            (VideoRotation::VideoRotation90, [0, 0, 255, 255]),
            (VideoRotation::VideoRotation270, [255, 0, 0, 255]),
        ] {
            let frame = decoded(rotation);
            assert_eq!(frame.size(), (32, 64));
            let mut out = vec![0; 64 * 32 * 4];
            frame.write_bgra(&mut out);
            near(&out[..4], top);
        }
    }

    #[test]
    fn red_stays_red_whichever_colour_comes_first() {
        let (stride, blue_first) = picture(64, 32);
        let mut red_first = blue_first.clone();
        for pixel in red_first.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let (width, height) = (64, 32);
        let data = &blue_first;
        let one = to_buffer(Picture::Bgra {
            width,
            height,
            stride,
            data,
        })
        .unwrap();
        let data = &red_first;
        let other = to_buffer(Picture::Rgba {
            width,
            height,
            stride,
            data,
        })
        .unwrap();
        assert_eq!(one.data(), other.data());
    }

    #[test]
    fn whoever_draws_a_picture_themselves_gets_its_planes_and_how_to_turn_them() {
        let frame = decoded(VideoRotation::VideoRotation90);
        let mut seen = None;
        assert!(frame.planes(&mut |planes: Planes<'_>| {
            let (mut luma, mut chroma) = (vec![0; 64 * 32], vec![0; 64 * 16]);
            assert!(planes.write_nv12(&mut luma, 64, &mut chroma, 64));
            seen = Some((
                planes.width,
                planes.height,
                planes.rotation,
                luma[0],
                luma[63],
            ));
        }));
        let (width, height, rotation, left, right) = seen.unwrap();
        assert_eq!((width, height, rotation), (64, 32, Rotation::Quarter));
        // Red is brighter than blue.
        assert!(left > right, "{left} is left of {right}");
    }

    #[test]
    fn camera_and_share_pictures_meet_in_the_same_format() {
        let mut frame = I420Frame::new(64, 32);
        frame.y.fill(90);
        frame.u.fill(100);
        frame.v.fill(150);
        let buffer = to_buffer(Picture::I420(&frame)).unwrap();
        let (y, u, v) = buffer.data();
        assert_eq!((y[0], u[0], v[0]), (90, 100, 150));
        let short = Picture::Bgra {
            width: 64,
            height: 32,
            stride: 256,
            data: &[0; 100],
        };
        assert!(to_buffer(short).is_none());
    }

    #[test]
    fn the_processor_removes_a_known_echo() {
        let mut processor = WebRtcProcessor::default();
        processor.configure(Processing {
            echo_cancellation: true,
            ..Processing::default()
        });
        let mut seed = 7_u32;
        let mut played = std::collections::VecDeque::from(vec![[0_i16; FRAME]; 4]);
        let (mut before, mut after) = (0.0, 0.0);
        for round in 0..600 {
            let speech: [i16; FRAME] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 16) as i16) / 8
            });
            let mut stereo = [0; FRAME * 2];
            for (pair, sample) in stereo.as_chunks_mut::<2>().0.iter_mut().zip(speech) {
                pair.fill(sample);
            }
            processor.playback(&mut stereo);
            played.push_back(speech);
            // The microphone hears it 40 ms later, at half strength.
            let mut heard = played.pop_front().unwrap().map(|sample| sample / 2);
            let energy =
                |frame: &[i16]| -> f64 { frame.iter().map(|s| f64::from(*s).powi(2)).sum() };
            let loud = energy(&heard);
            processor.capture(&mut heard);
            if round >= 400 {
                before += loud;
                after += energy(&heard);
            }
        }
        assert!(after < before / 100.0, "{before} -> {after}");
    }
}
