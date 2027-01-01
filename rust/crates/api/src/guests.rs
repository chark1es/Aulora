//! People without an account who join one call.
//!
//! A member makes a link with a code. Whoever opens it gives a name and waits in
//! the lobby, until someone in the call lets them in. A guest proves who they are
//! with a token that their browser made. The server stores only hashes of codes and
//! tokens.
//!
//! Guests use the plain HTTP paths in [`path`], with their token as a bearer, and
//! no commands, queries or streams. What they get never names an account.
use crate::{
    Command, Id, Query,
    calls::{CallStatus, Media, Rights, VideoCodec},
};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Then come 64 lower-case hexadecimal digits, for 256 random bits. The link is
/// `/call/guest#<code>`, so the code never reaches a server log.
pub const LINK_PREFIX: &str = "agu_";
/// The same for the token of a guest.
pub const TOKEN_PREFIX: &str = "ags_";
pub const GUEST_PAGE: &str = "/call/guest";

pub const MAX_NAME: usize = 40;
pub const MAX_AFFILIATION: usize = 60;
pub const MAX_LABEL: usize = 60;
pub const DEFAULT_USES: i32 = 5;
pub const MAX_USES: i32 = 25;
pub const DEFAULT_LIFE_MS: i64 = 60 * 60 * 1000;
pub const MAX_LIFE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Guests in one call at a time.
pub const MAX_GUESTS: usize = 8;
/// How long a request in the lobby waits for an answer.
pub const LOBBY_MS: i64 = 10 * 60 * 1000;
/// The longest that one guest can stay.
pub const STAY_MS: i64 = 4 * 60 * 60 * 1000;

/// Whether this looks like a code or token that a client made. It proves nothing.
pub fn well_formed(secret: &str, prefix: &str) -> bool {
    secret.strip_prefix(prefix).is_some_and(|random| {
        random.len() == 64
            && random
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub mod path {
    /// [`LinkCode`](super::LinkCode) to [`Preview`](super::Preview).
    pub const PREVIEW: &str = "/v2/guest/preview";
    /// [`Knock`](super::Knock) to nothing. The bearer is the new token. The same
    /// knock again changes nothing.
    pub const KNOCK: &str = "/v2/guest/knock";
    /// [`Watch`](super::Watch) to [`GuestView`](super::GuestView).
    pub const WATCH: &str = "/v2/guest/watch";
    /// To [`Granted`](crate::calls::Granted), for each new connection.
    pub const GRANT: &str = "/v2/guest/grant";
    /// To an optional [`Relay`](crate::calls::Relay).
    pub const RELAY: &str = "/v2/guest/relay";
    /// [`GuestMedia`](super::GuestMedia) to [`SeatState`](crate::calls::SeatState).
    pub const MEDIA: &str = "/v2/guest/media";
    /// To [`SeatState`](crate::calls::SeatState), while `report` is set.
    pub const REPORT: &str = "/v2/guest/report";
    /// [`GuestTicket`](super::GuestTicket) to an
    /// [`AudioTicket`](crate::transcripts::AudioTicket).
    pub const TICKET: &str = "/v2/guest/ticket";
    /// [`GuestOptOut`](super::GuestOptOut) to nothing.
    pub const OPT_OUT: &str = "/v2/guest/opt-out";
    pub const LEAVE: &str = "/v2/guest/leave";
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkCode {
    pub code: String,
}

impl fmt::Debug for LinkCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LinkCode")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// Of the meeting. Other calls have none, and a channel's name stays inside.
    pub title: Option<String>,
    /// Whether one can knock now. Otherwise ask again later.
    pub open: bool,
    pub starts_at: Option<i64>,
    pub opens_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Knock {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub affiliation: Option<String>,
    /// This browser. Someone who was removed can't use the same link again.
    pub client: Id,
    /// See [`StartCall::decodes`](crate::calls::StartCall::decodes).
    #[serde(default)]
    pub decodes: Vec<VideoCodec>,
}

impl fmt::Debug for Knock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Knock")
    }
}

/// Answers at once if there is something else than `known`, and otherwise when
/// something changes, after 25 seconds at the latest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Watch {
    #[serde(default)]
    pub known: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuestStatus {
    /// In the lobby.
    Pending,
    Admitted,
    Denied,
    Removed,
    /// They left, or the call is over.
    Left,
    /// An invite-only meeting took the call over.
    Displaced,
    /// Whoever had let them in lost their own place in the call. That says nothing about the guest,
    /// so they may ask again.
    PutOut,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestView {
    /// For the next [`Watch`].
    pub version: String,
    pub status: GuestStatus,
    pub name: String,
    pub affiliation: Option<String>,
    pub expires_at: i64,
    /// Only for whoever is admitted.
    pub room: Option<GuestRoom>,
}

/// The call as a guest sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestRoom {
    pub title: Option<String>,
    pub status: CallStatus,
    /// Grows when the call moves. Then get another grant.
    pub room: i64,
    pub started_at: i64,
    pub people: Vec<GuestPerson>,
    pub rights: Rights,
    /// See [`Call::transcript`](crate::calls::Call::transcript).
    pub transcript: Option<Id>,
    /// Whether the guest's own sound stays out of the transcript.
    pub opted_out: bool,
    /// See [`Call::report`](crate::calls::Call::report).
    pub report: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestPerson {
    /// Their identity in LiveKit. There is no other.
    pub identity: String,
    pub name: String,
    pub guest: bool,
    /// The guest who asks.
    pub own: bool,
    pub joined_at: i64,
    pub media: Media,
    pub silenced: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuestMedia {
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub deafened: Option<bool>,
    #[serde(default)]
    pub camera: Option<bool>,
}

/// `transcript` is the one whose notice the guest has read. Another one can run by now, and each
/// asks everybody anew, so what was meant for one counts for no other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuestTicket {
    pub transcript: Id,
}

/// The same for whether their voice stays out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuestOptOut {
    pub transcript: Id,
    pub out: bool,
}

/// For members. The code isn't in it, because the server doesn't know it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestLink {
    pub id: Id,
    pub created_by: Id,
    pub created_at: i64,
    pub expires_at: i64,
    pub max_uses: i32,
    /// Guests who were let in with it.
    pub uses: i32,
    pub revoked: bool,
    /// Whoever made it may not join there now, so it lets nobody in. It works again once they may.
    #[serde(default)]
    pub paused: bool,
    pub label: Option<String>,
}

/// A guest as a member in charge of the lobby sees them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyGuest {
    pub guest: Id,
    /// Who made the link that they came with.
    #[serde(default)]
    pub link_by: Option<Id>,
    /// What they typed. Nobody has checked it.
    pub name: String,
    pub affiliation: Option<String>,
    pub requested_at: i64,
    pub admitted_at: Option<i64>,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lobby {
    pub pending: Vec<LobbyGuest>,
    pub admitted: Vec<LobbyGuest>,
}

/// The event `lobby` of the `meetings` stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyChange {
    pub call: Id,
    /// `None` for whoever isn't in charge of this call's guests. They may have been until now, so
    /// the client has to forget them.
    pub lobby: Option<Lobby>,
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
    /// For the call of a channel or for a meeting. Needs `CreateGuestLinks`, and
    /// whoever makes it has to be able to join there themselves. The client makes
    /// the code and shows the link. It can't be shown again.
    CreateGuestLink("guests.create_link") -> GuestLink {
        code: String,
        #[serde(default)]
        channel: Option<Id>,
        #[serde(default)]
        meeting: Option<Id>,
        /// Only for members.
        #[serde(default)]
        label: Option<String>,
        /// A link for a meeting ends with it at the latest.
        #[serde(default)]
        life_ms: Option<i64>,
        #[serde(default)]
        max_uses: Option<i32>,
    }
    /// Guests who are already in stay. Whoever holds `ManageGuestAccess` can end
    /// every link, also one to a place that they don't see.
    RevokeGuestLink("guests.revoke_link") -> () {
        link: Id,
    }
    AdmitGuest("guests.admit") -> () {
        guest: Id,
    }
    DenyGuest("guests.deny") -> () {
        guest: Id,
    }
    /// Puts a guest out. Their browser can't use the same link again.
    RemoveGuest("guests.remove") -> () {
        guest: Id,
    }
}

requests! { Query:
    /// The links of a live call or of a meeting: all that work, and then the
    /// newest of the others. Each part has the newest first. Whoever isn't in
    /// charge of a meeting's guests, or may not join it, sees only their own.
    GuestLinks("guests.links") -> Vec<GuestLink> {
        #[serde(default)]
        call: Option<Id>,
        #[serde(default)]
        meeting: Option<Id>,
    }
    /// `None` for whoever isn't in charge of this call's guests.
    GetLobby("guests.lobby") -> Option<Lobby> {
        call: Id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_random_secrets_are_well_formed() {
        let random = "0123456789abcdef".repeat(4);
        assert!(well_formed(&format!("agu_{random}"), LINK_PREFIX));
        for bad in [
            random.clone(),
            format!("ags_{random}"),
            format!("agu_{}", &random[1..]),
            format!("agu_{random}0"),
            format!("agu_{}", random.to_uppercase()),
            String::from("agu_"),
        ] {
            assert!(!well_formed(&bad, LINK_PREFIX), "{bad}");
        }
    }

    #[test]
    fn codes_and_names_are_not_printed() {
        let knock = Knock {
            code: "hidden".into(),
            name: "hidden".into(),
            affiliation: None,
            client: Id::new("c").unwrap(),
            decodes: vec![],
        };
        assert!(!format!("{knock:?}").contains("hidden"));
        let code = LinkCode {
            code: "hidden".into(),
        };
        assert!(!format!("{code:?}").contains("hidden"));
    }
}
