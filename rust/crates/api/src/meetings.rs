//! Scheduled calls: when they are, who may come, and who waits at the door.
//!
//! The stream `meetings` has every meeting that is still to come or running and
//! that the account may see, and who waits for those that it hosts. Its events are
//! `meeting` ([`MeetingChange`]), `waiting` ([`WaitingChange`]), `lobby`
//! ([`LobbyChange`](crate::guests::LobbyChange)) and `meetings`, which replaces
//! everything. Older ones are in [`ListMeetings`].
use crate::{
    Command, Id, Query,
    calls::{Entry, VideoCodec},
};
use serde::{Deserialize, Serialize};

pub const MAX_TITLE: usize = 120;
pub const MAX_DESCRIPTION: usize = 2_000;
pub const MAX_PEOPLE: usize = 200;
pub const MAX_ROLES: usize = 50;
/// How long before its start a meeting opens, in minutes.
pub const DEFAULT_LEAD: i64 = 5;
pub const MAX_LEAD: i64 = 120;
/// In minutes.
pub const MIN_DURATION: i64 = 5;
pub const MAX_DURATION: i64 = 24 * 60;
/// A meeting without a duration ends this many minutes after its start.
pub const DEFAULT_DURATION: i64 = 240;
/// How far ahead a meeting can be.
pub const MAX_AHEAD_MS: i64 = 365 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MeetingStatus {
    Scheduled,
    /// People can join.
    Open,
    Ended,
    Cancelled,
}

/// A meeting as one account sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    pub id: Id,
    pub title: String,
    pub description: String,
    pub starts_at: i64,
    pub duration_minutes: Option<i64>,
    pub lead_minutes: i64,
    pub opens_at: i64,
    pub ends_at: i64,
    /// Where it takes place. `None` is a room of its own.
    pub channel: Option<Id>,
    /// Only invited people may join. Always true without a channel.
    pub invite_only: bool,
    pub people: Vec<Id>,
    pub roles: Vec<Id>,
    pub created_by: Id,
    pub status: MeetingStatus,
    /// Nobody new gets in without asking.
    pub locked: bool,
    /// Its call, while there is one.
    pub call: Option<Id>,
    /// Whether the viewer may join without asking, once it is open.
    pub invited: bool,
    /// Whether the viewer may change it, answer the door and run its call.
    pub hosts: bool,
    /// Whether the viewer may join before it opens.
    pub early: bool,
    /// Whether the viewer wants it in their calendar.
    pub copied: bool,
    /// Its note, if the viewer may see notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitingKind {
    /// Invited, and there before it opens. Join as soon as it is open.
    Early,
    /// Not invited. A host has to answer.
    Knock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitingState {
    Waiting,
    /// Join now. It stays, so that they can come back.
    Admitted,
    /// They can ask again after `expires_at`.
    Declined,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub meeting: Id,
    pub user: Id,
    pub kind: WaitingKind,
    pub state: WaitingState,
    pub requested_at: i64,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meetings {
    /// The next ones first.
    pub meetings: Vec<Meeting>,
    /// Where the viewer waits, was let in or was turned away.
    pub own: Vec<Waiting>,
    /// Who waits for the meetings that the viewer hosts, first come first.
    pub waiting: Vec<Waiting>,
}

/// Without a meeting, forget the one with this ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingChange {
    pub id: Id,
    pub meeting: Option<Meeting>,
}

/// Replaces what was known about the door of this meeting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingChange {
    pub meeting: Id,
    pub own: Option<Waiting>,
    /// Empty for whoever doesn't host it.
    pub waiting: Vec<Waiting>,
}

/// Agrees to put everyone out who isn't invited, as [`MeetingEntry::InUse`] named
/// them. It says nothing about anyone who came later.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Claim {
    pub call: Id,
    /// The newest seat that the person was told about.
    pub seen: i64,
}

/// What came of trying to join a meeting. Only `Entered` can have changed
/// anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MeetingEntry {
    /// The same answers as for any other call.
    Entered {
        entry: Entry,
    },
    NotOpen {
        opens_at: i64,
    },
    /// A host has to let them in. Send [`AskToJoin`].
    MustAsk,
    /// People who aren't invited are in the channel's call. Nothing has changed. Ask
    /// whether they may be put out, and join again with this `claim`.
    InUse {
        claim: Claim,
        /// Everyone who would have to leave, with guests.
        count: i64,
        /// The members among them. Whoever may join sees them in the call anyway.
        people: Vec<Id>,
    },
    /// Another meeting is using the channel right now.
    Occupied,
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Asked {
    /// Nobody has to answer. Join.
    Join,
    Waiting {
        waiting: Waiting,
    },
    Declined {
        retry_at: i64,
    },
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
    /// Needs `ScheduleCalls`. A meeting without a channel needs someone to invite.
    CreateMeeting("meetings.create") -> Id {
        title: String,
        #[serde(default)]
        description: String,
        starts_at: i64,
        #[serde(default)]
        duration_minutes: Option<i64>,
        #[serde(default)]
        lead_minutes: Option<i64>,
        /// A voice channel or a conversation.
        #[serde(default)]
        channel: Option<Id>,
        #[serde(default)]
        people: Vec<Id>,
        /// Whoever holds one of these when they join.
        #[serde(default)]
        roles: Vec<Id>,
        #[serde(default)]
        invite_only: bool,
    }
    /// Fields left out stay as they are.
    UpdateMeeting("meetings.update") -> () {
        meeting: Id,
        #[serde(default)]
        title: Option<String>,
        /// What the person saw when they changed it. See
        /// [`UpdateWorkspace`](crate::access::UpdateWorkspace).
        #[serde(default)]
        before_title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        /// Empty if there was none.
        #[serde(default)]
        before_description: Option<String>,
        #[serde(default)]
        starts_at: Option<i64>,
        /// A change can wait for a connection for hours. Somebody else can have moved the meeting by
        /// then, and everyone was told.
        #[serde(default)]
        before_starts_at: Option<i64>,
        #[serde(default)]
        duration_minutes: Option<i64>,
        /// Zero if it had no fixed end.
        #[serde(default)]
        before_duration_minutes: Option<i64>,
        #[serde(default)]
        lead_minutes: Option<i64>,
        #[serde(default)]
        before_lead_minutes: Option<i64>,
        #[serde(default)]
        people: Option<Vec<Id>>,
        #[serde(default)]
        before_people: Option<Vec<Id>>,
        #[serde(default)]
        roles: Option<Vec<Id>>,
        #[serde(default)]
        before_roles: Option<Vec<Id>>,
        /// Turning it off drops the list.
        #[serde(default)]
        invite_only: Option<bool>,
    }
    /// Ends its call for everyone.
    CancelMeeting("meetings.cancel") -> () {
        meeting: Id,
    }
    /// Closes the door. Whoever is in the call can come back, and hosts still
    /// get in.
    LockMeeting("meetings.lock") -> () {
        meeting: Id,
        locked: bool,
    }
    /// The first one starts the call.
    JoinMeeting("meetings.join") -> MeetingEntry {
        meeting: Id,
        client: Id,
        #[serde(default)]
        takeover: bool,
        /// See [`StartCall::decodes`](crate::calls::StartCall::decodes).
        #[serde(default)]
        decodes: Vec<VideoCodec>,
        /// Only after [`MeetingEntry::InUse`], and only if the person agreed.
        #[serde(default)]
        claim: Option<Claim>,
    }
    /// Waits for a meeting to open, or knocks at one without an invitation.
    AskToJoin("meetings.ask") -> Asked {
        meeting: Id,
    }
    StopAsking("meetings.stop_asking") -> () {
        meeting: Id,
    }
    AdmitWaiting("meetings.admit") -> () {
        meeting: Id,
        user: Id,
    }
    DeclineWaiting("meetings.decline") -> () {
        meeting: Id,
        user: Id,
    }
    /// Lets in everyone who is only early. Returns how many.
    AdmitEarly("meetings.admit_early") -> i64 {
        meeting: Id,
    }
    /// Returns the note of the meeting, and makes it if there is none. That needs
    /// `CreateNotes`. It has the meeting's title, and everyone who may see notes can read
    /// it, also those who can't see the meeting. Say so before the first one is made.
    NoteOfMeeting("meetings.note") -> Id {
        meeting: Id,
    }
    /// Puts the meeting into the caller's connected calendar and keeps it up to
    /// date there. Without a zone, takes it out. Returns whether there is a
    /// calendar for it.
    CopyMeeting("meetings.copy") -> bool {
        meeting: Id,
        /// An IANA name such as `Europe/Berlin`.
        zone: Option<String>,
    }
}

requests! { Query:
    /// Newest start first. By default 90 days back and ahead, and 50 of them.
    ListMeetings("meetings.list") -> Vec<Meeting> {
        #[serde(default)]
        from: Option<i64>,
        #[serde(default)]
        until: Option<i64>,
        /// Goes on after this meeting, which starts at `until`. Many can start at once, so a
        /// time alone doesn't say which of them came already.
        #[serde(default)]
        after: Option<Id>,
        #[serde(default)]
        limit: Option<i64>,
    }
    GetMeeting("meetings.get") -> Meeting {
        meeting: Id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_keep_their_names_on_the_wire() {
        let early = MeetingEntry::NotOpen { opens_at: 7 };
        assert_eq!(
            serde_json::to_value(early).unwrap(),
            serde_json::json!({"type": "notOpen", "opensAt": 7})
        );
        let entered = MeetingEntry::Entered { entry: Entry::Full };
        assert_eq!(
            serde_json::to_value(entered).unwrap(),
            serde_json::json!({"type": "entered", "entry": {"type": "full"}})
        );
        let create: CreateMeeting =
            serde_json::from_str(r#"{"title":"Plan","startsAt":1,"people":["a"]}"#).unwrap();
        assert_eq!((create.invite_only, create.lead_minutes), (false, None));
    }
}
