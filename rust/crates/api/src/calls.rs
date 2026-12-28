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

/// The LiveKit identity of a seat. Clients play only identities that are in the
/// newest [`Call`], so an old token is never heard.
pub fn identity(user: &Id, generation: i64) -> String {
    format!("{user}#{generation}")
}

pub fn parse_identity(identity: &str) -> Option<(Id, i64)> {
    let (user, generation) = identity.rsplit_once('#')?;
    Some((Id::new(user)?, generation.parse().ok()?))
}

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
    pub user: Id,
    pub generation: i64,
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
    /// Grows when the call moves to a new LiveKit room. Then get another
    /// [`Grant`] and connect to it. The old room is closed soon after.
    pub room: i64,
    pub started_at: i64,
    pub ringing: Vec<Id>,
    /// Who shares a screen. One person at a time.
    pub sharer: Option<Id>,
    /// In the order in which they came.
    pub participants: Vec<Participant>,
    /// When a call with one person in it ends.
    pub alone_deadline: Option<i64>,
    pub alone_timeout_seconds: Option<i64>,
    pub ended_because: Option<EndedBecause>,
    /// The server can't reach LiveKit. A client that is connected to it sends
    /// [`ReportConnected`] now, and every minute for as long as this is true.
    pub report: bool,
    /// The server's clock, to place its times on the client's own.
    pub server_now: i64,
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
        call: Call,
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
    /// server.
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
    }
    /// Enters a call. Whoever does so first answers a ringing one.
    JoinCall("calls.join") -> Entry {
        call: Id,
        client: Id,
        #[serde(default)]
        takeover: bool,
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
    /// are. Sharing ends the share of anyone else.
    SetMedia("calls.set_media") -> SeatState {
        call: Id,
        generation: i64,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        deafened: Option<bool>,
        #[serde(default)]
        camera: Option<bool>,
        #[serde(default)]
        sharing: Option<bool>,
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
    fn identities_round_trip() {
        let user = Id::new("jd7_a-9").unwrap();
        assert_eq!(identity(&user, 7), "jd7_a-9#7");
        assert_eq!(parse_identity("jd7_a-9#7"), Some((user, 7)));
        for bad in ["", "user", "#3", "user#", "user#x", "a#b#3"] {
            assert_eq!(parse_identity(bad), None, "{bad}");
        }
    }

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
