//! Calls: who is in one, who is being rung, and the way into its LiveKit room.
//!
//! The `calls` stream has every live call that the account may see. Sound,
//! pictures, levels and connection quality only exist in LiveKit.
//!
//! A person has at most one **seat**, on one client. Each entry gives the seat a
//! higher generation, and requests name the generation that they speak for. So a
//! late request from a client that lost the seat changes nothing.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};
use std::fmt;

/// How often a person can restart the countdown of a call that they are alone in.
pub const STAYS_PER_MINUTE: u32 = 12;
/// How long people are rung.
pub const RING_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CallKind {
    Voice,
    Video,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CallStatus {
    /// Nobody has answered yet. Only in conversations.
    Ringing,
    Active,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndedBecause {
    /// Everyone left, or someone ended it.
    Finished,
    /// One person was alone in it for too long.
    Alone,
    /// Everyone declined, nobody answered in time, or the caller gave up.
    Unanswered,
    /// The media server was gone for too long, for the server and for the apps.
    Lost,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub muted: bool,
    pub deafened: bool,
    pub camera: bool,
    pub sharing: bool,
}

/// How a picture is coded. These are the ones that LiveKit lets through, so
/// `enabled_codecs` in the deployment names the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    Vp8,
    Vp9,
    Av1,
    /// One that this version doesn't know or doesn't use, such as H.264. A client
    /// may name it, and the server never does.
    #[serde(other)]
    Other,
}

impl VideoCodec {
    /// All that a call can use. VP8 comes first: every client can show it.
    pub const USED: [Self; 3] = [Self::Vp8, Self::Vp9, Self::Av1];
}

/// What a seat may send. Everyone in a call may listen and watch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rights {
    pub speak: bool,
    pub camera: bool,
    /// A screen or window, with its sound.
    pub share: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Participant {
    /// The account, or for a guest their session.
    pub user: Id,
    pub generation: i64,
    /// Who this seat is in LiveKit. Play only identities that are in the newest
    /// [`Call`], so that an old token is never heard. It says nothing about the
    /// account, because guests see it too.
    pub identity: String,
    /// Only for a guest. Show it as what a stranger typed, with a badge.
    pub guest: Option<String>,
    pub joined_at: i64,
    pub media: Media,
    /// A moderator took the microphone away. Only a moderator gives it back, and
    /// then it is still muted.
    pub silenced: bool,
    /// The client that has the seat. Only on the viewer's own row.
    pub client: Option<Id>,
    /// Only on the viewer's own row. LiveKit applies changes to a running
    /// connection by itself.
    pub rights: Option<Rights>,
    /// The newest share that this seat began with [`ShareScreen`], also once it is over. Only on
    /// the viewer's own row. If it is the one that a client sends now and somebody else is
    /// [`Call::sharer`], or nobody, that share is over: no state needs to have shown it.
    #[serde(default)]
    pub share: Option<Id>,
}

/// A whole call as one account sees it. A higher `version` replaces a lower one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub id: Id,
    /// `None` for a meeting with a room of its own.
    pub channel: Option<Id>,
    pub kind: CallKind,
    pub status: CallStatus,
    pub initiator: Id,
    pub version: i64,
    /// Grows when the call moves to a new LiveKit room, perhaps to leave somebody
    /// behind. Then leave the old one at once, get another [`Grant`] and connect
    /// to the new one. The old room is closed soon after.
    pub room: i64,
    pub started_at: i64,
    pub ringing: Vec<Id>,
    /// The viewer has called too often, so nobody was rung. Say so. The call goes on, and people
    /// can join it. Never true once somebody else is there.
    #[serde(default)]
    pub unrung: bool,
    /// Who shares a screen. One person at a time.
    pub sharer: Option<Id>,
    /// In the order in which they came.
    pub participants: Vec<Participant>,
    /// When a call with one person in it ends.
    pub alone_deadline: Option<i64>,
    pub alone_timeout_seconds: Option<i64>,
    pub ended_because: Option<EndedBecause>,
    /// This call is being transcribed. Say so to the person at all times. If it was so
    /// when they came, nobody hears them until the notice has stood for
    /// [`NOTICE_MS`](crate::transcripts::NOTICE_MS). If it starts while they are in the
    /// call, its sound goes on, and only what goes to the transcriber waits that long.
    pub transcript: Option<Id>,
    /// Why the viewer is no longer in this call, if someone else decided that.
    pub put_out: Option<PutOut>,
    /// What everyone in it can show. VP8 is always there. Send a share in nothing
    /// else, and change it when it isn't in the list any more, because somebody
    /// has come who can't show it.
    #[serde(default = "vp8")]
    pub codecs: Vec<VideoCodec>,
    /// The server can't reach LiveKit. A client that is connected to it sends
    /// [`ReportConnected`] now, and every minute for as long as this is true.
    pub report: bool,
    /// The server's clock, to place its times on the client's own.
    pub server_now: i64,
}

fn vp8() -> Vec<VideoCodec> {
    vec![VideoCodec::Vp8]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutOut {
    pub because: PutOutBecause,
    /// Who can let the viewer in again: those in the call who may, and whoever
    /// planned its meeting. Can be empty, and then it is up to moderators.
    pub ask: Vec<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PutOutBecause {
    /// A moderator or a host of the meeting removed them.
    Removed,
    /// An invite-only meeting started in this call.
    Meeting,
}

/// The snapshot of the `calls` stream. The event `calls` has the same content
/// and also replaces everything, after what the account may see has changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Calls {
    /// Whether this server has a media server and the workspace allows calls.
    pub available: bool,
    pub calls: Vec<Call>,
}

/// The event `call`. Without a call, forget the one with this ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallChange {
    pub id: Id,
    pub call: Option<Call>,
}

/// What came of trying to enter a call. Only `Joined` changed anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Entry {
    Joined {
        call: Box<Call>,
        /// Of the new seat.
        generation: i64,
        /// Whether this started the call.
        created: bool,
    },
    /// Another client of this account is in a call. Ask, then set `takeover`.
    Elsewhere {
        call: Id,
        channel: Option<Id>,
    },
    Full,
    Ended,
    /// The workspace has calls, or video calls, turned off, or there is no media
    /// server that apps can reach.
    Off,
}

/// What came of a request for a seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeatState {
    Held,
    /// This account's seat now belongs to another entry, often another client.
    Taken,
    /// No seat: the call ended, or the person was removed.
    Gone,
}

/// What became of a share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShareState {
    /// It runs, and nobody else shares.
    Shares,
    /// It was ended, or somebody else shares now. Stop sending it.
    Over,
    /// See [`SeatState::Taken`].
    Taken,
    /// See [`SeatState::Gone`].
    Gone,
}

/// The way into one LiveKit room, for one seat. It can be used for ten minutes.
/// A running connection goes on after that. For every new connection get a new
/// grant.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub url: String,
    pub token: String,
    pub generation: i64,
    pub room: i64,
    pub expires_at: i64,
    pub server_now: i64,
    pub rights: Rights,
}

/// Leaves the token out, because grants end up in logs through errors.
impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grant")
            .field("generation", &self.generation)
            .field("room", &self.room)
            .field("expires_at", &self.expires_at)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Granted {
    Grant {
        grant: Grant,
    },
    /// See [`SeatState::Taken`].
    Taken,
    /// See [`SeatState::Gone`].
    Gone,
    /// See [`Entry::Off`].
    Off,
}

/// A sign-in for the relay, for networks that block direct media.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relay {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
    pub ttl_seconds: i64,
    /// In seconds since 1970, as in the username.
    pub expires_at: i64,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("urls", &self.urls)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

macro_rules! requests {
    ($kind:ident: $($(#[$note:meta])* $name:ident($wire:literal) -> $output:ty {
        $($(#[$field_note:meta])* $field:ident: $type:ty,)*
    })*) => {$(
        $(#[$note])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $($(#[$field_note])* pub $field: $type,)*
        }
        impl $kind for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    )*};
}

requests! { Command:
    /// Starts the call of a voice channel or conversation, or enters the one that
    /// it already has. A conversation rings its other people.
    StartCall("calls.start") -> Entry {
        channel: Id,
        kind: CallKind,
        /// Rings only these people. Everyone else in the conversation is left out.
        #[serde(default)]
        ring: Option<Vec<Id>>,
        /// This installation of the app. It stays the same between starts.
        client: Id,
        /// Takes the seat from another client of this account.
        #[serde(default)]
        takeover: bool,
        /// What this client can show. Without it, only VP8.
        #[serde(default)]
        decodes: Vec<VideoCodec>,
    }
    /// Enters a call. Whoever does so first answers a ringing one.
    JoinCall("calls.join") -> Entry {
        call: Id,
        client: Id,
        #[serde(default)]
        takeover: bool,
        /// See [`StartCall::decodes`].
        #[serde(default)]
        decodes: Vec<VideoCodec>,
    }
    /// Does nothing if the seat has moved on.
    LeaveCall("calls.leave") -> () {
        call: Id,
        generation: i64,
    }
    /// Does nothing unless the call is ringing the caller.
    DeclineCall("calls.decline") -> () {
        call: Id,
    }
    /// Ends it for everyone. For its participants, whoever started it, and those
    /// with [`Permissions::ends_calls`](crate::access::Permissions::ends_calls).
    EndCall("calls.end") -> () {
        call: Id,
    }
    /// Restarts the countdown of a call that only the caller is in.
    StayInCall("calls.stay") -> SeatState {
        call: Id,
        generation: i64,
    }
    /// Says that the caller's connection to LiveKit works. Without any report the
    /// call ends. Does nothing unless [`Call::report`] is set.
    ReportConnected("calls.report") -> SeatState {
        call: Id,
        generation: i64,
    }
    /// Tells the others about the caller's own media. Fields left out stay as they
    /// are. It says nothing about a share, which [`ShareScreen`] does.
    SetMedia("calls.set_media") -> SeatState {
        call: Id,
        generation: i64,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        deafened: Option<bool>,
        #[serde(default)]
        camera: Option<bool>,
    }
    /// Begins or ends one share. A new one ends the share of anyone else. Said again, it changes
    /// nothing and says what has become of it, so a client repeats it until there is an answer.
    /// One that is over never begins again: whoever wants to share once more names a new one.
    ShareScreen("calls.share") -> ShareState {
        call: Id,
        generation: i64,
        /// The client makes it up, another one for each share of its seat.
        share: Id,
        on: bool,
    }
    /// Replaces what the caller's client can show, as [`StartCall::decodes`] said it.
    /// For a client that can show less than it said, once that matters: a phone that
    /// opens a shared screen.
    SetDecodes("calls.set_decodes") -> SeatState {
        call: Id,
        generation: i64,
        decodes: Vec<VideoCodec>,
    }
    /// Takes someone's microphone away for the rest of the call, or gives it back.
    /// Needs `ModerateAudio`. Nobody can turn on another person's microphone.
    Silence("calls.silence") -> () {
        call: Id,
        user: Id,
        silenced: bool,
    }
    /// Puts someone out for the rest of the call, or lets them back in. Needs
    /// [`Permissions::ends_calls`](crate::access::Permissions::ends_calls).
    RemoveFromCall("calls.remove") -> () {
        call: Id,
        user: Id,
        removed: bool,
    }
}

requests! { Query:
    /// One call, for example after a push. It is there for five minutes after its
    /// end.
    GetCall("calls.get") -> Call {
        call: Id,
    }
    /// The accounts that were put out of this call and not let in again. Whoever may use
    /// [`RemoveFromCall`] there may ask, and gets the same refusals. Someone in it can have
    /// a role that is too high for the asker. Guests aren't in it, because they knock
    /// again. Empty once the call has ended. Ask again after each change of the call.
    GetRemoved("calls.removed") -> Vec<Id> {
        call: Id,
    }
    /// A query and not a command, because the server keeps the answers of commands.
    GetGrant("calls.grant") -> Granted {
        call: Id,
        generation: i64,
    }
    /// `None` without a relay.
    GetRelay("calls.relay") -> Option<Relay> {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_secret_is_printed() {
        let grant = Grant {
            url: "wss://calls.example".into(),
            token: "hidden".into(),
            generation: 1,
            room: 1,
            expires_at: 0,
            server_now: 0,
            rights: Rights::default(),
        };
        assert!(!format!("{:?}", Granted::Grant { grant }).contains("hidden"));
        let relay = Relay {
            urls: vec!["turn:relay.example".into()],
            username: "1:mira".into(),
            credential: "hidden".into(),
            ttl_seconds: 60,
            expires_at: 1,
        };
        assert!(!format!("{relay:?}").contains("hidden"));
    }

    #[test]
    fn a_codec_that_nobody_here_knows_refuses_nothing() {
        let join: JoinCall =
            serde_json::from_str(r#"{"call":"c","client":"t","decodes":["vp9","h264","vvc"]}"#)
                .unwrap();
        let expected = [VideoCodec::Vp9, VideoCodec::Other, VideoCodec::Other];
        assert_eq!(join.decodes, expected);
        let silent: JoinCall = serde_json::from_str(r#"{"call":"c","client":"t"}"#).unwrap();
        assert!(silent.decodes.is_empty());
    }

    #[test]
    fn the_server_has_no_h264_to_offer() {
        let names = serde_json::to_value(VideoCodec::USED).unwrap();
        assert_eq!(names, serde_json::json!(["vp8", "vp9", "av1"]));
    }

    #[test]
    fn answers_are_tagged() {
        assert_eq!(
            serde_json::to_value(Entry::Full).unwrap(),
            serde_json::json!({"type": "full"})
        );
        let elsewhere = Entry::Elsewhere {
            call: Id::new("c").unwrap(),
            channel: None,
        };
        assert_eq!(
            serde_json::to_value(elsewhere).unwrap(),
            serde_json::json!({"type": "elsewhere", "call": "c", "channel": null})
        );
    }
}
