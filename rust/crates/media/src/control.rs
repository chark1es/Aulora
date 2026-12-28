//! What the engine needs from the server's call control.
//!
//! The server decides everything about who may be in a call. The engine only
//! asks, and every request names the seat generation it speaks for, so a late
//! request from a device that lost its seat can't affect the one that has it.
//! The README says which command, query and event of the server is behind each.

use std::fmt;

use futures_util::future::BoxFuture;
use tokio::sync::mpsc;

macro_rules! id {
    ($($name:ident),+) => {$(
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub String);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self { Self(value.into()) }
        }
    )+};
}
id!(CallId, ChannelId, UserId, ClientId);

/// Counts the times a member's seat in a call changed hands. It only grows.
pub type Generation = u64;

/// Who a LiveKit participant is: a member (or guest session) and which of their
/// seats. The server writes it as the token's identity, and the engine plays
/// media only from identities that the current roster lists. A seat that was
/// taken over or removed is therefore never heard, even while its token lives.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeatIdentity {
    pub user: UserId,
    pub generation: Generation,
}

impl fmt::Display for SeatIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.user, self.generation)
    }
}

impl SeatIdentity {
    pub fn parse(text: &str) -> Option<Self> {
        let (user, generation) = text.rsplit_once('#')?;
        (!user.is_empty()).then_some(Self {
            user: user.into(),
            generation: generation.parse().ok()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Voice,
    Video,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallStatus {
    Ringing,
    Active,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    Vp8,
    Vp9,
    Av1,
    H264,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinTarget {
    /// Starts the channel's call, or joins the one it already has.
    Channel {
        channel: ChannelId,
        kind: CallKind,
        /// Rings only these people. `None` rings everyone in a conversation, and
        /// nobody in a voice channel.
        ring: Option<Vec<UserId>>,
    },
    Call(CallId),
}

/// What a seat may send. Everyone in a call may listen and watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub speak: bool,
    pub camera: bool,
    /// A screen or window, with its sound.
    pub share: bool,
}

impl Rights {
    pub const ALL: Self = Self {
        speak: true,
        camera: true,
        share: true,
    };
}

/// A sign-in for the relay, for networks that block direct media.
#[derive(Clone, PartialEq, Eq)]
pub struct Relay {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

/// Leaves the password out.
impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("urls", &self.urls)
            .finish_non_exhaustive()
    }
}

/// Permission to enter one LiveKit room, checked again by the server each time.
#[derive(Clone, PartialEq, Eq)]
pub struct Grant {
    pub url: String,
    pub token: String,
    /// The seat that it was made for.
    pub generation: Generation,
    /// Grows when the server moves the call to a fresh room to shut someone out.
    pub room_generation: u64,
    /// Server clock, in milliseconds.
    pub expires_at: u64,
    pub rights: Rights,
    /// The server's own relay. Without one, LiveKit's is used if it has any.
    pub relays: Vec<Relay>,
}

/// Leaves the token out: grants end up in logs through their errors.
impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grant")
            .field("generation", &self.generation)
            .field("room_generation", &self.room_generation)
            .field("expires_at", &self.expires_at)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub call: CallSnapshot,
    /// Of the new seat.
    pub generation: Generation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaFlags {
    pub muted: bool,
    pub deafened: bool,
    pub camera: bool,
    pub sharing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub user: UserId,
    pub generation: Generation,
    /// Which client holds the seat. The server fills it in only on the
    /// viewer's own row.
    pub client: Option<ClientId>,
    /// A guest's name. Members' names come from the member list.
    pub guest_name: Option<String>,
    pub joined_at: u64,
    pub media: MediaFlags,
    /// A moderator took the microphone away. Only a moderator gives it back, and
    /// then it is still muted.
    pub silenced: bool,
    /// Only on the viewer's own row. It can change during a call.
    pub rights: Option<Rights>,
    /// What this participant's client said it can show when it joined. `None`
    /// from a client that didn't say, which then gets VP8.
    pub decodes: Option<Vec<VideoCodec>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndedBecause {
    /// Everyone left, or someone ended it.
    Finished,
    /// The solo timeout.
    Alone,
    /// Everyone declined, nobody answered in time, or the caller gave up.
    Unanswered,
    /// The media server was gone for too long, for the server and for the apps.
    Lost,
}

/// A whole call as the viewer may see it. Snapshots replace each other by
/// `version`, so they may arrive late or twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSnapshot {
    pub id: CallId,
    pub channel: Option<ChannelId>,
    pub kind: CallKind,
    pub status: CallStatus,
    pub version: u64,
    pub room_generation: u64,
    pub started_at: u64,
    pub ringing: Vec<UserId>,
    pub participants: Vec<Participant>,
    /// Who shares a screen. One person at a time.
    pub sharer: Option<UserId>,
    /// When a call with one person in it ends, on the server's clock.
    pub alone_deadline: Option<u64>,
    pub alone_timeout_seconds: Option<u32>,
    pub ended_because: Option<EndedBecause>,
    /// The server can't reach LiveKit and asks who still can.
    pub report: bool,
    /// The server's clock when it made this, to place the deadline on ours.
    pub server_now: u64,
}

/// Why the server refused, or couldn't answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Another of this member's devices has the seat. Ask before taking it.
    #[error("you're already in a call on another device")]
    Elsewhere {
        call: CallId,
        channel: Option<ChannelId>,
    },
    /// The seat in the request has since been given to another device.
    #[error("another device took this seat")]
    SeatTaken,
    /// Removed, banned, or without permission.
    #[error("you can't join this call")]
    Forbidden,
    #[error("this call has ended")]
    Ended,
    #[error("this call is full")]
    Full,
    /// The workspace turned calls off, or has no LiveKit server.
    #[error("calls aren't available in this workspace")]
    Unavailable,
    /// Worth another try: no network, or the server is restarting.
    #[error("the server can't be reached")]
    Unreachable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Call(CallSnapshot),
    /// It is over and forgotten, or this account may no longer see it.
    Gone(CallId),
    /// The stream restarted: forget calls that it doesn't mention again.
    Reset,
}

/// The server's call control, for one signed-in member on one client.
pub trait CallControl: Send + Sync + 'static {
    /// Takes the seat, leaving any other call this client is in. Refuses with
    /// [`Refusal::Elsewhere`] unless `takeover` is set. `decodes` is what this
    /// client can show, for [`Participant::decodes`].
    fn join(
        &self,
        target: JoinTarget,
        takeover: bool,
        decodes: Vec<VideoCodec>,
    ) -> BoxFuture<'static, Result<Joined, Refusal>>;
    /// A grant for a seat that is held. Every connection attempt asks for a new
    /// one, so lost access is noticed there.
    fn grant(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<Grant, Refusal>>;
    /// Does nothing if the seat has moved on.
    fn leave(&self, call: CallId, seat: Generation) -> BoxFuture<'static, ()>;
    fn end(&self, call: CallId) -> BoxFuture<'static, Result<(), Refusal>>;
    fn decline(&self, call: CallId) -> BoxFuture<'static, Result<(), Refusal>>;
    /// Restarts the solo countdown.
    fn stay(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<(), Refusal>>;
    /// Says that the connection to LiveKit works, while
    /// [`CallSnapshot::report`] is set.
    fn connected(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<(), Refusal>>;
    /// Tells the others about our own media. One at a time, and only the newest
    /// state is tried again after [`Refusal::Unreachable`].
    fn media(
        &self,
        call: CallId,
        seat: Generation,
        flags: MediaFlags,
    ) -> BoxFuture<'static, Result<(), Refusal>>;
    /// Every call the member may see, now and as it changes.
    fn events(&self) -> mpsc::UnboundedReceiver<ServerEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seat_identities_round_trip() {
        let seat = SeatIdentity {
            user: "guest#42".into(),
            generation: 7,
        };
        assert_eq!(SeatIdentity::parse(&seat.to_string()), Some(seat));
        for text in ["", "user", "#3", "user#", "user#x", "user#-1"] {
            assert_eq!(SeatIdentity::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_printed_grant_has_no_token() {
        let grant = Grant {
            url: "wss://calls.example".into(),
            token: "secret-token".into(),
            generation: 1,
            room_generation: 1,
            expires_at: 0,
            rights: Rights::ALL,
            relays: vec![Relay {
                urls: vec!["turn:relay.example".into()],
                username: "1:mira".into(),
                credential: "secret-password".into(),
            }],
        };
        assert!(!format!("{grant:?} {:?}", grant.relays).contains("secret"));
    }
}
