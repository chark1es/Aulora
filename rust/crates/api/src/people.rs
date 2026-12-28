//! Profiles, the member directory, private notes and presence.
//!
//! The `people` stream tells every member about changes of presence and of
//! profiles. Subscribe to it first and then ask for the people on screen, so
//! that no change falls in between. [`Presence::version`] says which of two
//! answers is newer.
use crate::{Command, Id, Query, access::MemberView};
use serde::{Deserialize, Serialize};

pub const MAX_BIO: usize = 500;
pub const MAX_STATUS_TEXT: usize = 140;
pub const MAX_NOTE: usize = 10_000;
/// People that one lookup answers for.
pub const MAX_LOOKUP: usize = 300;

/// What others see.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Online,
    /// Connected, and nobody is at any of the devices.
    Idle,
    /// Do not disturb.
    Dnd,
    /// Not connected, or invisible. The two are never told apart.
    #[default]
    Offline,
}

/// What someone wants others to see. Everything except `Automatic` stays until
/// they change it, also while they aren't connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    /// Follows the devices.
    #[default]
    Automatic,
    Idle,
    Dnd,
    Invisible,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusText {
    pub text: String,
    /// Disappears by itself. Clients hide it at this time too.
    pub until: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub user: Id,
    pub status: Status,
    pub text: Option<StatusText>,
    /// Grows with every change that others can see. The higher one is newer.
    pub version: i64,
}

/// The caller's own presence, with what only they may know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnPresence {
    pub choice: Choice,
    pub presence: Presence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub user: Id,
    /// The account's own name. A nickname in `member` goes before it. `None`
    /// after the account was deleted.
    pub name: Option<String>,
    /// An uploaded picture. Without one, draw the avatar that belongs to `user`.
    pub avatar: Option<Id>,
    /// `None` for someone who isn't in the workspace.
    pub member: Option<MemberView>,
    pub presence: Presence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub person: Person,
    pub bio: Option<String>,
    /// Now, for someone who is connected. While someone is invisible it stays
    /// at the moment when they became it.
    pub last_online_at: Option<i64>,
}

/// The snapshot of `people`. Its events are `presence` (a list of [`Presence`])
/// and `profile` ([`Person`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeopleSnapshot {
    pub me: OwnPresence,
}

/// A part of the member list. Everyone is in exactly one of the others.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "camelCase")]
pub enum Section {
    All,
    /// Not offline, and this is their highest role that is shown separately.
    Role(Id),
    /// Not offline, without such a role.
    Online,
    Offline,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionCount {
    pub section: Section,
    pub count: i64,
}

/// The last row of a page, to ask for the next one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct After {
    pub label: String,
    pub user: Id,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryPage {
    pub items: Vec<Person>,
    pub next: Option<After>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub about: Id,
    /// `None` if it can't be opened, which is damage and not an empty note.
    pub body: Option<String>,
    /// Another one after every change, so it also says which version this is.
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotePage {
    pub items: Vec<Note>,
    pub next: Option<Id>,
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
    /// The name of the caller's own account.
    SetName("people.set_name") -> () {
        name: String,
    }
    /// An empty one removes it.
    SetBio("people.set_bio") -> () {
        bio: String,
    }
    /// Shows the generated avatar again. Uploading one belongs to files.
    RemoveAvatar("people.remove_avatar") -> () {}
    SetStatus("people.set_status") -> () {
        choice: Choice,
    }
    /// Without a text it is removed.
    SetStatusText("people.set_status_text") -> () {
        text: Option<String>,
        #[serde(default)]
        until: Option<i64>,
    }
    /// A private note about a member. Nobody else can read it. An empty one is
    /// removed. The caller's other devices get the event `note` on `user:<id>`.
    ///
    /// `seen` is the [`Note::updated_at`] of the note that this one replaces, and nothing if
    /// there was none. If another device has changed, made or removed the note since, this is a
    /// [`Code::Conflict`](crate::Code::Conflict), and nothing is written. Returns the new time,
    /// or nothing if the note is gone.
    WriteNote("people.write_note") -> Option<i64> {
        about: Id,
        body: String,
        seen: Option<i64>,
    }
}

requests! { Query:
    GetProfile("people.profile") -> Profile {
        user: Id,
    }
    /// Up to [`MAX_LOOKUP`] at once, in the order asked. Only those who may read
    /// the bans or the audit log get people who aren't members.
    PeopleById("people.by_id") -> Vec<Person> {
        users: Vec<Id>,
    }
    /// By the name that is shown.
    Directory("people.directory") -> DirectoryPage {
        section: Section,
        /// A part of the nickname or of the account's name, in any case.
        #[serde(default)]
        search: Option<String>,
        #[serde(default)]
        after: Option<After>,
    }
    /// The sections that have someone in them, in the order to show them.
    Sections("people.sections") -> Vec<SectionCount> {}
    /// The members among up to [`MAX_LOOKUP`] people.
    GetPresence("people.presence") -> Vec<Presence> {
        users: Vec<Id>,
    }
    /// Ask again after the event `status` on `user:<id>`.
    GetStatus("people.status") -> OwnPresence {}
    GetNote("people.note") -> Option<Note> {
        about: Id,
    }
    /// Everything that the caller has noted, by the ID of the person.
    Notes("people.notes") -> NotePage {
        after: Option<Id>,
    }
}
