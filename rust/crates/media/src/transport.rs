//! The media room behind a trait, so that the engine runs in tests without
//! LiveKit, a network or devices.

use std::{collections::HashSet, sync::Arc};

use futures_util::future::BoxFuture;
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    audio::AudioSink,
    control::{Grant, SeatIdentity, VideoCodec},
    quality::LinkSample,
    session::LinkEvent,
    video::{CameraEncoding, DecodedPicture, ShareProfile, VideoSink},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Microphone,
    Camera,
    Share,
    ShareSound,
}

/// One stream of one seat.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TrackKey {
    pub seat: SeatIdentity,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    /// The room refused the token.
    #[error("the media server refused this token")]
    Unauthorized,
    #[error("the media server can't be reached: {0}")]
    Unreachable(String),
}

/// Where decoded media goes. Called from media threads.
pub trait RemoteMedia: Send + Sync {
    /// Interleaved 48 kHz stereo.
    fn audio(&self, track: &TrackKey, samples: &[i16]);
    fn video(&self, track: &TrackKey, picture: &dyn DecodedPicture);
    fn ended(&self, track: &TrackKey);
}

pub trait Transport: Send + Sync + 'static {
    /// What this build can show.
    fn decodes(&self) -> Vec<VideoCodec>;
    /// The system records by itself, as on phones. Then nobody hears what the engine
    /// pushes, publishing the microphone opens it, and only muting stops it.
    fn records(&self) -> bool {
        false
    }
    /// Joins the room. Everything that happens to the connection afterwards
    /// goes to `events`, but not [`LinkEvent::Connected`]: returning says that.
    fn connect(
        &self,
        grant: Grant,
        media: Arc<dyn RemoteMedia>,
        events: UnboundedSender<LinkEvent>,
    ) -> BoxFuture<'static, Result<Arc<dyn Connection>, TransportError>>;
}

/// One joined room. Publishing something again replaces it.
pub trait Connection: Send + Sync {
    fn publish_microphone(
        &self,
        muted: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>>;
    fn publish_camera(
        &self,
        encoding: CameraEncoding,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>>;
    fn publish_share(
        &self,
        profile: ShareProfile,
    ) -> BoxFuture<'_, Result<Arc<dyn VideoSink>, TransportError>>;
    fn publish_share_audio(&self) -> BoxFuture<'_, Result<Arc<dyn AudioSink>, TransportError>>;
    fn unpublish(&self, source: Source) -> BoxFuture<'_, ()>;
    /// Stops sending without unpublishing, so unmuting is instant.
    fn set_muted(&self, muted: bool);
    /// Stops receiving voices.
    fn set_deafened(&self, deafened: bool);
    /// Receives media from these seats and nobody else.
    fn admit(&self, seats: HashSet<SeatIdentity>);
    /// Stops receiving the sound of these seats, and gives it back to all others. Only where
    /// [`Transport::records`] is true: elsewhere the engine mixes the sound, and can make each
    /// of them as loud as somebody wants.
    fn hush(&self, _seats: HashSet<SeatIdentity>) {}
    /// The size a tile is drawn at, or `None` while it isn't. The server sends
    /// the layer that fits, or nothing.
    fn show(&self, track: &TrackKey, size: Option<(u32, u32)>);
    fn stats(&self) -> BoxFuture<'_, LinkSample>;
    fn close(&self) -> BoxFuture<'_, ()>;
}
